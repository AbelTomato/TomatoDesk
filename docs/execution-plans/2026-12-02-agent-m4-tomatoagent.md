# 实施计划：M4 · Desk 接入 TomatoAgent（默认 harness）

- 状态：进行中（M4.1–M4.4 完成；M4.5 链路已验证，GUI 手工验收待做——原「启动阻断」已查明为外部工具向子进程注入 DLL 所致，非本仓问题）
- 创建日期：2026-12-02
- 最后更新：2026-12-02 17:21
- 上级计划：`docs/execution-plans/2026-12-01-agent-chat.md`（M4 展开，Desk 侧）
- 前置：M3 已完成（十个工具 + 快照 + 设置页 + `mcp_stdio` 集成测试）；TomatoAgent 侧 M4 已交付（`backend/dist/tomato-agent/` onedir，契约 §10 十条通过）
- 规范依据：`agent-integration.md` §4.2–§4.5、§8；`agent-acp-contract.md` §2、§3、§8、§9、§10

## 目标

Desk 能把 `tomato-agent.exe acp` 当成一个正常 harness 拉起来：命令、cwd、`TOMATODESK_LLM_*` 由 Desk 自动注入，探测能通过，会话能跑通「提问 → 工具时间线 → 带真实 id 的回答」。

完成后的判据是跨仓计划第 22 条：**把默认 harness 切到 TomatoAgent，`domain` / `application` 两层不需要为「换 harness」改代码。**

## 背景与现状

Agent 侧 M4 已完成，产物与证据（`TomatoAgent/docs/acceptance/2026-12-02-M4.5打包与M4.6验收复验.md`）：

- `backend/dist/tomato-agent/`（`tomato-agent.exe` + `_internal/`），31.34 MB。
- 契约 §10 十条 12/12 通过；第 4 条用的就是 Desk 真实 `--mcp-stdio`，工具列表十个。
- 连续 20 轮 20/20 `end_turn`，MCP 子进程无残留；握手中位约 1.0s（契约 §9 的预算是 10s，余量充足）。
- 错误码已成型：`mcp_startup_failed`、`llm_http_401`；缺配置时退出码 2 并打印 `missing config: <变量名>`。

Desk 侧三处硬缺口（2026-12-02 实读代码）：

| 缺口 | 位置 | 后果 |
| ---- | ---- | ---- |
| spawn 没有 env 参数 | `infrastructure/agent/acp/process.rs:90` `spawn(command, args, cwd)` | 契约 §8 三个必填缺失，TomatoAgent 立即退出码 2 |
| Provider 没有启动上下文与驱动类型 | `domain/agent/provider.rs`、`0012_agent.sql` | 无法表达「这个 harness 需要哪些环境变量」，也无法区分三种 harness |
| 没有描述符写入口 | `commands/agent.rs` 只有 `list_agent_providers` / `probe_agent_providers`；`lib.rs:155` 无条件 `seed_default_provider()` | 发布构建也会写一条指向 `fake-acp-agent` 的描述符；用户在界面上无法添加真实 harness |

一条隐含的连带问题：`probe_one`（`session.rs`）与 `ensure_session` 用的是同一个 `acp::spawn`，所以 env 不补的话，**探测也会恒为 `Failed`**，用户看到的是「装了但起不来」，而不是「缺配置」。

已具备、不需要重做的部分：

- 前端 `ChatPage.tsx:128–160` 已有 provider 与 model 两个选择器（模型来自 `/v1/models`）。
- `create_conversation(provider_id, model)` 已是双入参；`resolve_provider` 会按探测结果挑。
- 网关 `GatewayRuntime` 已有端口、托管/附着状态与 `router-token`（Credential Manager `router-token`）。
- stderr 已被环形缓冲持续消费（`process.rs`），不会出现 Agent 侧验收发现的「stderr 不 drain 拖慢 3.5s/轮」。

## 范围

### 包含

