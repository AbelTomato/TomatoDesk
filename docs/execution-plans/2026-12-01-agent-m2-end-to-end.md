# 实施计划：M2 · 端到端（Desk + Router）

- 状态：已完成（M2.1–M2.3、M2.5–M2.7 完成，端到端由 TomatoAgent 与 Codex 两条 harness 在 runbook T2/T3 跑通；M2.4 OpenCode 明确推迟到 v1.1）
- 创建日期：2026-12-01
- 最后更新：2026-12-16
- 上级计划：`docs/execution-plans/2026-12-01-agent-chat.md`（M2 展开）
- 前置：M0 已完成（Router `0.2.0`，63 单测 + 16 集成）、M1 已完成（Desk 骨架，196 单测 + 7 集成）
- 规范依据：`docs/design/agent-integration.md` §3.2、§4、§5.3–§5.7、§6、§8

## 0. 结论先行

M2 的验收目标只有一句：**在 Desk 里用真实 harness 提问「我最近收了什么」，Agent 通过 Router 出网、通过 MCP 读工作站数据，回答里带真实条目与 id。**

拆成六件事，顺序按「能独立验证」排：

| 阶段 | 内容 | 为什么排这个位置 | 估时 |
| ---- | ---- | ---------------- | ---- |
| M2.1 | F3 契约回执（已完成，见 §1） | 冻结物不回执，后面所有代码都是猜着写 | 0.5h（已做） |
| M2.2 | Router 托管/附着 + `router.toml` 投影 | 一切出网的地基；可独立验证「Desk 能拉起 Router 并列出模型」 | 1.5d |
| M2.3 | MCP 数据面最小集（stdio，两个工具） | 可独立验证：手工喂 JSON-RPC 帧就有真实条目 | 1d |
| M2.4 | OpenCode 描述符 + 配置投影 + 模型/后端选择 | 先不挂 MCP 打通出字，再接数据面，故障面小一半 | 1.5d |
| M2.5 | 合体 + 多轮语义（会话重放） | 端到端就在这里过线 | 1d |
| M2.6 | 表单 + 保存闸（`--check` → 落盘 → `reload`） | 出口判据之一，但不阻塞 M2.5 的手工验收 | 1.5d |
| M2.7 | 收口：负向用例、文档、日志 | — | 0.5d |

合计约 7 人日，关键路径 M2.2 → M2.4 → M2.5。

## 1. F3 契约回执（M0.5，已完成）

用 Router `target/release/tomato-router.exe`（9,640,448 字节）在 `127.0.0.1:18788` 起实例，逐项核对冻结物。**结论：字段与形状可照写，但发现一处规范未覆盖的缺口（见 1.3）。**

### 1.1 实测样例

`GET /healthz`：

```json
{"features":["responses","chat"],"instance_id":"8eb4af97-337f-4d5f-b5f4-0fd0e6e55e76",
 "pid":2444,"providers":4,"requests_total":0,"service":"tomato-router","status":"ok",
 "uptime_seconds":5,"version":"0.2.0"}
```

`GET /readyz`：`{"available_providers":4,"status":"ready","total_providers":4}`

`GET /v1/models`：`{"data":[{"created":1796114798,"id":"gpt-6-luna","object":"model","owned_by":"tomato-router"}, …],"object":"list"}`

`GET /admin/status`：顶层 `instance_id` / `listen` / `pid` / `providers[]` / `routes[]`；每个 provider 含 `id`、`name`、`base_url`、`wire_api`、`breaker`、`consecutive_failures`、`cooldown_ms_remaining`、`inflight`、`queue_depth`、`auth{ok,detail}`、`last_error`。

`--check --structure-only --check-json` → `{"errors":[],"ok":true,"stage":"structure"}`，退出码 0。
`--check --check-json` → `{"errors":[],"ok":true,"stage":"runtime"}`，退出码 0。
`POST /v1/chat/completions`（真实上游 `gpt-6-luna`）帧序列：`role` 首帧 → `content` delta → `finish_reason:"stop"` → `usage` 帧 → `data: [DONE]`，与计划 §R1.2 一致。

### 1.2 Desk 侧判定顺序（照此实现）

```
GET /healthz
  service != "tomato-router"        → 端口被别的进程占，报端口冲突，走随机端口
  features 不含 "chat"              → 「网关版本过老，请升级 Router」
  service 匹配 + 含 chat            → 可附着/可托管
```

三条实现注意：

1. 键按字母序输出，**解析不得依赖顺序**。
2. `/v1/models` 的 `created` 是 Router 启动时间，不是模型发布时间——不要拿它做缓存键。
3. `/v1/models` 只给客户端模型名（模型映射的 key），正好是 Desk 要显示的，不需要再拉 provider。

