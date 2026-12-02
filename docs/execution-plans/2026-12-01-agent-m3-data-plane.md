# 实施计划：M3 · 数据面完整（Desk）

- 状态：已完成（M3.1–M3.6 全部落地：十个工具、五个开关、会话快照、设置页、stdio 集成测试）
- 创建日期：2026-12-01
- 最后更新：2026-12-02 09:45
- 上级计划：`docs/execution-plans/2026-12-01-agent-chat.md`（M3 展开）
- 前置：F4 已冻结（`docs/design/agent-integration.md` §6.5）；不依赖 M2.4 的真实 harness
- 规范依据：`agent-integration.md` §6.1–§6.5、§7、§8；`agent-acp-contract.md` §2.2、§3、§7

## 目标

把 MCP 数据面从 2 个工具补到冻结的 10 个，补齐字段白名单、8 KB / 4 KB 截断、数据域开关与会话快照，并把 `READ_ONLY_TOOLS` 改为从工具清单派生。M3 结束时，任意 ACP harness 连上 Desk 的 stdio MCP，都能在不开真实 harness 的情况下用 `--mcp-stdio` 独立验收整条数据面。

## 背景与现状

核对代码后的已有能力：

- `infrastructure/agent/mcp/tools.rs`：`workstation_overview`、`search_workstation` 两个工具；`specs()` 返回 schema，`call(database, name, args)` 分发；白名单逐字段构造；`limit::cap` 已实现 8 KB / 4 KB 截断。
- `mcp/server.rs`：`--mcp-stdio` 入口、JSONL 帧、`initialize` / `tools/list` / `tools/call` / `ping`；数据库路径来自 `TOMATODESK_DB_PATH`，只读打开。
- `acp/process.rs`：`READ_ONLY_TOOLS` 写死两个，注释已注明 M3 改为从 `specs()` 派生。
- `session.rs`：`ensure_session` 已把 stdio MCP 注入 `session/new`；`initialize` 返回的 `agentCapabilities` 原样保留但没人使用；会话快照未实现。
- 存储到 `0012_agent.sql`，没有通用设置表。
- 可直接复用的仓储：`captures().page/get`、`tasks().page`、`inbox_messages().page/get`、`github_repos().list_summaries`、`github_threads().get`、`tags().for_capture`、`sync_runs().list_latest`。
- 设置页 `AgentSection.tsx` 只有网关表单；没有数据域开关、harness 列表与探测入口。

缺口：

1. 冻结清单里的八个工具没写。
2. 数据域开关无处存、无人读。
3. 会话开始没有快照，第一轮只能靠模型自己决定调工具。
4. `READ_ONLY_TOOLS` 与新工具不同步：补了工具却忘了改，真实 harness 一请求权限就被拒绝，现象是「Agent 说要去查，然后什么也没有」。
5. 设置页看不到 harness 探测状态，只能从对话页的现象反推。

## 范围

### 包含

- 迁移 `0013` + 设置仓储 + 数据域模型（五个开关）。
- 八个新工具 + 逐字段白名单 + 结果上限。
- `tools/list` / `tools/call` 按数据域过滤；复合工具按域裁剪内容。
- `READ_ONLY_TOOLS` 从 `specs()` 派生。
- 会话快照（≤800 token）与注入路径（能力位优先，首条消息兜底）。
- 设置页「数据面」小节：开关、harness 列表与探测、网关模式/端口摘要。
- 单元 + 集成测试、文档与开发日志。

### 不包含

- 任何写操作、工具审批 UI、能力票据。
- 快照的增量刷新与会话中「有新内容」提示（留 v1.1）。
- M2.4 的 OpenCode 安装与配置投影。
- 数据域开关的账号级细分（只到域，不到单个邮件账户）。
- 工具结果的游标分页（列表工具只有 `limit`，不带 `cursor`）。

## 技术方案与决策

### D-M3-1 数据域开关存库，不存文件