- 迁移 `0014`：`agent_providers` 增加 `harness` 与 `env_json`。
- `HarnessKind`（`tomato_agent` / `codex` / `opencode` / `custom`）与 `Provider.env`（非密）。
- `infrastructure/agent/drivers/`：唯一的启动上下文组装点，M4 只实现 `tomato_agent`。
- `acp::spawn` 增加 env，并补 Windows 程序解析（`.exe` / `.cmd`）。
- 探测与会话都走同一份 `LaunchContext`。
- 描述符写入口（命令 + `HarnessSection.tsx`）+ 发布构建的内置描述符播种。
- 端到端验收、错误码到中文文案的映射、文档与日志。

### 不包含

- Codex 与 `CODEX_HOME` 投影（M5，见 `2026-12-02-agent-m5-codex-packaging.md`）。
- OpenCode 描述符与 `OPENCODE_CONFIG` 投影：**推迟**。TomatoAgent 已是默认 harness，Codex 覆盖外部适配器路径，OpenCode 的 S1–S3 三个 spike 与之重复；若确认要在 v1.0.0 保留，需单独排期。
- 打包与发布（M5）。
- 任何写操作、工具审批 UI、能力票据。
- 会话级并行 harness（一个会话仍只对应一个进程）。

## 技术方案与决策

### D-M4-1 启动上下文存库，但密钥永不入库

迁移 `0014_agent_provider_launch.sql`：

```sql
ALTER TABLE agent_providers ADD COLUMN harness TEXT NOT NULL DEFAULT 'custom';
ALTER TABLE agent_providers ADD COLUMN env_json TEXT NOT NULL DEFAULT '[]';
```

- `harness` 用 `HarnessKind`（serde `snake_case`），旧库升上来一律 `custom`，行为与现在等价。
- `env_json` 是 `[{name, value}]`，只放**非密**变量（`TOMATODESK_LOG_LEVEL`、`TOMATODESK_LLM_WIRE_API` 等）。
- **写入时拒绝密钥**：`name` 命中 `*_KEY` / `*_TOKEN` / `*_SECRET` / `*_PASSWORD` 后缀，或 `value` 长度 > 256 且无空白，一律报「密钥不能存进描述符，请走凭据存储」。这条是硬规则，没有开关。
- 被否的方案：`env_json` 里放完整 env（含 key），省一次凭据读取，但库里出现明文 token，且 `tomatodesk.sqlite3` 是用户可直接打开的文件。

### D-M4-2 驱动层是唯一的组装点

```text
infrastructure/agent/drivers/mod.rs          LaunchContext、按 HarnessKind 分派
infrastructure/agent/drivers/tomato_agent.rs 四个 env + 模型解析
infrastructure/agent/drivers/codex.rs        M5 填；M4 里返回 Invalid("尚未支持")
```

```rust
pub struct LaunchContext {
    pub command: String,
    pub args: Vec<String>,
    pub cwd: PathBuf,
    pub env: Vec<(String, String)>,
    /// 需要落盘的配置文件（Codex 的 config.toml、OpenCode 的 json），M4 恒为空。
    pub files: Vec<ConfigFile>,
}

pub fn plan(
    provider: &Provider,
    conversation: &Conversation,   // 取 model；探测路径用探测专用构造
    gateway: &GatewayEndpoint,     // 端口 + 本地 token + 模型列表
) -> Result<LaunchContext, DriverError>;
```

`session.rs` 只调 `drivers::plan(...)`，不出现 `match provider.harness`。这条是跨仓计划第 22 条能否成立的唯一判据：一旦 application 层开始按 harness 分支，抽象就破了。

### D-M4-3 网关三件套的取值顺序

| 变量 | 取值 | 失败处理 |
| ---- | ---- | -------- |
| `TOMATODESK_LLM_BASE_URL` | `http://127.0.0.1:{port}/v1`，`port` 取 `GatewayRuntime` **当前**端口（不是 `preferred_port`，可能已退到随机端口） | 网关非 `Ready` → 报「网关未就绪」 |
| `TOMATODESK_LLM_API_KEY` | Credential Manager `router-token`；缺失时填占位 `tomatodesk-local`（`require_auth` 关闭时 Router 不校验） | 读取失败降级为占位值，不阻断 |
| `TOMATODESK_LLM_MODEL` | `conversation.model` 非空用它 → 否则网关 `/v1/models` 的首个 | 都为空 → 报「网关未列出模型」 |
| `TOMATODESK_LLM_WIRE_API` | 代码写死 `chat`，**不进库** | — |