### 1.3 发现的一处缺口：附着模式拿不到「是否需要本地 token」

`/healthz` 不返回 `require_auth`。若用户自己起的实例开了 `require_auth = true`，Desk 附着后调 `/v1/models` 会直接 401，而 `healthz` 一切正常——表现为「网关明明活着，界面说不可用」。

M2 的处理（不改 Router 契约，避免 F3 冻结后双端同改）：

- 探测顺序改为 `/healthz` → `/v1/models`，后者 401 即判「该实例要求本地令牌」。
- UI 给一个「本地令牌」输入框，存 Credential Manager，键名 `tomatodesk:router-token`。
- 令牌只用于 Desk → Router 的本地调用，与上游密钥无关（规范 §5.7 仍然成立）。

这条也回给 Router 侧知悉：若后续想省掉这次 401 探测，可在 `/healthz` 加 `auth_required`，但那属于 F3 之后的双端同改，M2 不依赖它。

## 2. 与既有计划不一致、必须先定的四处

实读代码后发现跨仓计划 M2 的表述有四处与现状不符。不先定这四条，写下去就是返工。

### 2.1 「复用现有 loopback bridge 的鉴权」——Desk 里没有 loopback bridge

`src-tauri/Cargo.toml` 没有 axum / hyper / warp 任何一个，`src-tauri/src` 里也没有监听端口的代码。跨仓计划第 14 条「Streamable HTTP 端点，复用现有 loopback bridge 的鉴权」基于一个不存在的组件。

两条路：

| 方案 | 成本 | 收益 | 风险 |
| ---- | ---- | ---- | ---- |
| A. 新增 axum + `127.0.0.1:0` + 随机 token | 新依赖树、端口与生命周期、鉴权中间件 | 与规范 §6.1 一致；工具能读内存态 | 多一套服务要管；关窗/崩溃要收干净 |
| **B. stdio 优先：同二进制 `--mcp-stdio` 子命令**（建议） | 一个子命令 + 一个只读 SQLite 连接 | 零端口、零 token、工具代码同 crate 直接复用仓储；进程随 harness 生死 | 拿不到内存态（v1.0.0 十个工具全是 DB 读，用不上） |

**已定：选 B，stdio 优先（2026-12-01 确认，规范 §6.1 已改，记入 D18）。** 理由：

1. ACP 的 `mcpServers` 两种形状里，stdio 是三个 harness 的公共下限，HTTP 反而是可选项（还要 harness 声明 `mcpCapabilities.http`）。先做兼容性最好的那条。
2. 只读数据面全部落在 SQLite，`tomatodesk --mcp-stdio` 用 `rusqlite` 只读连接就能覆盖，不需要 Desk 主进程参与。
3. 少一套「本地 HTTP 服务 + 令牌 + 端口占用 + 退出清理」的复杂度，而它换来的能力 v1.0.0 用不上。

代价与补偿：HTTP 端点推迟到真正需要时（Codex 要求 remote MCP，或工具要读内存态）。届时加端点即可，`session/new` 的形状不用变。MCP server 不是独立可执行文件，是主程序的子命令，因此打包时也不需要额外声明 resources 条目。

### 2.2 `create_conversation` 写死 `DEFAULT_PROVIDER_ID = "fake"`

`application/agent/session.rs:36` 与 `:135` 的 `seed_default_provider` 每次启动 upsert 假 agent，`create_conversation` 只认这个 id。M2 接真实 harness 后：

- 旧会话全部指向 `fake`，一打开就「未安装」；
- 新会话无法选后端，切换 harness 无从谈起。

处理：`create_conversation(provider_id, model)` 改成双入参；`seed_default_provider` 降级为 `--features fixtures` 下才写，发布构建改由设置页的「探测」写入真实描述符（OpenCode / Codex / TomatoAgent 各一条，`enabled` 按探测结果）。`agent_providers` 表已有全部字段，不需要迁移。

**2026-12-01 18:10 核对：只完成了前一半。** `create_conversation` 已是双入参，`resolve_provider` 会按探测结果挑；但 `lib.rs:152` 仍无条件调用 `seed_default_provider()`，发布构建也会写入指向不存在的 `fake-acp-agent` 的描述符；也没有 provider 的新增/更新命令与设置页入口。这一半并入 M2.4 的 14a。

**同一处还有第二个缺口：`acp::spawn(command, args, cwd)` 没有 env 参数。** `Provider` 结构也没有环境变量或配置投影字段，所以 OpenCode 拿不到 `OPENCODE_CONFIG`、TomatoAgent 拿不到 `TOMATODESK_LLM_*`、Codex 拿不到 `CODEX_HOME`。三个 harness 共用这一条启动上下文，并入 M2.4 的 13a。