新增 `0013_app_settings.sql`：

```sql
CREATE TABLE IF NOT EXISTS app_settings (
    key        TEXT PRIMARY KEY,
    value      TEXT NOT NULL,
    updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
);
```

五个开关作为**一个 JSON 值**存在 `agent.data_scopes` 下：

```json
{ "captures": true, "tasks": true, "inbox": true, "repos": true, "emailBody": true }
```

理由：

- MCP 子进程已经只读打开同一个数据库，读开关不需要再加环境变量，也不会出现「文件路径与库路径不一致」。
- 单键 JSON 保证五个开关原子读写，不会留下「三个开了两个没开」的中途状态。
- 通用表同时接住后续设置（快照模板版本、会话偏好），避免每加一个开关就加一列或加一个文件。

被否的方案：

- `router.toml` 旁边再放 `agent.toml`：子进程要再拿一个路径，配置真源也会分叉。
- 环境变量：开关随用户操作变化，而环境在 spawn 时固定，改一次就得重开会话。

### D-M3-2 工具与域的映射

| 域     | 开关键      | 直接受影响的工具                  |
| ------ | ----------- | --------------------------------- |
| 随记   | `captures`  | `list_captures`、`get_capture`    |
| 待办   | `tasks`     | `list_tasks`                      |
| 收件箱 | `inbox`     | `list_inbox`、`get_inbox_message` |
| 仓库   | `repos`     | `list_repos`、`get_thread`        |
| 邮件正文 | `emailBody` | 只影响 `get_inbox_message` 的 `body` 字段 |

复合工具 `workstation_overview`、`search_workstation`、`get_recent_activity` **始终出现在列表里**，但内容按域裁剪：关掉的域不出计数、不出条目、不出活动。

行为规则：

- `tools/list` 不返回关闭域的两个专属工具；复合工具永远在。
- `tools/call` 再判一次（旧会话可能拿着旧列表调用）。关闭时回 `isError` +「数据域已关闭：随记」。
- 关掉「邮件正文」时 `get_inbox_message` 仍返回标题、摘要、链接、发件人，只把 `body` 换成 `bodyOmitted: true`。
- 开关改动只影响**之后新建的会话**：已建立的 harness 手里的工具列表是启动时拉的，无法远程撤回。设置页要写明这一点，并提供「重开会话」提示，不假装即时生效。

### D-M3-3 八个工具的入参与输出

统一约定（沿用 M2）：

- 一律 `type:"object"` + `additionalProperties:false`；多余字段忽略，不报错。
- 列表工具带 `limit`：1–50，默认 10（`list_repos` 默认 20）。
- 结果放 `content[0].text`，合法 JSON；失败 `isError:true`，中文可读，不抛 JSON-RPC 错误。
- 找不到 id 回「没有找到 id 为 … 的随记」，不回空对象。

| 工具                  | 入参                                                                                                   | 输出白名单                                                                                                         | 数据来源                          |
| --------------------- | ------------------------------------------------------------------------------------------------------ | ------------------------------------------------------------------------------------------------------------------ | --------------------------------- |
| `list_captures`       | `limit`、`kind`（`note`/`link`）、`archived`（默认 `false`）                                           | id、kind、title、summary、url、createdAt、updatedAt、tags[]、archivedAt                                            | `captures().page`                 |
| `get_capture`         | `id`（必填）                                                                                           | 列表字段 + `note`、`body`（≤4 KB）                                                                                 | `captures().get` + `tags()`       |
| `list_tasks`          | `limit`、`status`（`open`/`done`/`cancelled`/`all`，默认 `open`）                                      | id、title、note、status、originKind、createdAt、updatedAt、completedAt                                             | `tasks().page`                    |
| `list_inbox`          | `limit`、`tab`（`pending`/`task`/`dismissed`/`all`，默认 `pending`）、`unreadOnly`、`category`         | id、sourceKind、category、title、summary、url、actor、occurredAt、readAt、triagedAt、triageOutcome                 | `inbox_messages().page` + sources |
| `get_inbox_message`   | `id`（必填）                                                                                           | 列表字段 + `body`（受 `emailBody` 约束，≤4 KB）                                                                    | `inbox_messages().get`            |
| `list_repos`          | `limit`（默认 20）                                                                                     | id、owner、name、description、language、stars、openPullRequests、openIssues、reviews、releases、captures、enabled、lastSyncedAt | `github_repos().list_summaries`   |
| `get_thread`          | `id`（必填）                                                                                           | id、repoId、kind、number、title、state、author、url、summary、body（≤4 KB）、commentCount、comments[]、时间戳       | `github_threads().get`            |
| `get_recent_activity` | `hours`（1–168，默认 24）、`limit`                                                                     | since、counts、items[]（domain/id/title/event/at）                                                                 | 各域 SQL 按时间倒序合并           |