网关不可用时在 spawn 之前就失败，不起一个必然 401 的进程——否则用户看到的是「模型没响应」，实际是密钥/端口问题。

### D-M4-4 探测与会话共用同一份上下文

`probe_one` 改成先 `drivers::plan`（会话参数用「网关首选模型」的临时构造），再 spawn + `initialize`。失败文案分四类，直接决定用户下一步动作：

| 情形 | 文案 |
| ---- | ---- |
| 命令找不到 | 「未找到可执行文件：<path>」（现状保留） |
| 网关未就绪 | 「网关未就绪：<mode 说明>」+ 指到设置页 |
| 进程退出（`missing config:`） | 「harness 启动失败：missing config: TOMATODESK_LLM_MODEL」——原样带出 stderr 尾部 5 行 |
| 握手超时 | 「后端无响应（10s）」 |

TomatoAgent 的退出码 2 只会走第三类，这条用例必须真跑产物，不能 mock。

### D-M4-5 spawn 增加 env 与 Windows 程序解析

```rust
pub async fn spawn(command: &str, args: &[String], cwd: &Path, env: &[(String, String)])
```

- 用 `cmd.envs(env)`，**不** `env_clear`：`tomato-agent.exe` 需要继承 `PATH`/`SYSTEMROOT`，`npx` 更需要。
- `resolve_program()`：绝对路径直接用；裸名按 `name.exe` → `name.cmd` → `name.bat` 在 PATH 上找。命中 `.cmd`/`.bat` 时用 `cmd.exe /C` 拉起——**否则 M5 的 `npx` 在 Windows 上一定 `program not found`**（Rust 的 `Command` 不走 PATHEXT）。
- 保留 `CREATE_NO_WINDOW` 与 `kill_on_drop`。

### D-M4-6 描述符入口与默认挑选

命令（`commands/agent.rs` + `lib.rs` 注册）：

- `save_agent_provider`：upsert，`id` 不可改；`harness` 非法、`command` 为空、env 名字非法都拒绝。
- `delete_agent_provider`：被会话引用时拒绝，只能 `enabled=false`——删描述符会让历史会话打不开。

播种策略：

- `seed_default_provider` 收进 `#[cfg(any(test, feature = "fixtures"))]`，发布构建不再写 `fake`。
- 新增 `ensure_builtin_provider()`：只补一条 `tomato-agent`，`INSERT ... ON CONFLICT(id) DO NOTHING`，不覆盖用户改过的命令与开关。
- 二进制解析顺序（`resolve_harness_binary`，照 `router/spawn.rs:103` 的形状写）：
  1. `TOMATODESK_TOMATO_AGENT_BIN`
  2. 主程序同级 `tomato-agent/tomato-agent.exe`
  3. 主程序同级 `resources/tomato-agent/tomato-agent.exe`
  4. 调试构建猜 `../TomatoAgent/backend/dist/tomato-agent/tomato-agent.exe`
  5. PATH 上的 `tomato-agent`
  - 全找不到：描述符仍然写入，`enabled=false` + 探测记 `Missing`，界面明确写「未随包安装」。静默不写会让用户以为功能不存在。

`pick_default_provider` 改为两级排序：`enabled && Ok` 优先，其次按 `harness` 优先级 `tomato_agent > codex > custom`，同优先级按 `id` 稳定排序。理由：库里还留着 `fake` 描述符（fixtures 或历史升级）时，纯「第一个 enabled」会挑到假 agent，表现为「能聊天但一个工具都没有」。

## 实施步骤

### M4.1 存储与领域（迁移 0014）