### 2.3 `session/prompt` 没有首块 / 块间超时（M1 偏差 #8）

M1 按计划「不设上限」实现，假 agent 不会挂。真实 harness 卡在工具调用上时会永远转圈，用户只能取消。M2 补契约里的两条：**首块 45s、块间 90s**，超时按 `turn.failed`（`error_code = "timeout"`）收尾，文案区分「模型没响应」与「用户取消」。

### 2.4 `session/request_permission` 恒回 `cancelled`，可能挡掉 MCP 工具

`acp/process.rs:285` 的 `reply_to_agent_request` 对所有 harness 主动请求一律拒绝，`session/request_permission` 回 `{"outcome":{"outcome":"cancelled"}}`。只读场景下这个默认是对的，但**如果 harness 把「执行 MCP 工具」也算作需要批准的调用**，Agent 会一直拿不到授权，表现为「它说要去查，然后什么也没查」。

M2.4 必须实测这一点。若确实被挡：对 `session/request_permission` 改成「只批准 MCP 只读工具的调用，其余仍拒绝」，判据是请求里的 `toolCall.kind == "read"` 或工具名在白名单内。这条要在代码里写清理由，否则以后会被当成「偷偷放宽了权限」。

### 2.5 规范自相矛盾：`--parent-pid` 与「托管实例不随 Desk 退出」

§5.2 第 4 条说父进程绑定「只在托管模式使用」，§5.3 又要求托管实例在 Desk 退出时**不关停**（Codex Desktop 也在用 8787）。两者不可能同时成立——传了 `--parent-pid`，Desk 一关 Router 就自退，Desktop 立刻断流，直接违反出口判据「关掉 Desk 后 Codex Desktop 仍可用」。

以 §5.3 为准：**托管模式默认不传**，参数保留给显式要求「随 Desk 退出」的场景。已改规范 §5.2 第 4 条并记入 D19。遗留的孤儿进程不需要额外机制：下次启动探测到端口上已有 Router 就附着。

## 3. 环境事实（开工前确认过）

| 项 | 现状 | 对 M2 的影响 |
| -- | ---- | ------------ |
| `opencode` | **未安装**（`which opencode` 无结果） | M2.4 第一步要装，或先接 `npx -y @zed-industries/codex-acp` 验契约 |
| `node` / `npx` | v22.22.2 可用 | Codex 路径随时可验 |
| Router 产物 | `target/release/tomato-router.exe`，9.6MB，实测 chat 入口对真实上游可用 | 托管模式的 spawn 对象现成 |
| 8787 | 当前无进程（Codex Desktop 未运行） | 开发期仍全程用 18787/18788，避免以后撞车 |
| `keyring` | 已在依赖里（`windows-native`） | 上游密钥与本地令牌都走 Credential Manager，无需新依赖 |

## 4. 实施步骤

### M2.1 · F3 回执（已完成）

1. [x] 用 release 二进制逐项核对 `/healthz`、`/readyz`、`/v1/models`、`/admin/status`、`--check` 两段式与 chat 帧序列，结论写入本文 §1。
2. [x] 记录 §1.3 的 401 缺口与处理方式。

### M2.2 · Router 托管 / 附着（`infrastructure/agent/router/`）

3. [x] `probe.rs`：`GET /healthz`（500ms 超时）→ 判定顺序照 §1.2 → 再 `GET /v1/models`（401 判「需令牌」）→ 返回 `RouterMode::{Absent, Ready, TooOld, TokenRequired, Foreign}` 与 `RouterStatus{pid, instance_id, version, models, detail}`。
4. [x] `config.rs`：Desk 侧数据结构 → TOML 投影。字段只覆盖规范 §5.4 表单那三组（provider / 模型映射 / 路由链），`api_key_env` 只写变量名，值在 spawn 时注入。
5. [x] `spawn.rs`：托管路径 = 生成 `router.toml` 到 `app_data/router/` → `tomato-router.exe --config <path> --listen 127.0.0.1:8787` → 轮询 `/healthz`（上限 10s）→ 失败则带出 stderr 尾部 5 行。**不传 `--parent-pid`**（见 §2.5）。
6. [x] 退出时**不关停**托管实例（规范 §5.2）：`ManagedRouter` 不实现 Drop 里 kill，只有显式 `shutdown()` 才停。
7. [x] 附着路径：不 spawn、不改配置，只读 `/v1/models` 与 `/admin/status`；UI 标「使用外部网关实例」。探测、401 判定与 `/admin/status`（`read_providers`）读取已完成，模式标注由 `GatewaySource` 带回界面。
8. [x] 端口策略：优先 8787；被非 Router 占用时退随机端口，并在 UI 明示「Codex Desktop 需改配置才能共用」。常量、`TOMATODESK_ROUTER_PORT` 覆盖与 `free_port()` 回退均已完成。