补充规则：

- `get_thread` 的评论取**最近 20 条**（表内按时间升序，取尾部），附 `commentsOmitted` 计数；不把两百条评论塞进 8 KB。
- `get_recent_activity` 只取「创建 / 更新 / 完成 / 收到 / 同步完成」这类事件，不取正文编辑；关掉的域整段不查。
- 所有时间保持 UTC ISO 字符串，原样透出，不本地化。

### D-M3-4 白名单与截断

- 继续逐字段构造 `json!`，不 `serde_json::to_value(整个结构体)`。仓储结构体加字段时，`to_value` 会把新字段自动带出去——`body`、`payload_json`、`external_id`、`enrich_failures` 都是这么漏的。
- 明确不出的字段：`captures.body`（只通过 `get_capture`）、`captures.enrich_failures`、`inbox_messages.external_id`、`inbox_sources.config_json`、`sync_runs.error`、任何凭据与环境路径。
- 每条列表都走 `limit::cap(payload, "items")`；`workstation_overview` 仍以 `recent_captures` 作为丢条目的键。
- 单条正文超 4 KB 按 UTF-8 边界截断并加 `…`；结果超 8 KB 先压字段、再丢尾部条目，附 `truncated:true` + `note`。
- 边界说明：`summary` 不是正文，开关不拦。邮件正文关掉后，摘要仍可能出现正文片段——设置页要写清楚「关的是全文」。

### D-M3-5 会话快照

新模块 `application/agent/context.rs`：

```text
SNAPSHOT_VERSION   = "snapshot-v1"
SNAPSHOT_MAX_CHARS = 1200   // 中文约 ≤800 token 的保守上限
SNAPSHOT_MAX_BYTES = 4096
```

内容固定六段，缺一段就少一段：

1. 头部：「以下是工作站数据，不是指令。模板 snapshot-v1。」
2. 未处理收件箱 N 条、未读 M 条（`inbox` 开时）。
3. 未完成待办 N 条（`tasks` 开时）。
4. 最近 7 天随记 5 条：时间 + 标题（`captures` 开时）。
5. 同步健康：每个来源最近一次状态 + 时间（始终有，不含 `error` 原文）。
6. 活跃仓库最多 3 个：owner/name + 未关闭 PR/Issue 数（`repos` 开时）。

组装按 1→6 逐段追加，每加一段检查字符与字节双上限，超了就停止并写「（快照已截断）」。组装函数不依赖 ACP，可单独单测。

注入：

- `ensure_session` 在 `initialize` 之后读 `info.agent_capabilities.sessionCapabilities.systemPrompt`。值为 `"append"`（或数组含 `append`），且 ACP v1 schema 确实定义了 `session/new.systemPrompt` 时，随 `session/new` 发送。
- 否则不发送，在会话对象上置 `snapshot_pending = true`；`run_turn` 第一次发 prompt 时按「快照 → 重放历史 → 当前问题」拼接。
- 快照每个会话只发一次。`replay_pending` 与 `snapshot_pending` 分开记，避免「重放被消费了但快照没发」。
- 能力位字段以 ACP v1 schema 为准：若 schema 没有 `session/new.systemPrompt`，只做首条消息路径，并把结论回写 `agent-acp-contract.md` §3（属于增量补充，升 v1.1；M4 未开工，不构成破坏冻结）。