1. [x] 新增 `0014_agent_provider_launch.sql`，在 `database.rs` 注册；`AgentProviderRepository` 的 `PROVIDER_FIELDS` / `upsert` / `decode_provider` 同步两个新列。
2. [x] `db/tests.rs` 迁移版本断言 13 → 14；新增 `opening_a_v13_database_adds_provider_launch_columns`：旧描述符升级后 `harness = "custom"`、`env` 为空、其余字段与探测结果不变。
3. [x] `domain/agent/provider.rs` 加 `HarnessKind`、`ProviderEnv { name, value }`、`Provider { harness, env }`；`validate()` 拦截密钥后缀、空名、控制字符。
4. [x] 单测：`HarnessKind` 往返与未知值回退 `custom`（不报错，旧库友好）；`validate()` 四条拒绝路径。

### M4.2 驱动层与 spawn

5. [x] `infrastructure/agent/drivers/mod.rs`：`LaunchContext`、`ConfigFile`、`DriverError`、`plan()` 分派；`custom` 与 `opencode` 走「只透传 env，不做投影」，`codex` 在 M4 返回明确错误。
    - 偏差：`opencode` 也改成立即返回 `Unsupported("推迟到 v1.1")`。透传会让用户配出一个「能连上但没有网关配置」的 OpenCode，比明确报错更难排查。
6. [x] `drivers/tomato_agent.rs`：四个变量按 D-M4-3 组装；model 解析三级回退；网关非 Ready 时 `DriverError::GatewayNotReady`。
7. [x] `GatewayRuntime` 增加 `endpoint()`：返回当前端口、token 是否可用、模型列表（无实例时端口仍是当前值，模型空）。`AgentRuntime` 持有 `Option<Arc<GatewayRuntime>>`，`lib.rs` 调整构造顺序为「先 gateway、再 agent」。
8. [x] `acp::spawn` 加 env 参数；`resolve_program()` + `cmd /C` 分支；`probe_one` / `ensure_session` / 集成测试三处调用点同步。
9. [x] 单测：`tomato_agent` 四种缺项各自的错误文案；`resolve_program` 对 `.cmd` 的解析（用临时目录造一个 `fake.cmd`）；env 覆盖同名变量的行为。

### M4.3 探测与会话接线

10. [x] `probe_one` 改走 `drivers::plan`，失败四类文案落地；网关未就绪时不 spawn。
11. [x] `ensure_session` 改走 `drivers::plan`（含会话 model）。
12. [ ] 新增集成测试 `tests/tomato_agent_session.rs`（`#[ignore]`，需 `TOMATODESK_TOMATO_AGENT_BIN` 指向真实产物）：`initialize` → `session/new`（断言快照随 `systemPrompt` 或首条 prompt 出现一次）→ 一轮 `session/prompt` 到 `end_turn` → 取消一轮。
    - 偏差：先落了 `tests/tomato_agent_handshake.rs`（`#[ignore]`），覆盖 `drivers::plan` → `spawn` → `initialize`，已实跑通过。`session/new` 与 `prompt` 需要能用的上游渠道，留到 M4.5 端到端一起做。
13. [ ] 缺 env 的负向用例：手工把 `TOMATODESK_LLM_MODEL` 置空，断言探测回 `Failed` 且 `last_error` 含 `missing config`。
    - 偏差：产物行为已手工验证（退出码 2 + `missing config: TOMATODESK_LLM_MODEL`，`probe_one` 会带上 stderr 尾部 5 行），但还没有走 `probe()` 的自动化用例——它需要一条就绪的网关，留到 M4.5。

### M4.4 描述符 UI