**这一阶段的独立验收**：Desk 启动后能列出 3 个模型；杀掉 Desk 进程后 Router 仍在；再启动 Desk 走附着而不是重复 spawn。

### M2.3 · MCP 数据面最小集（stdio）

9. [x] `src-tauri/src/main.rs` 在 Tauri 初始化前拦 `--mcp-stdio`，转发到 `infrastructure/agent/mcp` 的 `run_stdio()`；实现 `initialize` / `tools/list` / `tools/call` / `ping`，JSONL over stdio，日志只走 stderr。
10. [x] 两个工具：`workstation_overview`（计数 + 最近 5 条随记 + 最近 3 次同步）、`search_workstation`（随记走 FTS5，待办与收件箱走 LIKE）。
11. [x] 字段白名单逐字段列出（不出 `body`、不出 `payload_json`）；单次响应 8KB 硬截断带 `truncated`。完整白名单与按域开关留 M3。
12. [x] `session/new` 的 `mcpServers` 注入：`{name:"tomatodesk", command:<exe 绝对路径>, args:["--mcp-stdio"], env:{TOMATODESK_DB_PATH}}`。**未加**会话级随机串（原本想用来把会话写进日志，但工具侧没有日志出口，加了也读不到，等 M3 需要时再加）。

**独立验收**：`echo '{"jsonrpc":"2.0","id":1,"method":"tools/call",...}' | tomatodesk.exe --mcp-stdio` 能拿到真实条目与 id，不需要任何 harness。

### M2.4 · OpenCode 描述符与配置投影

13. [ ] 装 OpenCode（`npm i -g opencode-ai` 或官方安装脚本），确认 `opencode acp` 能起。**本机尚未安装，这一条没做。**
13a. [ ] **启动上下文（env / 配置投影）**：`Provider` 增加启动环境与配置投影入口，`acp::spawn` 接收 env map。OpenCode 的 `OPENCODE_CONFIG`、TomatoAgent 的 `TOMATODESK_LLM_*`、Codex 的 `CODEX_HOME` 共用这一条路径。当前 `spawn(command, args, cwd)` 没有 env，三个 harness 都接不上（见 §2.2 末段）。
14. [ ] 描述符：`kind=acp`、`command="opencode"`、`args=["acp"]`、`cwd`=空沙箱、`endpoint=chat`、`mcp_injection=acp`、`readonly=true`。
14a. [ ] **描述符入口**：新增 provider 的新增/更新命令与设置页 Harness 区（探测状态、启用开关）；`seed_default_provider` 收进 `--features fixtures`，发布构建不再写 fake 描述符。
15. [ ] 投影 `OPENCODE_CONFIG`：`providers.tomatodesk`（`settings.baseURL` 指向 `http://127.0.0.1:8787/v1`、`env:["TOMATODESK_LLM_KEY"]`）+ 顶层 `model` + `policies` deny 编辑与 shell。生成文件必须**自包含**（`OPENCODE_CONFIG` 可能是整体替换，见 §5 spike）。
16. [x] 会话入参改造（§2.2）：`create_conversation(provider_id, model)`；未指定时按「探测通过优先」挑一个启用的 harness；前端加后端与模型两个选择器（模型来自 `/v1/models`）。
17. [x] 补 `session/prompt` 首块 45s / 块间 90s 超时（§2.3）：用 `watch` 版本号做看门狗，任何 `session/update` 都算「还活着」；超时先发 `cancel` 而不是杀进程，文案区分「没开始」与「卡住」。
18. [ ] spike 结论落地：`session/request_permission` 已按 §2.4 放行只读工具（`workstation_overview` / `search_workstation` + ACP `kind=read`，只给 `allow_once`），契约 §7 已同步为「只读放行一次、其余拒绝」，**真实 harness 是否真会问仍需 OpenCode 复验**；`READ_ONLY_TOOLS` 目前写死两个，M3 改为从 `mcp::tools::specs()` 派生；`OPENCODE_CONFIG` 替换还是合并、`opencode acp` 是否连共享后台服务，随 13–15 一起做。

**独立验收**：不注入 MCP，先让 OpenCode 正常出字（证明 Router + 投影 + 模型选择都对），再注入 MCP 看工具是否出现。

### M2.5 · 合体与多轮语义