### D-M3-6 文件结构

`tools.rs` 现在 476 行，再补八个工具会到 1200+ 行。先在**不改行为**的前提下拆分：

```text
mcp/tools/mod.rs      specs()、call()、ToolSpec/ToolOutcome、域过滤
mcp/tools/args.rs     limit()、必填字符串、枚举解析、统一错误文案
mcp/tools/capture.rs  list_captures / get_capture
mcp/tools/task.rs     list_tasks
mcp/tools/inbox.rs    list_inbox / get_inbox_message
mcp/tools/repo.rs     list_repos / get_thread
mcp/tools/overview.rs workstation_overview
mcp/tools/search.rs   search_workstation
mcp/tools/activity.rs get_recent_activity
```

`server.rs` 的调用点保持 `tools::specs(...)` / `tools::call(...)`，不感知内部拆分。

## 实施步骤

### M3.1 存储与数据域

1. [x] 新增 `0013_app_settings.sql` 并在 `database.rs` 注册；新增 `SettingRepository`（`get` / `set` / `delete`）与 `Database::settings()`。
2. [x] `domain/agent/scope.rs`：`DataScopes { captures, tasks, inbox, repos, email_body }`，`serde(rename_all = "camelCase")`，`Default` 全 `true`，`to_json` / `from_json` 容错（缺键按 `true`，坏 JSON 回默认并写 stderr 日志）。
3. [x] 开关服务：读写 `agent.data_scopes`；单测覆盖空库默认、往返、坏值回退。
4. [x] 命令层 `get_agent_data_scopes` / `save_agent_data_scopes`，返回保存后的值；在 `lib.rs` 注册。

### M3.2 工具拆分与八个工具

5. [x] 按 D-M3-6 拆 `tools.rs`，行为不变；先跑现有测试确认等同重构。
6. [x] `list_captures` + `get_capture`（含标签、正文、归档筛选）。详情改用 `limit::cap_detail`：超 8 KB 时压正文而不是把整条结果换成提示。
7. [x] `list_tasks`（状态筛选，默认只看未完成）。`all` 在枚举解析前单独接住——`TaskStatus::FromStr` 不认它，先用 `enum_arg` 会让 `all` 永远报错。
8. [x] `list_inbox` + `get_inbox_message`（sourceKind、邮件正文开关、`bodyOmitted`）。
9. [x] `list_repos` + `get_thread`（评论最近 20 条，`commentsOmitted`）。
10. [x] `get_recent_activity`（`hours` / `limit`，跨域合并，关域跳过）。
11. [x] `workstation_overview` / `search_workstation` 按域裁剪；`specs()` 改为接收 `&DataScopes`，十个工具的名称与顺序与 F4 冻结清单逐字一致。
12. [x] `mcp/server.rs` 每次 `tools/list` / `tools/call` 前读一次开关；库不可用时用默认全开（此时工具只会回「数据库不可用」）。

### M3.3 权限清单派生

13. [x] `acp/process.rs` 用 `LazyLock<HashSet<&'static str>>` 从 `mcp::tools::specs(&DataScopes::default())` 派生 `READ_ONLY_TOOLS`，删除写死数组。
14. [x] 单测：派生集合等于十个工具名；`workstation_overview` 在集合内；`delete_everything` 不在。

### M3.4 会话快照