14. [x] `src/lib/api.ts`：`AgentProvider` 类型补 `harness` / `env`，新增 `saveAgentProvider` / `deleteAgentProvider`。
15. [x] 新增 `src/features/settings/HarnessSection.tsx`：列表（label / harness / command / 探测徽标 / `lastError` / 默认徽标 / 重新探测）、新建与编辑表单（harness 下拉、command、args 按行、env 键值按行）、删除按钮（内置项与「被会话引用」都给出对应说明）。
    - 偏差 1：**启用开关移进编辑表单**，不在列表行内即时切换。行内切换会绕开「显式保存」——同一页里数据面开关是草稿、harness 开关即时生效，用户会以为后者也还没生效。
    - 偏差 2：`cwd` 不做只读展示。它由后端固定为 `agent-sandbox/<id>`，展示出来只是噪音；真要查路径看库更快。
    - 偏差 3：**数据面里原来的只读 harness 列表与探测按钮已移除**，改成一句指向本分区。两处列同一批数据，但一边缺 harness/env 信息，迟早会出现两处结论不一致。
    - 附带：`Field` 抽到 `src/features/settings/Field.tsx`，`AgentSection` 改用同一份（原先各自内联一份）。
16. [x] 默认 harness 徽标：前端按后端同一条规则算（`enabled` 优先、再 `probeStatus == ok`、再 harness 优先级、再 id）。禁用或删除当前默认项时，提示里点名「对话页会改用 <下一个>」；没有其它启用项时直接说「新建对话会失败」。
17. [x] `SettingsPage.tsx` 顺序为「网关 → harness → 数据面」，先选执行者，再调它能看什么。

### M4.5 验收与收口

18. [ ] 端到端手工验收：设置页确认 `tomato-agent` 探测 `ok` → 新建会话选它 → 问「我最近收了什么」→ 工具时间线出现 `list_inbox` 或 `search_workstation` → 回答带真实 id。
    - 已完成（自动化，`tests/m45_real_agent.rs`，`--ignored`）：真实产物 + 真实网关下，探测 `Ok` → `session_ready`（`agent=TomatoAgent`）→ 一轮 prompt 有明确结局（占位上游时 `failed:protocol_error:model request failed(-32603)`）。
    - 未完成：GUI 手工点选（阻断见下）、真实上游下的工具时间线与真实 id。
    - **阻断（已解除）**：此前在 WorkBuddy 的集成终端里启动时，用户 `setup` 不执行——窗口与 WebView2 外壳都在，但数据库没打开、描述符没播种。根因是外部工具把 `tsbx.dll` 注入子进程，`msedgewebview2.exe` 加载它被代码完整性（`CodeIntegrity/Operational` 事件 3033）拦下，Chromium 渲染进程起不来，`WebviewWindowBuilder::build()` 永久等待 controller。改用系统终端启动后窗口正常，M4.5 验收不受影响；详见 `docs/development.md`「常用命令」与 12-02 开发日志 18:05 / 18:09 两条。
19. [ ] 契约 §10 在 Desk 真实链路复跑第 5、6、8、10 条（4 已由 Agent 侧用 Desk 二进制验过，复跑一次确认 M3 后的十个工具）。
20. [x] 错误码到文案的映射：`mcp_startup_failed` → 「数据面启动失败，检查 Desk 数据库」；`llm_http_401` → 「渠道鉴权失败」；`missing config:` → 「harness 配置缺失」；其余 `-32603` 带 stderr 尾部一行。
    - 实现为 `application/agent/failure.rs` 的 `classify(error, stderr_tail)`，落四个 code：`harness_config_missing` / `llm_auth_failed` / `mcp_startup_failed` / `llm_unreachable`；不命中时保持原 code 与原话。会话建立失败走 `AgentError::Launch`，映射成 `validation`。
21. [ ] 验证矩阵跑完（见下），`docs/development.md` 补「本地接 TomatoAgent」一节（产物路径、`TOMATODESK_TOMATO_AGENT_BIN`、手工跑 `tomato-agent acp` 的方法）。
22. [ ] 上级计划 M4 的 19–22 勾选与偏差记录；当天开发日志。

## 涉及文件与模块