19. [ ] 端到端跑通：提问「我最近收了什么」→ 工具时间线出现 `search_workstation` → 回答带真实条目与 id。**阻塞于 M2.4（没有真实 harness 可跑）。**
20. [x] **会话重放**（规范 §3.1 坑 2 / D15）：`loadSession` 为 false，Desk 重开会话时把最近 6 轮拼进首条 prompt；单条裁剪 1500 字、总量 6000 字，超预算从最早一轮丢。只在**新起的 harness 进程**上重放，进程内续聊不重复塞。
21. [ ] 三条负向用例：杀掉 harness 进程 / 关掉 Router / 把上游密钥改错。「杀 harness」已有集成测试（`crash_marks_message_failed`）与「静默卡死」两条；Router 关闭与错密钥要等端到端链路。

### M2.6 · 表单与保存闸

22. [x] 设置页「Agent」一节：provider 表单（id / 显示名 / 上游地址 / 协议 / 密钥环境变量名）、模型映射增删行、路由链上下排序与增删；密钥单独动作写 Credential Manager，输入框留空即删除。
23. [x] 保存闸：生成临时 TOML → `tomato-router.exe --config <tmp> --check --structure-only --check-json` → 通过才落盘 → 有可用实例时 `POST /admin/reload`；校验失败保留原文件并逐条展示 Router 的 `code：message`。
24. [x] 逃生口：「打开配置文件」（不存在时打开所在目录）；内容指纹对不上、或文件已不是合法 TOML 时拒绝写入并切只读展示。

### M2.7 · 收口

25. [ ] 文档：`docs/development.md` 补 Router 托管与 `--mcp-stdio` 调试方法；若 §2.1 方案 B 通过，同步改 `docs/design/agent-integration.md` §6.1。
26. [ ] 开发日志与上级计划的 M2 勾选。

## 5. 需要 spike 的四条（P0，结论回写本文）

| # | 问题 | 影响 | 判定方式 |
| - | ---- | ---- | -------- |
| S1 | `opencode acp` 是否吃 `session/new` 的 `mcpServers` | 不吃就得标 `mcp_injection=config`，两边都配会重复出现工具 | 起会话后让 Agent 列工具，看有没有 `search_workstation` |
| S2 | `OPENCODE_CONFIG` 是替换还是合并 | 替换则生成文件必须自包含 | 只在生成文件里配一个 provider，看用户级配置是否还在 |
| S3 | `opencode acp` 是否连用户级共享后台服务 | 会的话会话与 TUI 混在一起 | 开两个 `opencode acp`，看是否互相干扰 |
| S4 | `session/request_permission` 拒绝是否挡掉 MCP 工具调用 | 挡掉则要按 §2.4 放行只读工具 | 已按 §2.4 实现放行（只读工具 + `kind=read`，仅 `allow_once`，边界写在 `process.rs` 注释里），契约 §7 已同步为「只读放行一次、其余拒绝」；**真实 harness 是否真会发这个请求仍需 OpenCode 复验**（S1–S3 同样待 13–15） |

## 6. 涉及文件与模块

新增：

- `src-tauri/src/infrastructure/agent/router/{mod,probe,config,spawn}.rs`
- `src-tauri/src/infrastructure/agent/mcp/{mod,tools,truncate}.rs`
- `src-tauri/src/bin/mcp_stdio.rs`（`[[bin]]` + `--mcp-stdio` 子命令）
- `src-tauri/src/infrastructure/agent/drivers/opencode.rs`（配置投影）
- `src/features/settings/AgentSection.tsx`、`RouterConfigForm.tsx`、`HarnessSection.tsx`
- `src/features/agent/ModelPicker.tsx`、`ProviderPicker.tsx`

修改：

- `src-tauri/src/application/agent/session.rs`：`create_conversation(provider_id, model)`、`seed_default_provider` 收进 fixtures、MCP 注入、会话重放、prompt 超时
- `src-tauri/src/commands/agent.rs` + `src-tauri/src/lib.rs`：新命令（`get_agent_router_status`、`save_router_config`、`probe_agent_providers` 扩展）、启动时探测 Router
- `src-tauri/src/infrastructure/agent/acp/process.rs`：`reply_to_agent_request` 的只读放行（若 S4 成立）
- `src/lib/api.ts`、`src/features/agent/agentStoreCore.ts`、`ChatPage.tsx`
- `src-tauri/Cargo.toml`：`--mcp-stdio` 子命令；若走方案 A 才需要 axum

## 7. 验证方式