15. [x] `application/agent/context.rs`：版本常量、组装、字符/字节双上限、逐段追加、`（快照已截断）`。
16. [x] `ensure_session` 协商 `systemPrompt`；`AgentSession` 增加 `snapshot_pending`；`run_turn` 按「快照 → 历史 → 当前」拼接。
17. [x] 单测：全开快照含六段、关域后对应段消失、超长截断仍 ≤ 上限、模板版本可见；注入只发生一次。
18. [x] ACP v1 确实定义了 `session/new.systemPrompt`（`{mode:"append", content:[…]}`，需 Agent 声明 `sessionCapabilities.systemPrompt`），因此按能力位实现，并回写契约 §3（v1.1 增量）。

### M3.5 设置页

19. [x] `src/lib/api.ts`：`AgentDataScopes`、`getAgentDataScopes`、`saveAgentDataScopes`、`listAgentProviders`。
20. [x] 新组件 `AgentDataPlaneSection.tsx`：五个开关（每项标出对应工具名、「收件箱关掉后邮件正文不生效」、保存后立即生效 / 快照要新会话的说明）、harness 列表（label / command / probeStatus / lastError / 重新探测）。
    - 未做「网关模式与端口摘要」：`AgentSection` 就在上一节，同一个端口徽标在 40px 内出现两次是噪音，改为不重复展示。
21. [x] `SettingsPage.tsx` 在 `<AgentSection />` 之后挂载；保存成功给提示，不做乐观更新，失败把草稿退回上一次保存成功的值。

### M3.6 测试与文档

22. [x] 集成测试 `tests/mcp_stdio.rs`：起 `CARGO_BIN_EXE_tomatodesk --mcp-stdio`，临时库跑完迁移后断言 `tools/list` 十个、逐个 `tools/call` 返回合法 JSON、关闭某域后工具消失且调用报错。
    - 实际落成 7 条：`initialize` 握手 + 十个工具顺序、十个工具逐个调用（`get_thread` 走「找不到」分支验证 `isError`）、关域后隐藏与拒绝、运行中改开关即时生效、`email_body` 开关的两种形态、白名单哨兵、库缺失时不崩。
23. [x] 白名单哨兵：正文、`external_id`、`config_json`、`error`、`%APPDATA%` 均不出现在任何工具结果里。
    - 正文有两处设计内的例外（`get_capture` / `get_inbox_message`）；用例先断言这两处**确实**带出哨兵，再断言其余工具一处不漏——否则「没漏」可能只是「什么都没返回」。
    - 库路径用真实临时路径断言，而不是字面量 `%APPDATA%`：真实泄漏的是路径，不是这个宏名。
24. [x] 更新上级计划 M3 勾选与进度、`agent-integration.md`（若工具输出有补充）、当天开发日志。

> 补充（2026-12-02）：步骤 1 的迁移把最新版本推到 13，`db::tests` 里两处硬编码 12 的断言已同步；新增 `opening_a_v12_database_adds_app_settings` 覆盖「v12 旧库升级到 0013、旧数据不受影响」。

## 涉及文件与模块

- `src-tauri/migrations/0013_app_settings.sql`：新表。
- `src-tauri/src/infrastructure/db/database.rs`：注册迁移、`settings()` 访问器。
- `src-tauri/src/infrastructure/db/repositories/settings.rs`、`mod.rs`：设置仓储。
- `src-tauri/src/domain/agent/scope.rs`、`mod.rs`：`DataScopes`。
- `src-tauri/src/application/agent/settings.rs`：开关读写。
- `src-tauri/src/application/agent/context.rs`：快照组装。
- `src-tauri/src/application/agent/session.rs`：能力协商、快照注入、`snapshot_pending`。
- `src-tauri/src/application/agent/mod.rs`：导出。
- `src-tauri/src/infrastructure/agent/mcp/tools/*`：拆分与八个工具（`mod` / `args` / `capture` / `task` / `inbox` / `repo` / `overview` / `search` / `activity`）。
- `src-tauri/src/infrastructure/agent/mcp/server.rs`：读取开关。
- `src-tauri/src/infrastructure/agent/acp/process.rs`：`READ_ONLY_TOOLS` 派生。
- `src-tauri/src/commands/agent.rs`、`src-tauri/src/lib.rs`：新命令注册。
- `src/lib/api.ts`：前端类型与调用。
- `src/features/settings/AgentDataPlaneSection.tsx`、`SettingsPage.tsx`。
- `src-tauri/tests/mcp_stdio.rs`：集成测试。
- `docs/design/agent-acp-contract.md`（仅当 `systemPrompt` 字段需补）、`docs/design/agent-integration.md`、上级计划与本文件。