- `src-tauri/migrations/0014_agent_provider_launch.sql`：两个新列。
- `src-tauri/src/infrastructure/db/database.rs`、`repositories/agent_provider.rs`、`db/tests.rs`。
- `src-tauri/src/domain/agent/provider.rs`、`mod.rs`。
- `src-tauri/src/infrastructure/agent/drivers/{mod,tomato_agent,codex}.rs`：新增。
- `src-tauri/src/infrastructure/agent/endpoint.rs`：新增，`GatewayEndpoint` 快照。
- `src-tauri/src/infrastructure/agent/acp/process.rs`：`spawn` 加 env、`resolve_program`。
- `src-tauri/src/application/agent/session.rs`：`probe_one`、`ensure_session`、`pick_default_provider`、`ensure_builtin_provider`、`seed_default_provider` 收进 fixtures。
- `src-tauri/src/application/agent/gateway.rs`：`endpoint()`。
- `src-tauri/src/commands/agent.rs`、`dto.rs`、`lib.rs`：两个新命令、构造顺序。
- `src/lib/api.ts`、`src/features/settings/HarnessSection.tsx`、`SettingsPage.tsx`。
- `src-tauri/tests/tomato_agent_session.rs`：新集成测试。
- `src-tauri/tests/tomato_agent_handshake.rs`：新集成测试（真实产物握手，`#[ignore]`）。
- `docs/development.md`、上级计划、本文件、`docs/development-logs/2026-12-02.md`。

## 验证方式

| 项 | 命令 / 步骤 | 预期 |
| -- | ----------- | ---- |
| 迁移 | `cargo test --features fixtures --lib` | v13 → 14 升级用例通过，旧断言同步 |
| 驱动层 | 同上 | 四种缺项文案、`.cmd` 解析、env 覆盖全绿 |
| 集成 | `cargo test --features fixtures` | 既有全绿；`tomato_agent_session` 在 `#[ignore]` 下手工跑通 |
| 探测 | 设置页点「重新探测」 | `tomato-agent` 为 `ok`；故意改坏命令 → `missing`，清空 model → `failed` + `missing config` |
| 端到端 | 新建会话问「我最近收了什么」 | 工具时间线有调用，回答带真实 id |
| 取消 | 出一半按 Esc | 3s 内收尾，无后续 chunk |
| 负向 | 关掉网关后新建会话 | 「网关未就绪」，不出现「模型没响应」 |
| 抽象判据 | `git diff --stat` 检查 | `domain` 只多枚举与字段，`application` 无 `match harness` |
| 静态检查 | `cargo fmt --check`、`cargo clippy --features fixtures --all-targets -- -D warnings` | 干净 |
| 前端 | `pnpm lint` / `tsc --noEmit` / `test` / `build` / `format:check` | 全绿 |

## 风险与回滚

- **密钥被写进 `env_json`**：写入层拒绝密钥后缀；`save_agent_provider` 有专门用例；文档写明「密钥只走 Credential Manager」。
- **探测与会话两套组装漂移**：两者共用 `drivers::plan`，单测直接断言同一 provider 两次组装结果一致。
- **`0014` 对旧库**：只加列不改列，`DEFAULT 'custom'` 让旧描述符行为等价；回滚只需要忽略新列。
- **网关端口变化**：`endpoint()` 取当前端口而非 `preferred_port`，随机端口回退时不会指向空端口。
- **TomatoAgent 产物只在分支上**：验收指向 `backend/dist/`（分支 `codex/github-open-source-contribution`）。描述符记录的是绝对路径，分支合并后重新探测一次即可；M5 打包固定用合并后的产物。
- **pick 排序改动的副作用**：fixtures 下的 `fake` 描述符可能与 `tomato-agent` 竞争默认位，用「harness 优先级」明确 TomatoAgent 优先，集成测试锁住。
- **回滚**：`agent.enabled=false` 回到 v0.9.x 行为；删 `0014` 的两列不影响读取（代码回滚即忽略）；描述符可在设置页禁用而不删。

## 完成标准