| 项 | 命令 / 步骤 | 预期 |
| -- | ----------- | ---- |
| 契约回执 | §1 的五个端点 + `--check` 两段式 | 字段齐全，判定顺序可实现（已完成） |
| 托管 | 启动 Desk，`curl 127.0.0.1:8787/healthz` | `service=tomato-router`，`pid` 与 Desk 记录一致 |
| 不带走 | 关掉 Desk，再开 Codex Desktop | Desktop 仍可用（托管实例未被杀） |
| 附着 | 手工起 Router 后再开 Desk | UI 标「外部实例」，不重复 spawn |
| 401 | 手工起 Router 并开 `require_auth`，不填令牌 | 提示「该实例要求本地令牌」，不是「网关未启动」 |
| MCP 独立 | 手工喂 `tools/call` 帧 | 返回真实条目与 id，≤8KB |
| 端到端 | 提问「我最近收了什么」 | 工具时间线出现调用，回答带真实 id |
| 重放 | 关掉 Desk 再开，继续上一轮的追问 | Agent 知道上一轮说了什么 |
| 负向 ×3 | 杀 harness / 关 Router / 错密钥 | 三条都可读错误，工作站其他功能正常 |
| 保存闸 | 表单填非法 `base_url` | 被 `--check` 拦下，展示 Router 原文，原文件未被覆盖 |
| 回归 | `cargo test --features fixtures`、`clippy -D warnings`、`pnpm lint/test/build` | 全绿 |

## 8. 风险与回滚

| 风险 | 影响 | 对策 / 回滚 |
| ---- | ---- | ----------- |
| 托管模式顶掉 Codex Desktop 的 8787 | 用户工作被打断 | 启动前必须探测 `instance_id`；无法确认归属时**不接管**，报错并让用户选端口 |
| 关掉 Desk 带走 Router | Desktop 断流 | 托管实例不随 Desk 退出；只有显式「停止网关」才 shutdown |
| MCP 工具被 harness 权限策略挡掉 | 表现为「说要查但没查」 | S4 先验；确认被挡则只放行只读工具，并在代码注释写清边界 |
| stdio 注入路径含空格/中文 | Windows 上 spawn 失败 | `command` 一律绝对路径，不走 shell；集成测试覆盖带空格路径 |
| 只读 SQLite 与 Desk 写锁冲突 | 工具调用超时 | 连接设 `busy_timeout`；只读用 `SQLITE_OPEN_READ_ONLY` |
| `OPENCODE_CONFIG` 整体替换 | 用户自己的 provider 消失 | 生成文件自包含；S2 先验；检测到外部修改不覆盖 |
| 表单与 Router schema 漂移 | 新字段看不到、被覆盖 | 保存闸用 Router 自己的 `--check`；保留「打开原始文件」 |
| 会话重放把 prompt 撑爆 | 首轮变慢或超限 | 只重放最近 6 轮，按字符数封顶，超出从最早一轮丢 |

全局开关：`agent.enabled = false` 时回到 v0.9.x 行为，新增表与 Router 配置保留不删。

## 9. 完成标准

- [x] Desk 能自动拉起 Router 或在已有实例上附着，两种模式 UI 可区分。（v1.0.0 托管 / 附着两种模式）
- [ ] OpenCode 可切换、可出字，切换后端不需要重启应用。（OpenCode 明确推迟到 v1.1）
- [x] 提问「我最近收了什么」得到真实条目与具体 id，工具时间线可见。（runbook T2 / T3，2026-12-07）
- [ ] 关掉 Desk 后 Codex Desktop 仍可用；关掉 Router 后工作站其他功能仍可用。（关 Router 后工作站可用已由 T4 验证；Desk 退出即断网关，Codex Desktop 需自起外部 Router 实例，未满足）
- [x] 表单保存必须过 `--check`，非法配置不会写进 `router.toml`。（v1.0.1 起保存改为 Rust 侧校验，不再起 `--check` 子进程；非法配置仍不会写入）
- [x] 三条负向用例都给出可读错误。（runbook T4，2026-12-07）
- [ ] 接入 OpenCode 时未改动 `domain` 以外的分层结构（抽象成立的判据）。（OpenCode 推迟到 v1.1）
- [x] 规范 §6.1 与本文的传输选择一致（若采纳 §2.1 方案 B）。（已选方案 B：stdio 单一路径，规范 §6.1 已同步）

## 10. 实施记录

### 2026-12-01 17:15 · M2.1 + M2.2 主体