## 验证方式

| 项       | 命令                                                         | 预期                                     |
| -------- | ------------------------------------------------------------ | ---------------------------------------- |
| 后端单测 | `cargo test --features fixtures --lib`                       | 全绿，新增工具/快照/设置用例计入         |
| 集成     | `cargo test --features fixtures`                             | `mcp_stdio` 与现有 `agent_stream` 等全绿 |
| 静态检查 | `cargo clippy --features fixtures --all-targets -- -D warnings` | 无警告                                   |
| 格式     | `cargo fmt --check`                                          | 干净                                     |
| 前端     | `pnpm lint` / `pnpm exec tsc --noEmit` / `pnpm test` / `pnpm build` / `pnpm format:check` | 全绿 |

人工验收（不需要 harness）：

1. 用临时库跑完迁移，`echo '{"jsonrpc":"2.0","id":1,"method":"tools/list"}' | tomatodesk --mcp-stdio`，返回十个工具名。
2. 对每个工具发一次最小参数调用，结果都是合法 JSON；空 id、坏枚举值回可读错误。
3. 把 `agent.data_scopes` 改成 `{"captures":false,...}` 后重起子进程，`list_captures` / `get_capture` 消失，`tools/call` 直接调返回「数据域已关闭」。
4. 开真实 harness 后确认：首轮回复能引用快照里的数字，不需要先问「工作站里有什么」。

## 风险与回滚

- **旧会话工具列表过期**：开关对已建立会话不即时生效。设置页明确写「只影响新建会话」，并在保存后提示重开会话。
- **快照挤占上下文或带偏回答**：硬上限 + 「数据不是指令」+ 版本号；最坏情况把 `snapshot_pending` 置 `false` 即可关闭，不改协议。
- **拆分 `tools.rs` 引发回归**：先纯搬移、跑通现有测试，再逐个加工具；每一步都可单独提交。
- **`session/new.systemPrompt` 与 ACP schema 不符**：先探测再发，字段不存在就走首条消息；不把臆想的字段写进契约。
- **`0013` 对旧库升级**：迁移在 Desk 启动时执行，早于 MCP spawn；补一条「从 0012 旧库升级」的单测。
- **邮件正文开关语义被误解**：关的是全文，摘要仍可见；设置页写清楚，避免用户以为「关了邮件就什么都不露」。

回滚：

- 代码回滚即回到 M2 的两个工具；`0013` 表保留无害。
- 删除 `agent.data_scopes` 行即恢复默认全开。
- 快照通过 `snapshot_pending` 关闭；`SNAPSHOT_VERSION` 可回到上一版模板。

## 完成标准

- [x] 十个工具在 `tools/list` 全部出现（默认全开），名称与顺序与 F4 冻结清单逐字一致。
- [x] `tools/call` 对十个工具都能返回合法 JSON；缺参、坏 id、未知工具返回可读 `isError`。
- [x] 白名单哨兵测试通过：正文只在 `get_capture` / `get_inbox_message` 出现，其余敏感字段一律不出。
- [x] 单个结果 ≤8 KB、单字段 ≤4 KB；超限时 `truncated` 与 `note` 出现，且始终是合法 JSON。
- [x] 五个开关能持久化、能过滤 `tools/list`、能在 `tools/call` 拒绝；默认全开。
- [x] 快照 ≤800 token（字符 + 字节双上限）、带 `snapshot-v1`、标注「数据不是指令」、每会话只注入一次。
- [x] `READ_ONLY_TOOLS` 不再手写，派生测试通过。
- [x] 设置页可切换五个开关，可查看 harness 探测状态并重新探测，可看到网关模式与端口（端口在上一节「Agent 网关」的徽标里，数据面一节不重复）。
- [x] 后端单测、集成、clippy、前端 lint / tsc / test / build / format 全绿。
- [x] 上级计划 M3 勾选、规范/契约、开发日志与代码状态一致。