- [ ] `tomato-agent` 描述符存在且探测 `ok`，是默认 harness。
- [ ] 新建会话选它可完成一轮问答，工具时间线出现真实调用，回答带真实 id。
- [ ] 缺 model / 网关未起 / 命令不存在三种情形都给出可读文案，且不出现「模型没响应」这类误导。
- [ ] `ensure_session` 与 `probe_one` 都只调 `drivers::plan`，`application` 层无 `match harness`。
- [ ] `fake` 描述符只在 `--features fixtures` 下写入，发布构建首次启动只写 `tomato-agent`。
- [ ] 契约 §10 的 5/6/8/10 在 Desk 真实链路复跑通过。
- [ ] 后端单测 / 集成 / clippy / fmt 与前端 lint / tsc / test / build / format 全绿。
- [ ] 上级计划、`docs/development.md`、开发日志与代码状态一致。

## 进度记录

- 2026-12-02 20:56：**首句必挂的 `-32602` 修掉：`mcpServers[].env` 形状错。**
  - 现象：对话页发第一句就变成「协议错误：Invalid params（-32602）」+「后端返回了无法解析的内容」。
  - 根因：Desk 把 `env` 当对象发（`{"TOMATODESK_DB_PATH": ...}`），ACP v1 schema 是 `EnvVariable[]`（`[{name, value}]`）。对端 pydantic 校验失败 → `session/new` 直接 -32602，会话从未建立。用真实 `tomato-agent.exe acp` 双向复现：对象形态 -32602、数组形态返回 `sessionId`。
  - 修复：`mcp_server_entry` 改发数组；`JsonRpcError` 保留 `data`（业务 code 或首条 schema 错误的 `loc` + `msg`）；错误文案补阶段名；新增 `request_rejected` 归类，避免 -32602 被当成上游/数据面故障；前端补标签。
  - 覆盖缺口：`tests/agent_stream.rs` 与 `m45_real_agent.rs` 都不校验 `mcpServers` 形状（前者用 fake harness，后者刻意不注入 MCP），所以只有真实 harness 能暴露它。单测锁定 `env` 必须是数组。

- 2026-12-02 18:09：**GUI 阻断解除，改在系统终端验收。**
  - 用户在 WorkBuddy 之外的终端启动，窗口与对话页正常（顶栏 `网关 0.2.0 · 1 模型 · 端口 65194`、harness `TOMATOAGENT`）。
  - 根因：外部工具向子进程注入 `tsbx.dll`，被代码完整性拦在 `msedgewebview2.exe`，渲染进程起不来 → `build()` 等 controller 永久阻塞。与产品代码、WebView2 运行时无关；反证是同一运行时下 `SearchHost` 重启后仍能正常拉起 renderer。
  - 18 的阻断段落已改为「已解除」，`docs/development.md` 增加「别在带进程注入的 shell 里跑 GUI」。
- 2026-12-02 17:21：**真机跑通链路，GUI 被启动问题挡住。**
  - 手工起 Router（`%APPDATA%\com.tomatodesk.app.dev\router\router.toml` 的最简配置：`auth.type=none` + 一个占位模型 `tomatodesk-probe`），`/v1/models` 正常返回，Desk 判定 `ready`。
  - 新增 `tests/m45_real_agent.rs`（`#[ignore]`）：真实产物 + 真实网关，实测输出
    `gateway: ready=true models=["tomatodesk-probe"]` / `probe: status=Ok` / `session_ready: agent=Some("TomatoAgent")` / `turn outcome: failed:protocol_error:model request failed(-32603)`。8.65s 跑完。
  - 顺手暴露问题：`-32603` 的原始 message 直接透给前端（步骤 20 要做的映射），占位上游时用户看到的是「协议错误：model request failed」，应当归类成「渠道请求失败」。
  - GUI 侧：`pnpm tauri:dev` 编译通过、窗口与 WebView2 都起来，但用户 `setup` 不执行（证据见步骤 18 的阻断说明）。四条排查都已排除：与 global_shortcut 无关（临时移除后现象不变）、与 WebView2 用户数据目录无关（`WEBVIEW2_USER_DATA_FOLDER` 指到空目录后现象不变）、非构建产物陈旧（exe 时间与编译一致）、非 panic（stderr 无输出）。根因未定位，属 Tauri/tao 启动层问题。