| 模块 | 文件 | 说明 |
| ---- | ---- | ---- |
| 探测 | `src-tauri/src/infrastructure/agent/router/probe.rs` | `service` → `features` → `/v1/models` 三段判定；超时与连接被拒分开归类；`read_health` / `read_models` 纯函数化便于断言 |
| 投影 | `.../router/config.rs` | `RouterConfig` → TOML（`[[providers]]` / `[[routes]]`）；临时文件 + rename 落盘；`check()` 调 Router 自己的 `--check --structure-only --check-json` |
| 拉起 | `.../router/spawn.rs` | `resolve_binary` 四级查找；就绪轮询 10s；stderr 环形缓冲 200 行、失败只带尾部 5 行；不实现 Drop kill |
| 密钥 | `.../secrets/mod.rs` | 新增 `router-key:<provider id>` 与 `router-token` 两组键 |
| 命令 | `src-tauri/src/commands/agent.rs` | `get_agent_router_status`（只读探测，令牌读不出时降级而非报错） |
| 前端 | `src/features/agent/routerStatus.ts`、`ChatPage.tsx`、`src/lib/api.ts` | 五种结论各自的文案与色调；对话页工具栏显示网关徽标 |

### 验证结果

| 项 | 命令 | 结果 |
| -- | ---- | ---- |
| 后端单测 | `cargo test --features fixtures --lib` | 217 passed（新增 20：探测 9、投影 6、拉起 4、密钥 1） |
| Router 集成测试 | `cargo test --features fixtures --test router_gateway` | 5 passed（`--check` 通过 / 非法配置被拦 / 托管起来且可探测 / 缺令牌判 `token_required` / 空端口不判可用） |
| 既有集成测试 | `cargo test --features fixtures` | 7 passed（假 agent 流式 / 取消 / 崩溃 / stderr 压力 / 探测 / 重启恢复） |
| 静态检查 | `cargo clippy --features fixtures --all-targets -- -D warnings` | 无警告 |
| 前端 | `pnpm lint` / `pnpm test`（81 passed）/ `pnpm build` / `pnpm format:check` / `pnpm check:design` | 全绿 |

### 实施中的两个发现

1. **探测客户端必须 `no_proxy()`。** 本机设了 `HTTP_PROXY`，reqwest 默认读它，把发往 `127.0.0.1` 的请求也丢给代理，表现为「网关活着、探测超时」。生产环境同样会遇到（企业代理、抓包工具），所以是代码问题不是测试问题，探测与就绪轮询都加了 `no_proxy()`。
2. **「连接被拒」与「连接超时」在本机分不清。** 本机对关闭端口的 `ECONNREFUSED` 要 2 秒才回来，超过 500ms 探测预算，于是被判成 `Foreign`（有进程但不响应）。判定逻辑本身在正常机器上是对的（拒绝是毫秒级），所以保留逻辑、把分类抽成 `classify_connect_failure` 用单测固定，集成测试只断言「不是 Ready」。

### 与计划的偏差

1. **就绪判据用 `/healthz` 而不是 `/readyz`。** `/readyz` 在「进程活着但所有 provider 都不可用」时不是 200，用它当就绪条件会让配置有问题的情况表现为「启动失败」，看不到真正的报错。改为等 `/healthz`，再把 `/readyz` 的 `available/total_providers` 作为状态带回界面。
2. **`spawn` 的 `parent_pid` 改成 `Option<u32>`**，默认 `None`（理由见 §2.5）。
3. **新增 `toml = "0.8"` 依赖**（已在锁文件里，无新增下载）。手写 TOML 拼接在字符串转义上必然出错，不值得省这一个 crate。

### 2026-12-01 17:50 · M2.5 会话重放 + M2.6 表单与保存闸

| 模块 | 文件 | 说明 |
| ---- | ---- | ---- |
| 会话重放 | `application/agent/session.rs` | `send` 先取历史再写新消息；`run_turn` 在「新起的 harness 进程」上把最近 6 轮拼进首条 prompt。单条裁剪 1500 字、总量 6000 字，超预算从最早一轮丢；只重放 `Complete` / `Interrupted`，失败与空正文跳过。用 `replay_pending: AtomicBool` 保证一个进程只重放一次。 |
| 并发修复 | 同上（事件泵） | 事件泵退出时原本按 `conversation_id` 无条件删表项；旧进程退出晚于新会话建立时会把新会话一起清掉（表现为「每发一条都冷启动」）。改成 `Arc::ptr_eq` 只删自己。 |
| 配置服务 | `application/agent/router_config.rs` | `view` / `save`：内容指纹防覆盖、坏 TOML 只读展示、临时文件 + `--check` 才落盘、密钥走 Credential Manager（空值=删除）。 |
| 命令 | `commands/agent.rs`、`commands/dto.rs`、`lib.rs` | `get_agent_router_config` / `save_agent_router_config` / `save_agent_router_key`；保存成功后由 `GatewayRuntime::reload()` 调 `POST /admin/reload`（无实例时跳过）。 |
| 前端 | `features/settings/AgentSection.tsx`、`lib/api.ts`、`SettingsPage.tsx` | provider 表单（id / 显示名 / 地址 / 协议 / 密钥变量名）、模型映射增删行、路由链上下排序、密钥录入、保存结果与 Router 原文错误、「打开配置文件」逃生口。 |
| 工具链 | `bin/fake_acp_agent.rs` | 修 clippy `collapsible_if`（Rust 1.99 的 let-chain）。 |