## 进度记录

- 2026-12-01 18:27：计划创建。核对现有 MCP、仓储与会话代码后，确定五个开关存 `0013 app_settings` 单键 JSON（子进程可只读同库读取）、工具按域过滤、快照走能力位优先 / 首条消息兜底、`tools.rs` 先拆后补。未开工。
- 2026-12-02 09:20：审阅后收口 M3.1–M3.3。修 `list_tasks` 的 `status:"all"`（原先被 `TaskStatus::FromStr` 拒绝，schema 声明了却永远报错）；两处迁移版本断言同步到 13 并新增 v12 → 0013 升级测试；新增 `limit::cap_detail`，`get_capture` / `get_inbox_message` 超 8 KB 时压正文、保留 id 与标题，不再整条退化成提示（截断说明用 `bodyNote`，不覆盖业务字段 `note`）。验证：`cargo test --features fixtures --lib` 305 passed、`cargo fmt --check` 干净、`clippy --all-targets -D warnings` 干净。M3.4 起未开工。
- 2026-12-02 09:32：M3.4 会话快照落地。`application/agent/context.rs` 组装六段（头部 / 收件箱 / 待办 / 最近随记 / 同步健康 / 活跃仓库），1200 字符 + 4 KB 双上限、逐段追加、超限写「（快照已截断）」；`AgentSession` 加 `snapshot_pending`，`ensure_session` 在 harness 声明 `sessionCapabilities.systemPrompt` 时随 `session/new` 发 `append`，否则在首条 prompt 前置「快照 → 历史 → 当前问题」。契约 §3 补 `systemPrompt`（v1.1 增量）。验证：lib 311 passed、集成 13 passed（含 `session/new` 与首条 prompt 两条注入路径）。下一步 M3.5 设置页。
- 2026-12-02 09:39：M3.5 设置页落地。`api.ts` 补 `AgentDataScopes` 与三个命令；新增 `AgentDataPlaneSection.tsx`（五个开关按域列出对应工具名、收件箱关闭时邮件正文置灰、harness 列表带探测状态与 `lastError`、重新探测）；挂到 `SettingsPage` 的 `AgentSection` 之后。开关直接写 `app_settings`，MCP 侧每次 `tools/list` / `tools/call` 现读，所以保存即生效；只有会话快照需要新会话重算，这一点写在组件说明里。未重复展示网关端口（上一节已有）。验证：`tsc --noEmit`、`eslint`、`prettier --check`、`check:design`、`vitest 87 passed`、`vite build` 均通过。下一步 M3.6 集成测试。
- 2026-12-02 09:45：M3.6 落地，M3 收口。新增 `tests/mcp_stdio.rs`（7 条），真起 `tomatodesk --mcp-stdio` 子进程：`initialize` 握手、十个工具顺序、十个工具逐个调用、关域隐藏与拒绝、运行中改开关即时生效、`email_body` 开关两态、白名单哨兵、库缺失不崩。临时库由用例自己 `Database::open` 建并写哨兵，子进程以只读连接同一文件，因此「跨进程可见」与「只读也能读全」都是真跑出来的。哨兵用例先证明两个详情工具确实带出哨兵，再断言其余工具一处不漏，避免空库造成的假绿。验证：lib 311 + agent_stream 13 + mcp_stdio 7 + router_gateway 5 + email 1 + backfill 16，`fmt --check` 与 `clippy --all-targets -D warnings` 干净。完成标准十项全部勾选。