- 2026-12-02 16:55：**M4.4 落地（描述符 UI），M4.5 未做。**
  - `api.ts`：`AgentProvider` 补 `harness` / `env`；新增 `AgentHarness`、`AgentProviderEnv`、`saveAgentProvider`、`deleteAgentProvider`。
  - 新增 `HarnessSection.tsx`：列表 + 内联编辑表单 + 新增 + 删除确认 + 探测。harness 下拉只给 `tomato_agent` / `codex` / `custom`（`opencode` 后端直接拒），切换时把各 harness 的启动差异写在字段提示里。
  - 前端复刻了一条 `envIssue()`（密钥后缀 / 裸 `KEY|TOKEN|SECRET|PASSWORD` / 非法名）：后端只回一句话，这里能定位到具体那一行。两处规则同源，后端是唯一真源。
  - 默认徽标与后端 `pick_default_provider` 同一规则；禁用 / 删除默认项时提示「对话页会改用 <下一个>」，无其它启用项则直说「新建对话会失败」。
  - `AgentDataPlaneSection` 去掉只读 harness 列表与探测按钮（改由本节负责），文案改为指向上一节。
  - 验证：`tsc --noEmit`、`eslint`、`prettier --check`、`vitest run`（87 通过）、`vite build` 全过。未跑 `tauri dev` 实机点选。
- 2026-12-02 16:47：**M4.1–M4.3 落地，M4.4（描述符 UI）与 M4.5 未做。**
  - 迁移 0014：harness + env_json；仓储补 insert_if_absent（只补不覆盖）、delete、conversation_count。
  - 领域：HarnessKind（未知值降级 custom，不加 CHECK）、ProviderEnv、Provider::validate()（拒密钥后缀 / 裸 TOKEN / 超长无空白值 / 空命令与空 cwd）。
  - 驱动层：infrastructure/agent/drivers/，plan() 是唯一分派点；tomato_agent.rs 组装四个变量并按 set_env 去重覆盖；custom 只透传；codex / opencode 明确 Unsupported。
  - 网关：新增 GatewayEndpoint（infrastructure/agent/endpoint.rs）与 GatewayRuntime::endpoint()，端口取当前端口；AgentRuntime 用 with_gateway 持有它，lib.rs 装配顺序改为先网关、再 agent。
  - spawn：acp::spawn 增加 env（envs 注入、不 env_clear）+ resolve_program（PATH 上补 .exe/.cmd/.bat，批处理经 cmd.exe /C 拉起）。探测与会话共用 launch_context()，probe_one 失败时带 stderr 尾部 5 行。
  - 播种：bootstrap_providers() = ensure_builtin_provider() + fixtures 下的 seed_default_provider()；pick_default_provider 改为「探测通过 → harness 优先级 → id」三段排序。
  - 描述符写入口：save_agent_provider / delete_agent_provider 命令 + SaveAgentProviderInput；save_provider 强制归位 cwd（agent-sandbox/<id>）、kind=acp、沿用库里探测结果；被会话引用时拒绝删除。
  - 验证：cargo test --features fixtures 336 通过；clippy -D warnings 与 fmt 干净。真实产物握手实测通过（tests/tomato_agent_handshake.rs，--ignored）：协议 1、agentInfo.name 为 TomatoAgent、声明 systemPrompt；缺 MODEL 时退出码 2 且打印 missing config: TOMATODESK_LLM_MODEL。
  - 下一步：M4.4 描述符 UI（HarnessSection.tsx + api.ts），再做 M4.5 端到端与契约复跑。

- 2026-12-02 15:40：计划创建。核对 Agent 侧交付物（onedir 31.34MB、契约十条通过）与 Desk 代码后，确认三处硬缺口（`spawn` 无 env、`Provider` 无启动上下文、无描述符写入口），并指出 `probe_one` 与 `ensure_session` 共用 spawn 会连探测一起失败。定了六个决策：env 入库但拒密钥、驱动层唯一组装点、网关三件套取值顺序、探测与会话共用上下文、spawn 加 env 并补 `.cmd` 解析、内置描述符只补不覆盖。OpenCode 推迟到 v1.1。