#### 验证结果

| 项 | 命令 | 结果 |
| -- | ---- | ---- |
| 后端单测 | `cargo test --features fixtures --lib` | 273 passed（重放 6 条、配置服务 7 条为本轮新增） |
| 集成 | `cargo test --features fixtures` | `agent_stream` 11（新增 2 条重放）、`router_gateway` 5、DTO 16、邮件 1（1 ignored）全绿 |
| 静态检查 | `cargo clippy --features fixtures --all-targets -- -D warnings` | 无警告 |
| 前端 | `pnpm lint` / `tsc --noEmit` / `test`（87）/ `build` / `format:check` | 全绿 |

## 11. 进度记录

- 2026-12-01 16:50：计划创建。M2.1（F3 回执）已完成并写入 §1，含一处 Router 契约缺口（附着模式无法得知 `require_auth`）。§2 列出四处与跨仓计划不一致、需先定的问题，其中 §2.1 的传输方案（stdio 优先）需确认后才改规范。
- 2026-12-01 17:00：传输方案确认，规范 §6.1 改为 stdio 单一路径，并同步 §5.5 / §6.4 / §11 / 决策记录（D18）；跨仓计划的 M2 第 14 条与 M5 打包条目同步。
- 2026-12-01 17:50：M2.5 会话重放落地（含一条事件泵并发修复），M2.6 首版表单与保存闸落地；M2.2 附着模式与随机端口补齐，M2.3 全量勾选。剩余阻塞：OpenCode 未安装 + 网关还没有真实 provider 配置，端到端（M2.5 第 19 条）与 S1–S3 无法验证。
- 2026-12-01 17:15：M2.2 主体落地（探测 / 投影 / 拉起 / 校验闸 / 命令 / 前端徽标），5 条 Router 集成测试跑真进程验证。发现规范 §5.2 与 §5.3 关于 `--parent-pid` 的矛盾，按 §5.3 处理并改规范（D19）。剩余：附着模式的 `/admin/status` 读取与模式标注、随机端口回退、启动时托管决策，以及 M2.3 起的 MCP 数据面。
- 2026-12-01 18:10：**Step 0 契约冻结**。F4 提前于 M2 收尾冻结（规范 §6.5）：十个工具、schema 约定、8KB/4KB 截断、白名单、错误语义与增量变更规则；F1（`agent-acp-contract.md`）同步冻结，MCP 改为 stdio 唯一、权限改为只读放行。核对代码时发现两个计划里没写清的缺口，已补进 §2.2 与 M2.4：`acp::spawn` 没有 env 参数（三个 harness 都接不上）、`seed_default_provider` 仍在发布构建无条件写入且没有描述符入口。验证：仅文档与代码注释，未跑构建。

## 12. F4 冻结回执（2026-12-01，提前于 M2 收尾）

F4 原定在 M2 结束冻结，但 M2.3 的两个工具已经把协议形状、字段白名单、8KB/4KB 截断与错误语义跑通，M3 只是增量加工具。经核对，提前冻结不会让 M3 改契约，于是把冻结点前移，解除 M3 对真实 harness 链路的等待。

- **冻结物**：`docs/design/agent-integration.md` §6.5；工具清单十个（`workstation_overview` / `search_workstation` / `list_captures` / `get_capture` / `list_tasks` / `list_inbox` / `get_inbox_message` / `list_repos` / `get_thread` / `get_recent_activity`）。
- **不变**：stdio 单一路径（D18）、`tools/list` / `tools/call` 形状、`additionalProperties: false`、单次 8 KB、正文 4 KB、`truncated` + `note`、逐字段白名单。
- **可变（增量）**：新增工具、新增可选参数；数据域开关只影响 `tools/list` 可见集合与调用结果。
- **需双端同改**：改已有工具的入参与结果形状、改截断或白名单规则，升 `v1.x`。
- **未随本次冻结**：数据域开关的存储方案（M3 决定）；`acp/process.rs` 的 `READ_ONLY_TOOLS` 仍写死两个，M3 改为从 `mcp::tools::specs()` 派生。
