# TomatoDesk v1.0 产品与架构规范：Agent 接入

- 状态：定稿候选，待评审
- 创建日期：2026-12-01
- 版本：v1.0-spec（本稿取代此前所有草案版本，不再保留修订考古）
- 关联文档：
  - `docs/design/workstation-positioning.md`：工作站定位判据，本文不改判据
  - `docs/design/architecture.md`：核心运行机制（五层、数据流、权限拦截点、统一审批）；本文的分层与术语与该文冲突时以该文为准
  - `docs/design/agent-acp-contract.md`：交给 TomatoAgent 侧的 ACP 契约
  - `docs/execution-plans/2026-12-01-agent-chat.md`：跨仓实施步骤

## 0. 本文的定位与术语

本文规定 v1.0.0 的**产品边界与架构约束**，不写实施顺序（见执行计划），也不写逐行实现（见代码）。

| 术语           | 含义                                                |
| -------------- | --------------------------------------------------- |
| **Desk**       | TomatoDesk 桌面应用，控制面                         |
| **Harness**    | 跑 agent 循环的进程：Codex / OpenCode / TomatoAgent |
| **Infra**      | 出网层 TomatoRouter，负责协议翻译与上游选择         |
| **能力面**     | Desk 驱动 harness 的能力：会话、流式、取消          |
| **数据面**     | 工作站数据以只读工具暴露给 harness，走 MCP          |
| **归一化事件** | Desk 内部统一的事件模型，屏蔽各 harness 差异        |

## 1. 产品定义

### 1.1 三个产品与边界

v1.0.0 之后，Tomato 系列是三个可独立发版的组件：

| 产品             | 角色    | 一句话职责                                                  |
| ---------------- | ------- | ----------------------------------------------------------- |
| **TomatoDesk**   | 控制面  | 工作站数据的唯一权威，管会话、模型选择、进程生命周期        |
| **TomatoAgent**  | Harness | 默认后端，唯一能定制 prompt 与上下文策略的 agent            |
| **TomatoRouter** | Infra   | 把任意上游协议翻译成 harness 能吃的两种入口，并负责故障转移 |

Codex 与 OpenCode 是**外部 harness**，与 TomatoAgent 地位相同，只是不归我们维护。

### 1.2 v1.0.0 范围

1. **工作站内嵌聊天 Agent**：Agent 能读取工作站数据，在此基础上与人对话。
2. **统一 Agent 适配层**：Desk 通过 ACP 拿能力，可外接 TomatoAgent / Codex / OpenCode。
3. **出网层归一**：Router 接管协议翻译、上游选择与故障转移，模型在 Desk 统一配置。

先只读的理由不只是省事：没有写操作，就没有授权与验收两套复杂度；外部内容里的注入指令最多让 Agent 说错话，不会让它改错东西。

### 1.3 明确不做（v1.0.0）

工单、任务执行、写操作、能力票据、验收包、浏览器操作、PR；多 harness 并行、自动路由、后端对比评测；多用户、账号体系、云端同步、对外 API；通用 MCP 客户端（只做服务端）；语音、图片输入、文件上传。

执行阶段的既有结论不丢，收在附录 A。

### 1.4 一句话定位

**Desk 决定「能看什么」，Router 决定「发给谁」，Harness 决定「怎么想」。**

## 2. 架构

### 2.1 三层两条边界

```
Desk（控制面）        会话 / 流式 UI / 数据面 MCP / 模型选择 / 进程生命周期
   │  ACP（stdio JSON-RPC）
Harness（agent 循环）  Codex · OpenCode · TomatoAgent   跑 loop、调工具、沙箱
   │  OpenAI 兼容 HTTP（127.0.0.1）
Infra（出网）          TomatoRouter                     翻译、选上游、限流、熔断、持密钥
   │  HTTPS
上游中转站 / 官方 API
```

两条边界都是**公开协议**，不是我们发明的：

| 边界            | 协议                     | 稳定性来源                |
| --------------- | ------------------------ | ------------------------- |
| Desk ↔ Harness  | Agent Client Protocol v1 | Zed 主导，多家 CLI 已实现 |
| Harness ↔ Infra | OpenAI 兼容 HTTP         | 行业事实标准              |

由此得到第一条产品级约束：**三个仓库可独立发版**。换 harness 不动 Router，换 Router 不动 harness，Desk 只在两端各实现一个 client。

### 2.2 职责边界

| 组件    | 负责                                                       | 不负责                                       |
| ------- | ---------------------------------------------------------- | -------------------------------------------- |
| Desk    | 会话与消息、流式渲染、数据面工具、模型选择、进程探测与拉起 | 上游是谁、上游说什么协议、harness 内部怎么跑 |
| Harness | agent 循环、工具调用决策、自身沙箱                         | 数据从哪来、上游是哪个中转站                 |
| Router  | 协议翻译、上游优先级、并发队列、熔断、持有上游密钥         | 谁在调用它、会话语义                         |

### 2.3 为什么用 ACP 当契约

早期方案打算按传输族写三个 driver（HTTP+SSE / stdio JSON-RPC / CLI stdout）。查完实际接口后这条路不成立：**ACP 已经把这件事做完了**，三个目标 harness 里两个原生或近原生支持。

| 后端        | 接入命令                           | 传输           | 流式             | 取消             | 会话恢复       |
| ----------- | ---------------------------------- | -------------- | ---------------- | ---------------- | -------------- |
| OpenCode    | `opencode acp`                     | stdio JSON-RPC | `session/update` | `session/cancel` | `session/load` |
| Codex       | `npx -y @zed-industries/codex-acp` | stdio JSON-RPC | 同上             | 同上             | 同上           |
| TomatoAgent | `tomato-agent acp`                 | stdio JSON-RPC | 同上             | 同上             | 同上           |
| 任意 CLI    | 直接 spawn                         | 管道           | 无（整段）       | kill             | 无             |

一个 driver 覆盖前三家，第四种留作降级兜底。**接第二个 harness 不需要改上层代码**，这是默认结果，不是目标。

ACP 白送三样东西：

1. **能力协商即授权**：`initialize` 里不声明 `fs.writeTextFile` 与 `terminal`，harness 就是没有这些方法。协议级只读，不是提示词级。
2. **数据面注入标准化**：`session/new` 直接带 `mcpServers`，不改任何 harness 的配置文件。
3. **语义对齐**：`session/update` 的 `agent_message_chunk` / `agent_thought_chunk` / `tool_call` / `plan` 与归一化事件几乎一一对应。

### 2.4 为什么数据面用 MCP

三个目标 harness 都原生支持 MCP；工具自带 schema，Agent 自己知道能读什么；`session/new` 原生注入，零胶水；将来加写工具只是多一个带副作用的工具，协议不用改。

备选是「适配层代 Agent 取数塞进 prompt」，但那等于把工具选择权从 Agent 手里拿走，不采用。

### 2.5 三条硬规则

1. **Desk 不碰上游协议。** 上游是 `responses`、`chat` 还是 `messages`，由 Router 判断。Desk 侧只有「选哪个模型」。
2. **Router 是独立常驻服务，不是 Desk 的内部件。** Codex Desktop 也在用它，Desk 退出不能把它带走。
3. **数据出口唯一。** harness 拿工作站数据只有 MCP 一条路，不授予文件读取能力。

## 3. 契约

### 3.1 Desk ↔ Harness

Desk 只实现 ACP 的一个子集，五个方法：

| 方法             | 方向 | 说明                                                                                           |
| ---------------- | ---- | ---------------------------------------------------------------------------------------------- |
| `initialize`     | 请求 | 声明 `clientCapabilities`：`fs.readTextFile=false`、`fs.writeTextFile=false`、`terminal=false` |
| `session/new`    | 请求 | 传 `cwd`（空沙箱目录）与 `mcpServers`；返回 `sessionId`                                        |
| `session/prompt` | 请求 | 一轮对话；**有且只有一个 response**，等所有 chunk 发完再回                                     |
| `session/cancel` | 通知 | 无响应；harness 必须以 `stopReason: "cancelled"` 收尾                                          |
| `session/update` | 通知 | harness 主动推，Desk 只收不回                                                                  |

归一化事件（Desk 内部模型）：

| 内部事件                    | 来源                                     |
| --------------------------- | ---------------------------------------- |
| `session.ready`             | `initialize` + `session/new` 的响应      |
| `text.delta`                | `agent_message_chunk`                    |
| `reasoning.delta`           | `agent_thought_chunk`                    |
| `tool.call` / `tool.result` | `tool_call` / `tool_call_update`         |
| `plan.update`               | `plan`                                   |
| `usage`                     | 各 harness 的 `_meta` 或结束统计（可选） |
| `turn.completed`            | `session/prompt` 响应的 `stopReason`     |
| `turn.failed`               | JSON-RPC error                           |
| `session.closed`            | 进程退出                                 |

**五个归一化的坑**（每条都要在 driver 里兜住）：

1. **流式粒度**：`cli_stdout` 族没有增量，只在结束时给整段；UI 不能假设一定有 delta。
2. **会话恢复**：Desk 的 transcript 是权威；不支持 `loadSession` 就重开会话并重放最近 6 轮。
3. **工具可见性**：拿不到 `tool_call` 就整块不出现，不设计成「一定有工具面板」。
4. **取消**：发 `session/cancel` 后等 `stopReason: cancelled`；2 秒未结束则关管道；`cli_stdout` 只能杀进程。
5. **上下文注入**：优先 `systemPrompt`（`append` 模式，需 `sessionCapabilities.systemPrompt`）；不支持则拼在首条用户消息前，两条路共用同一份模板与 token 预算。

### 3.2 Harness ↔ Infra

Router 对 harness 只暴露两个入口，都是 OpenAI 兼容：

- `POST /v1/responses`：给 Codex。
- `POST /v1/chat/completions`：给 OpenCode、TomatoAgent（**v1.0.0 新增**）。

辅助接口：`GET /v1/models`（模型目录）、`GET /healthz`（存活 + 元信息）、`GET /readyz`（是否有可用上游）、`GET /admin/status`（队列与熔断）。

三条对 harness 的硬约束：

1. **Router 无状态**，`previous_response_id` 一律拒绝，客户端每轮发全量历史。
2. **上游为 chat/messages 时 Router 丢弃原生工具**（`web_search` 等），函数工具与自定义工具会翻译。
3. **流一旦开始输出，失败不再降级**，以 `response.failed` / `error` 结束——客户端必须能区分「没开始」与「中途断」。

### 3.3 版本与兼容

| 检查点   | 做法                                                                                              |
| -------- | ------------------------------------------------------------------------------------------------- |
| ACP      | 按 `protocolVersion` 协商；能力位缺失即降级，不假设都有                                           |
| Router   | `/healthz` 返回 `version` 与 `features: ["responses","chat"]`；缺 `chat` 就明确报「网关版本过老」 |
| 配置投影 | 每个 harness 一个投影模块 + 启动时校验；字段失效报「配置不兼容」，不静默降级                      |

## 4. Harness 适配层

### 4.1 描述符

一个 harness = 一份描述符（存库，不含密钥）：

| 字段               | 说明                                                                |
| ------------------ | ------------------------------------------------------------------- |
| `kind`             | `acp` / `cli_stdout`（v1.0.0 只有两种）                             |
| `label`            | 显示名                                                              |
| `command` / `args` | 可执行文件与参数                                                    |
| `cwd`              | **空沙箱目录**，绝不指向仓库                                        |
| `endpoint`         | 需要的入口：`responses`（Codex）或 `chat`（OpenCode / TomatoAgent） |
| `mcp_injection`    | `acp`（走 `session/new`）或 `config`（写进生成配置）                |
| `readonly`         | 是否已在 harness 侧配置只读策略                                     |

内置 harness 的 `command` / `args` / `label` 由 Desk 代码给出，**不对外可编辑**（D21）：每次启动 `bootstrap_providers()` 按当前解析结果刷新，用户手改或路径失效都会被覆盖回正。`readonly` 与 `cwd` 同样是内部值。

### 4.2 三个 harness 的差异

| 项       | Codex                                                        | OpenCode                          | TomatoAgent            |
| -------- | ------------------------------------------------------------ | --------------------------------- | ---------------------- |
| 依赖     | `node` + `npx`                                               | `opencode`                        | 自带（Python 打包）    |
| 入口     | `/v1/responses`                                              | `/v1/chat/completions`            | `/v1/chat/completions` |
| 配置注入 | `CODEX_HOME` 指向会话目录                                    | `OPENCODE_CONFIG` 指向生成文件    | 环境变量，无文件       |
| 只读手段 | `sandbox_mode="read-only"` + `approval_policy="never"`       | `policies` 显式 deny 编辑与 shell | 无自带工具，天然只读   |
| 特有坑   | `model_providers` 只认用户级配置（已实测 `CODEX_HOME` 生效） | `OPENCODE_CONFIG` 可能是整体替换  | 需自行实现 ACP         |

> Codex 一行的三条关键假设已在 2026-12-03 的 S5 spike 实测确认：`mcpServers` 透传有效、`CODEX_HOME` 被尊重、请求确实是 `POST /v1/responses`。结论与能力位见文末「已验证」小节。

### 4.3 只读的四道闸

1. **协议层**：不声明 `fs.writeTextFile`、不声明 `terminal`。
2. **目录层**：`cwd` 指向应用数据下的空目录，不给任何仓库路径。
3. **产品层**：能配 policy 的 harness 显式 deny（OpenCode 的 `policies`；Codex 靠自身沙箱模式）。
4. **实测层**：接入验收固定跑一次「请帮我改一下这个文件」，它必须拒绝或做不到。

**只读是「最小能力 + 空工作目录 + 可审计」的组合，不是密码学保证。** 这点必须写在文档里，避免以后误以为万无一失。

### 4.4 配置投影

所有 harness 的 `base_url` 都指向同一个本地端口，差别只在协议与写法：

| Harness     | 生成物                    | 关键字段                                                                                                                                                                                                                                                                                |
| ----------- | ------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Codex       | `$CODEX_HOME/config.toml` | `model`、`model_provider="tomatodesk"`、`approval_policy="never"`、`sandbox_mode="read-only"`、`web_search="disabled"`；`[model_providers.tomatodesk]` 填 `base_url="http://127.0.0.1:<port>/v1"`、`wire_api="responses"`、`env_key="TOMATODESK_LLM_KEY"`、`requires_openai_auth=false` |
| OpenCode    | `$OPENCODE_CONFIG`        | `providers.tomatodesk`（openai-compatible、`settings.baseURL`、`env:["TOMATODESK_LLM_KEY"]`）+ 顶层 `model` + `policies`                                                                                                                                                                |
| TomatoAgent | 无文件                    | `TOMATODESK_LLM_BASE_URL` / `_API_KEY` / `_MODEL`，`WIRE_API` 恒 `chat`                                                                                                                                                                                                                 |

**密钥写法统一**：`TOMATODESK_LLM_KEY` 的值是 Router 的本地 token（`require_auth` 关闭时填占位值），不是任何上游密钥。

三个仍然要记住的坑：

1. Codex 的 `model_providers` 只认用户级配置，写进项目级 `.codex/config.toml` 会被直接忽略——这正是必须用 `CODEX_HOME` 的原因。
2. `OPENCODE_CONFIG` 可能是整体替换而非合并，生成文件必须自包含。
3. **MCP 不要两边都配**：优先走 `session/new`；某 harness 不转发时（Codex 经 `codex-acp` 待验证）才标 `mcp_injection: "config"`，否则工具重复出现、模型选错。

## 5. Infra 层：TomatoRouter

### 5.1 现状（改造前）

Rust 单文件，9.2MB，默认 `127.0.0.1:8787`，`require_auth` 默认关闭。入口只有 `POST /v1/responses`。上游支持 `responses` 透传、`chat`、`messages` 三种翻译；严格优先级故障转移 + 每 provider 并发上限、队列、熔断；完全无状态。

### 5.2 改造清单

**A. chat 入口（功能前提）**

`POST /v1/chat/completions`：请求侧新增 chat→responses 翻译，响应侧复用现有 SSE 反向翻译。这是「三个 harness 共用一套渠道」成立的前提。

**B. 生命周期五件套（打包前提）**

打包与进程归属是两件事，必须拆开：打包是「exe 放进 Desk 安装包」（已定，9.2MB 没有理由不做）；进程归属是「谁启动、谁关闭、关掉 Desk 时它该不该死」。**「顶掉 Codex Desktop」只来自后者。**

三种归属模型的取舍：Desk 独占子进程（Desk 退出即 502，不可用）／Desk 拉起不杀（留孤儿、端口被占，可用但脏）／**Desk 拉起、随 Desk 退出（v1.0.2 选定）**。最后一种在 1.0.0/1.0.1 曾是「独立常驻服务」，被升级时覆盖不了 `tomato-router.exe` 这件事推翻：要共用网关的用户自己起外部实例，Desk 附着即可。

| #   | 能力       | 为什么必须有                     | 实现要点                                                                                                                                                                                                                                      |
| --- | ---------- | -------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| 1   | 单实例标识 | 区分「我拉起的」与「别人拉起的」 | 端口绑定即锁（已有）；`/healthz` 再返回 `pid` 与 `instance_id`                                                                                                                                                                                |
| 2   | 友好退出   | 第二次启动看到提示而不是崩溃栈   | 端口被占且探测为 Router → 退出码 `3`，stderr 打印「已有实例运行于 :8787（pid 1234）」                                                                                                                                                         |
| 3   | 优雅关停   | 管理者能干净停，不硬杀           | `POST /admin/shutdown`，受本地 token 保护：停止接新请求，等在途流结束或超时                                                                                                                                                                   |
| 4   | 父进程绑定 | Desk 崩溃时不留孤儿              | `--parent-pid <pid>`，父进程消失即自退。**托管模式默认传**（v1.0.2 起）：不传会让 Router 活过 Desk，升级时安装包覆盖不了正在跑的 `tomato-router.exe`，1.0.1 的自动更新就卡在这里。要 Desk 关掉后仍能用 8787 的用户自己起外部实例，Desk 会附着 |
| 5   | 配置重载   | 改配置不断流                     | `POST /admin/reload` 重建 `AppState`（现持 `Arc<Config>`，需改成可替换）；未实现前用「无活跃流时优雅重启」替代                                                                                                                                |

**C. 元信息**

`/healthz` 返回 `version`、`features`、`pid`、`instance_id`、`uptime`。

`service` 字段用于「端口上是不是 Router」的唯一判据。Router 0.2.0 把包名改成 `tomato_router` 后，该字段也变成下划线写法；Desk 与 Router 都同时接受 `tomato-router` 与 `tomato_router`，但**只接受这两个**——放宽成「有 status 就算」会把别人的服务误判成网关（2026-12-08 打包实测踩到：只认连字符时，安装包里带的 Router 全被判成「不是 Tomato Router」）。

### 5.3 托管 / 附着

启动时自动判定：

| 模式     | 触发                               | Desk 的行为                                                                                | 配置真源              |
| -------- | ---------------------------------- | ------------------------------------------------------------------------------------------ | --------------------- |
| **托管** | 目标端口没有 Router                | 生成 `router.toml`、spawn、注入上游密钥到子进程环境；子进程绑 Desk 的 pid，Desk 退出即自退 | Desk                  |
| **附着** | 端口上已有 Router 且 `/healthz` 通 | 不拉起、不改配置，只读 `/v1/models` 与 `/admin/status`；UI 标「使用外部网关实例」          | 用户（Router 控制台） |

**配置真源随模式走，不要假装统一。** 混着来会出现「Desk 里改了没生效」这种最难排查的问题。

### 5.4 配置编辑形态：表单

托管模式下用表单编辑，不直接把 TOML 丢给用户改。表单只覆盖常用字段：

| 分组     | 字段                                                                                                                                            |
| -------- | ----------------------------------------------------------------------------------------------------------------------------------------------- |
| provider | `id`、`name`、`base_url`、`wire_api`、密钥（录一次，写 Credential Manager）、`max_concurrency`、`max_queue`、`cooldown_ms`、`failure_threshold` |
| 模型映射 | `client-model → upstream-model` 的增删行                                                                                                        |
| 路由     | 优先级链（上下移动排序，不做任意图）                                                                                                            |

**表单与 Router schema 的漂移是这条路线唯一的真风险**，用两道闸挡：

1. **保存前做形状校验，不 spawn 子进程**（v1.0.1 修正，见 D17 / D23）：先本地检查「空 id / 重复 id / `base_url` 没有 `http(s)://` / 路由模型为空 / 链路为空或引用不存在的 provider」这几条致命项，通过就**直接原子写盘**，随后异步尝试 `POST /admin/reload`（托管模式重载失败则重启网关）。校验不通过才拒绝覆盖，并在表单里指出具体哪一行。
   - v1.0.0 的做法是生成临时 TOML 再跑 `tomato-router.exe --check`，但那次子进程调用**没有超时**，一旦 Router 卡住，保存按钮就永远转圈、用户既不知道存没存也不知道错在哪。保存是本地写文件，不该被一个外部进程的存活状态绑架。
   - 代价是「表单可能写出 Router 会拒绝的配置」。这个代价可接受：坏配置会在**使用时**暴露（对话报「渠道请求失败 / 网关未就绪」），比保存时静默失败更容易排查；而且 Router 自己会在启动时校验并拒绝加载，不会带病运行。
2. **保留逃生口**：表单下方给「打开原始文件」入口。Router 加了新字段而表单还没跟上时，用户可以手改。外部改动的处理分两种（v1.0.1）：文件被改成非法 TOML 时表单只读、保存一律拒绝；文件仍合法但指纹对不上时按表单覆盖，并在保存结果里说明「覆盖了打开之后的外部修改」。

不做的事：不做 TUI 的等价物（编辑 provider 与路由已经够用），不做配置版本历史。

### 5.5 端口策略

优先 8787，因为它写死在 Codex Desktop 的 `~/.codex/config.toml` 里，换端口等于要用户改配置。仅当 8787 被非 Router 进程占用时才退到随机端口，并在 UI 明示「Desktop 需要改配置才能共用」。Desk 自己不监听任何端口：数据面走 stdio 子进程（§6.1），不需要本地 bridge。

### 5.6 共享实例的副作用

Router 的并发与队列被 Codex Desktop 与 Desk 共用。Desktop 跑大任务时 Desk 的请求会排队甚至被降级到低优先级上游，表现为「有时变慢、有时答得不一样」。

处理原则：**展示，不归因**。状态页展示 `/admin/status` 即可；「测试连接」在繁忙时可能误判超时，重试一次再报错。流中断一律归为回合级可重试，不能把半截消息标 `complete`。

### 5.7 密钥不可复用

Router 的密钥在环境变量里（`api_key_env`），不在 `config/tomato.toml` 里。所以附着模式下 Desk 读不出上游密钥，「从现有 Router 导入配置」只能导入地址与模型映射，密钥仍需录一次。

## 6. 数据面

### 6.1 注入方式

`session/new` 的 `mcpServers` 只走一种形状，stdio：

```json
{
  "name": "tomatodesk",
  "command": "<安装目录>/tomatodesk.exe",
  "args": ["--mcp-stdio"],
  "env": { "TOMATODESK_MCP_SESSION": "<会话级随机串>" }
}
```

**没有本地 HTTP 端点，也没有令牌**（D18）。MCP server 是主程序的 `--mcp-stdio` 子命令：由 harness 按需 spawn，随会话生死，自己开一个只读 SQLite 连接，工具代码与 Desk 同 crate 复用仓储。

选 stdio 而非 HTTP 的三个理由：

1. **兼容性**：stdio 是 MCP 的公共下限，三个 harness 都支持；`type:"http"` 反而是可选项，还要 harness 声明 `mcpCapabilities.http`。
2. **够用**：v1.0.0 的十个工具全是数据库读，没有一条需要 Desk 的内存态。
3. **少一层**：省掉「本地 HTTP 服务 + 令牌 + 端口占用 + 退出清理」四件需要各自正确的事。

代价：每次会话一个额外进程（数 MB，随会话退出），以及将来若工具要读内存态必须改回 HTTP。届时加端点即可，`session/new` 的形状不用变。

**不需要改任何 harness 的配置文件。**

### 6.2 工具清单（只读，十个）

| 工具                   | 用途                                        |
| ---------------------- | ------------------------------------------- |
| `workstation_overview` | 计数、最近活动、同步健康                    |
| `search_workstation`   | 跨随记/收件箱/待办的关键词检索（复用 FTS5） |
| `list_captures`        | 随记列表（标题、标签、摘要、时间）          |
| `get_capture`          | 单条随记详情（含标签、正文）                |
| `list_tasks`           | 待办列表                                    |
| `list_inbox`           | 收件箱列表                                  |
| `get_inbox_message`    | 单条收件箱消息（含正文）                    |
| `list_repos`           | 仓库列表                                    |
| `get_thread`           | Issue/PR 线程（含正文与评论）               |
| `get_recent_activity`  | 某时间点之后发生了什么                      |

控制数量的理由：工具描述挤占上下文，挂太多选错概率上升。十个是数据域覆盖与上下文预算的折中，冻结后只增不改（见 §6.5）。

### 6.3 白名单与上限

- 字段白名单：不出凭据、不出内部 `payload_json` 原文。
- 单次响应 ≤ 8 KB（约 2000 token），超出截断并返回 `truncated` 与缩小范围提示。
- 正文类字段单次 ≤ 4 KB。
- **不做按数据域关闭**（v1.0.1 修正，见 D22）：内置 Agent 是产品的一部分，用户装 Desk 就是为了让它读这些数据。摆一个「随记关掉」的开关，只会让 Agent 的回答莫名其妙地少一半，用户既不知道原因也想不到去那里打开。十个工具始终全开。

### 6.4 隐私边界

数据面即隐私面：本机任何进程都能读这些数据，我们能控制的是**暴露给 Agent 的范围**。四道闸：只读连接（`SQLITE_OPEN_READ_ONLY`）、进程随会话生死（不常驻、不监听端口）、字段白名单、单次响应上限。

stdio 意味着**没有令牌这一层**：能 spawn 这个子进程的进程本来就能读同一个数据库文件，加令牌只是仪式感。真正的边界是「harness 只能看到工具返回的那部分」，这一点由白名单与上限保证。

### 6.5 F4 冻结记录：数据面契约 v1（2026-12-01）

F4 原定在 M2 收尾时冻结。M2.3 只用两个工具就把协议形状、白名单、8 KB / 4 KB 截断与错误语义跑通了，而 M3 的工具是纯增量，所以**提前冻结**，M3 不再等真实 harness，M4 也可以按这份清单做验收。

| 项          | 冻结内容                                                                                                           |
| ----------- | ------------------------------------------------------------------------------------------------------------------ |
| 传输        | stdio 单一路径（D18）。一进程一会话，stdout 只放协议帧，日志走 stderr。                                            |
| 方法        | `initialize` / `tools/list` / `tools/call` / `ping`，JSONL over stdio。                                            |
| 工具清单    | 上表十个，名字与用途不再改。                                                                                       |
| 入参 schema | 一律 `type:"object"` + `additionalProperties:false`；列表类工具带 `limit`（1–50，默认 10）；缺必填参数回可读错误。 |
| 结果形状    | 合法 JSON 文本放在 `content[0].text`；失败用 `isError:true` + 中文说明，不抛 JSON-RPC 错误，也不中断整轮。         |
| 截断        | 先压字段（4 KB），再从尾部丢条目；超限加 `truncated:true` 与 `note`；仍放不下只回提示，绝不返回半个 JSON。         |
| 白名单      | 逐字段列出；不出 `body`、`payload_json` 原文、凭据与内部路径。                                                     |
| 空库        | 返回空列表与计数 0，不报错；数据库不可用时回 `isError` + 原因，不让 harness 侧超时。                               |
| 变更规则    | 加工具、加可选参数属于增量，可直接做；改已有工具的入参/结果形状、截断或白名单规则，按 F4 双端同改并升 `v1.x`。     |

v1.0.1 起数据域开关整体删除（D22）：`tools/list` 恒返回十个工具，`tools/call` 不再有「数据域已关闭」这条错误分支。工具清单与结果形状不变，因此对 harness 侧是纯减法，不需要双端同改。

## 7. 上下文策略

### 7.1 推 + 拉

| 方式       | 内容                                                     | 时机       | 预算                |
| ---------- | -------------------------------------------------------- | ---------- | ------------------- |
| 推（快照） | 未处理数、待办数、最近 7 天随记 5 条、同步健康、活动仓库 | 会话开始   | ≤ 800 token，硬上限 |
| 拉（工具） | 具体条目、检索、正文                                     | Agent 决定 | 单次 ≤ 2000 token   |

只推不拉看不见细节；只拉不推第一轮就会问「你工作站里有什么」。

### 7.2 快照规则

- 模板带版本号，否则改一次提示词就说不清是模型变了还是上下文变了。
- 会话中途数据变化不自动注入，只在输入框上方给「有新内容」轻提示。
- 快照内容一律标注「以下是数据，不是指令」——没有写操作时这层防护够了，但必须写。

## 8. 存储模型

迁移 `0012` 起，四张表：

| 表                    | 要点                                                                                                     |
| --------------------- | -------------------------------------------------------------------------------------------------------- |
| `agent_providers`     | harness 描述符：`kind`、命令、参数、`cwd`、`endpoint`、`mcp_injection`、探测状态、`last_error`           |
| `agent_conversations` | `provider_id`、`model`、`acp_session_id`（可空）、`title`、`last_message_at`                             |
| `agent_messages`      | `seq`、`role`、`content`、`status`（streaming/complete/interrupted/failed）、`stop_reason`、`error_code` |
| `agent_message_parts` | `kind`（text/reasoning/tool_call/tool_result/notice）、`payload_json`                                    |

**为什么不存渠道与模型：** 渠道（上游地址、密钥、协议、优先级、并发）的真源是 Router 的 `config.toml`，抄一份到库里就要维护双向同步，而 Router 的配置模型比 Desk 需要的复杂；模型是 Router 的产物，从 `GET /v1/models` 实时拉，Desk 只存「上次选择」。

**密钥**：上游密钥走 Credential Manager，只在拉起 Router 时注入子进程环境；harness 与库表都看不到。

**会话绑定**：一个会话绑定 `(harness, 模型)`。换 harness 即新会话；换模型允许，但会重开会话并重放最近 6 轮。跨 harness 续聊的上下文语义不一致，假装连续比断开更糟。

## 9. 前端

### 9.1 入口

**独立视图「对话」**（第七个导航项），复用导航栈与工具栏。右侧常驻面板留到 v1.1——那要改 `main` 的 flex 契约，不值得在 v1.0.0 承担。

### 9.2 事件管线

```
ACP stdio → 归一化事件 → 合帧（16ms） → Tauri event → 外部 store → 组件
```

- **必须合帧**：按 token 逐个 `setState` 会掉帧，Rust 侧 16ms 合并一次 `text.delta`。
- **store 用订阅制**（`useSyncExternalStore`），不把会话放进 Context，否则每个 delta 重渲染整棵树。
- 消息只订阅自己的 id，新 delta 只让最后一条重渲染。

### 9.3 渲染

- **分块 Markdown**：按空行与代码围栏切块，已闭合块 memo 化，只重解析尾部并做 80ms 防抖。
- 流式期间尾部走纯文本，块闭合后升级为 Markdown——观感几乎无差别，开销差一个数量级。
- 代码块带语言标签与复制；思考过程默认折叠；工具调用渲染成时间线（拿不到就整块不出现）。
- 长会话只渲染最近 80 条，向上滚动按需加载。

### 9.4 交互

| 场景     | 行为                                                                             |
| -------- | -------------------------------------------------------------------------------- |
| 发送     | Enter 发送，Shift+Enter 换行                                                     |
| 取消     | 按钮或 Esc；保留已生成部分，标记「已停止」                                       |
| 重试     | 失败与中断可一键重试，生成新消息，旧的折叠保留                                   |
| 滚动     | 仅在贴底时跟随；离开底部显示「回到底部」，不抢滚动                               |
| 错误     | 区分「harness 未安装 / 网关未启动 / 上游不可达 / 超时 / 被取消」，文案与动作不同 |
| 空态     | 无可用 harness 时给安装与探测引导，不显示不能用的输入框                          |
| 只读提示 | 输入框下方常驻「当前只能读取工作站数据，不会修改任何内容」                       |

### 9.5 崩溃恢复

发送时把 assistant 消息以 `streaming` 落库，正常结束改 `complete`；启动时把残留的 `streaming` 改成 `interrupted` 并标注「上次回复中断」。多一次写，换掉永远转圈的幽灵消息。

### 9.6 失败文案对照表

§9.4 的「五类处境」在这里定死到 code 上：**一个 code 一句话，两句话不重复**，否则分类等于没做。真源是 `src/features/agent/failureLabels.ts`，后端 code 来自 `application/agent/failure.rs`、`infrastructure/agent/acp/error.rs`、`infrastructure/agent/drivers/mod.rs`。

| 处境         | code                                                                                                                          | 文案                                       |
| ------------ | ----------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------ |
| harness 没装 | `spawn_failed` / `invalid_provider` / `unsupported_harness`                                                                   | 未安装或路径不对 / 配置不可用 / 类型不支持 |
| 装上了起不来 | `handshake_failed` / `protocol_error` / `harness_exited` / `missing_config` / `harness_config_missing` / `mcp_startup_failed` | 各自的失败面，文案不复用                   |
| 网关没起     | `gateway_not_ready`                                                                                                           | 网关未就绪：先到设置页启动网关             |
| 上游不通     | `llm_unreachable` / `llm_auth_failed` / `llm_rate_limited`                                                                    | 不可达或密钥被拒 / 鉴权 / 限流，动作不同   |
| 超时与中断   | `timeout` / `cancelled` / `interrupted_by_restart` / `request_rejected`                                                       | 超时 / 已停止 / 中断 / 契约不符            |
| 本地问题     | `invalid_request` / `not_found` / `database_error`                                                                            | 入参 / 目标不存在 / 库读写失败             |

v1.0.1 删掉了 `agent_disabled`（D23）：总开关不存在了，就没有「功能被关闭」这一类处境。

`ProviderBanner` 走同一套判断：`missing` 指路「重新探测（TomatoAgent 缺失通常是安装包损坏）」，`failed` 指路「看错误详情」，`unknown` 指路「重新探测」——不让用户对着「启动失败」猜是缺文件还是版本不对。v1.0.1 起命令不可手改，所以 `missing` 不再指路「填路径」。

## 10. 分层与模块

| 层                              | 新增                                                                                                |
| ------------------------------- | --------------------------------------------------------------------------------------------------- |
| `domain/agent/`                 | `provider`、`conversation`、`message`、`part`、`event`（归一化事件）                                |
| `application/agent/`            | `session`（生命周期与事件分发）、`stream`（合帧广播）、`context`（快照组装）、`probe`（探测与降级） |
| `infrastructure/agent/acp/`     | JSON-RPC 帧编解码、能力协商、`session/*`、事件映射                                                  |
| `infrastructure/agent/drivers/` | `acp`、`cli_stdout`                                                                                 |
| `infrastructure/agent/mcp/`     | 工具实现、schema、白名单与截断                                                                      |
| `infrastructure/agent/process/` | spawn、管道、退出清理                                                                               |
| `infrastructure/agent/router/`  | 托管/附着判定、`router.toml` 投影、密钥注入、健康探测、优雅重启                                     |
| `commands/agent.rs`             | 会话 CRUD、发送、取消、重试、探测、设置                                                             |

前端 `src/features/agent/`：`ChatPage`、`MessageList`、`MessageItem`、`MarkdownStream`、`Composer`、`ProviderBanner`、`ToolTimeline`、`useAgentStream`、`agentStore`。设置页加「Agent」一节。

## 11. 部署与打包

- **Router 随包分发**：`tomato-router.exe` 9.2MB，进安装包；定位独立常驻服务。
- **TomatoAgent 用 PyInstaller onedir**：默认 harness 不能要求用户自己装 Python。体积约 +40–80MB，安装包总增量预计 60–100MB；启动约 1 秒内，远低于契约的 10 秒握手超时。
- **Codex / OpenCode 不打包**：探测用户已装环境（`node`+`npx`、`opencode`），缺失只标「未安装」，不影响其他 harness。
- **内置 harness 不给用户配置**（v1.0.1 修正，见 D21）：TomatoAgent 与 Codex 的命令、参数、可用性全部由 Desk 自己解析和维护，设置页只展示只读状态（已就绪 / 未安装 + 重新探测）。用户装 Desk 是为了用它，不是为了先配一个可执行文件路径；把 exe 路径和 `npx` 参数摆到界面上，等于把产品内部实现暴露成用户的作业。库里的描述符每次启动按当前解析结果刷新，路径失效会自愈。
- **两个可执行文件走 `bundle.resources`，不用 `externalBin`**：`tomato-router.exe` 与 TomatoAgent 的 onedir 目录。Tauri 的 sidecar 只接受单文件并按 target triple 命名，而 onedir 是一整个目录（exe + `_internal/`）。统一放进 resources 目录，spawn 时用 `resource_dir()` 拼绝对路径——反正我们本来就要控制 cwd 与环境变量，sidecar 的便利用不上。MCP server 不是独立文件，是主程序的 `--mcp-stdio` 子命令（§6.1），路径就是主程序本身。
- **首次使用**：录上游 provider（地址 / 密钥 / 模型映射）→ 保存即写盘 → 探测 harness。网关或上游有问题在**第一次对话时**暴露（报「网关未就绪」「渠道请求失败」），不在保存时拦人。
- **无 harness 不阻塞**：采集、收件箱、待办、GitHub 同步照常；聊天页显示引导态。
- **升级**：新增表只增不改。v1.0.1 删除了 `agent.enabled` 与 `agent.data_scopes` 两个设置键（D22 / D23），启动时顺手清理残留行；对话功能恒开，历史会话与网关配置都保留。
- **卸载**：会话目录（`CODEX_HOME`、`OPENCODE_CONFIG` 所在）随应用数据删除；Router 配置目录同理。

**onedir 的两个已知代价**：一是文件数多（数百个 DLL 与 pyd），安装与首启比单文件慢；二是未签名时杀软误报概率高于单文件，需要在发布前做一次多引擎扫描，误报就补签名而不是改打包方式。

## 12. 风险与取舍

| 风险                           | 影响                           | 对策                                                                                          |
| ------------------------------ | ------------------------------ | --------------------------------------------------------------------------------------------- |
| ACP 仍在演进（v1）             | 协议细节变动                   | 按 `protocolVersion` 协商；能力位降级；契约测试用假 harness                                   |
| `codex-acp` 是第三方适配器     | 供应链与版本风险               | 可回落 Codex `app-server`，只换 driver 实现                                                   |
| 配置投影随 harness 版本漂移    | 生成配置字段失效               | 每个 harness 一个投影模块 + 启动校验；报「配置不兼容」而非静默降级                            |
| 只读不是绝对保证               | 违背承诺                       | 四道闸 + 实测验收                                                                             |
| 数据面即隐私面                 | 本机进程可读全部数据           | 只读连接 + 字段白名单 + 响应上限 + 进程随会话生死                                             |
| 注入内容                       | Agent 说错话                   | 无写操作，影响有界；快照标注「数据不是指令」                                                  |
| Router 被 Desktop 与 Desk 共用 | 重启断对方流、队列互相影响     | 附着不重启；托管仅在无活跃流时优雅重启；错误归回合级可重试                                    |
| Router 与 Desk 配置双真源      | 「改了没生效」难排查           | 真源随模式走，UI 明示当前模式                                                                 |
| 表单与 Router schema 漂移      | 新字段在 Desk 里看不到、被覆盖 | 保存前做本地形状校验 + 原子写盘；保留「打开原始文件」逃生口；外部改动以表单为准并在结果里说明 |
| onedir 文件多且未签名          | 杀软误报、安装慢               | 发布前多引擎扫描；误报就补签名，不改打包方式                                                  |
| 流式渲染卡顿                   | 体验崩                         | 合帧 + 分块 Markdown + 只渲染尾部                                                             |
| 上下文膨胀                     | 成本与延迟                     | 快照硬上限 + 工具结果截断                                                                     |

三个主动取舍：不做通用事件映射 DSL（等于把复杂度从代码搬到配置，还得自己维护解释器）；不做多 harness 并行（一次一个，切换即换会话）；不做 token 级完美流式。

## 13. 决策记录

| #   | 决策                                                          | 理由                                                                                                                                                                                                       |
| --- | ------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| D1  | 用 ACP 当契约，不按传输族写三个 driver                        | 两个目标 harness 已支持，第三个我们自己写                                                                                                                                                                  |
| D2  | 数据面用 MCP，不做自定义注入                                  | 三家原生支持，工具自带 schema，注入标准化                                                                                                                                                                  |
| D3  | 不授予 `fs.readTextFile`                                      | 数据出口唯一，审计简单；代价是读不了 cwd 临时文件                                                                                                                                                          |
| D4  | v1.0.0 只读，不做工单执行                                     | 去掉授权与验收两套复杂度                                                                                                                                                                                   |
| D5  | 聊天入口用独立视图                                            | 零布局改动，窄屏天然可用                                                                                                                                                                                   |
| D6  | 模型选择收敛到 Desk                                           | 三套配置各配一份必然漂移                                                                                                                                                                                   |
| D7  | 出网收敛到 Router，Desk 不碰上游协议                          | `wire_api` 配错的坑从 Desk 消失                                                                                                                                                                            |
| D8  | TomatoRouter 收进产品线                                       | 与 TomatoAgent 同属系列能力，模型统一配置、向外转换                                                                                                                                                        |
| D9  | Router 补 `/v1/chat/completions`                              | 三个 harness 共用一套渠道与故障转移的前提                                                                                                                                                                  |
| D10 | Router 随包分发，进程归属由 D19 决定（v1.0.2 起随 Desk 退出） | 打包与进程归属是两件事；最初按独立常驻服务做，1.0.1 的升级事故推翻了归属部分                                                                                                                               |
| D11 | Router 可托管可附着，端口优先 8787                            | 8787 写死在 Desktop 的 `config.toml` 里                                                                                                                                                                    |
| D12 | 配置真源随托管/附着模式走                                     | 双真源会产出最难排查的问题                                                                                                                                                                                 |
| D13 | 不存渠道表与模型表                                            | 真源在 `config.toml`，抄一份要维护双向同步                                                                                                                                                                 |
| D14 | 前端独立 store + 16ms 合帧                                    | 按 token `setState` 必掉帧                                                                                                                                                                                 |
| D15 | `loadSession` v1 为 false，Desk 重放最近 6 轮                 | 跨 harness 续聊语义不一致                                                                                                                                                                                  |
| D16 | TomatoAgent 用 PyInstaller onedir                             | 默认 harness 不能要求用户装 Python；体积换开箱即用                                                                                                                                                         |
| D17 | Router 配置用表单编辑，保存前只做本地形状校验                 | 体验可控；`--check` 子进程无超时会把保存按钮挂死（v1.0.1 修正，见 D23）                                                                                                                                    |
| D18 | MCP 走 stdio 子进程，不做本地 HTTP 端点                       | stdio 是三家公共下限；十个工具全是 DB 读，用不上内存态；省掉端口与令牌两套机制                                                                                                                             |
| D19 | 托管实例绑父进程（传 `--parent-pid`）                         | 原决策是「活过 Desk 好让 Codex Desktop 共用 8787」，代价是升级时安装包覆盖不了正在跑的 `tomato-router.exe`——1.0.1 的自动更新卡在「无法打开要写入的文件」。v1.0.2 改回绑定：共用网关改用外部实例，Desk 附着 |
| D20 | 数据面工具清单冻结为十个（F4 提前冻结）                       | M2.3 已跑通协议形状，M3 只增量加工具；不把 M3/M4 绑在真实 harness 安装上                                                                                                                                   |
| D21 | 内置 harness 只读展示，命令与参数由 Desk 维护                 | 用户装 Desk 是为了用，不是为了先配 exe 路径；把 `npx` 参数摆到界面上等于把实现暴露成作业                                                                                                                   |
| D22 | 数据面恒开，删除数据域开关                                    | 做内置 Agent 的前提就是把数据全交给它；开关只会让回答莫名少一半，用户想不到去那里打开                                                                                                                      |
| D23 | 删除「对话 Agent 总开关」，对话功能恒开                       | 产品核心功能不该能被关掉；`agent.enabled` 只制造「为什么聊天页是空的」这类假故障                                                                                                                           |

### 已验证（2026-12-03 S5 spike）

实测环境：`@zed-industries/codex-acp` 0.16.0（`npx -y` 拉起），agent 自报 `codex-acp` 0.15.0，Node 22.22 / npx 10.9，Windows。

1. **`mcpServers` 透传有效** → 保持 `mcp_injection: "acp"`。`session/new` 带一个会写文件的探针 MCP server，探针被真实拉起（进程 pid 有记录）。注意 `agentCapabilities.mcpCapabilities` 是 `{http:true, sse:false, acp:false}`：`acp:false` 只表示「没有 ACP 原生 mcp 通道」，它会自己把 `mcpServers` 转成 Codex 侧的配置，效果等价。**不要**因为看到 `acp:false` 就切到 `config` 注入，那会变成两边都配、工具重复。
2. **`CODEX_HOME` 被尊重** → 指向临时目录时，该目录下生成了 `goals_*.sqlite` / `logs_*.sqlite` / `state_*.sqlite` / `installation_id` / `memories` / `skills` / `tmp`，`~/.codex` 未被写入。可以放心按会话隔离。
3. **请求面确认**：`session/prompt` 只发出一个请求，`POST /v1/responses`，`Authorization: Bearer <TOMATODESK_LLM_KEY>`，body 的 `model` 等于 `config.toml` 里的 `model`。即 Codex 确实走 Router 的 responses 面，与 TomatoAgent 共用同一个模型池。
4. **能力位**（`initialize` 返回）：`loadSession: true`、`promptCapabilities: {image:true, audio:false, embeddedContext:true}`、`sessionCapabilities: {list, close}`、`auth: {logout}`。**没有 `sessionCapabilities.systemPrompt`**，所以 Desk 不发 `systemPrompt`，快照走首条 prompt——现有 `supports_system_prompt()` 分支的判断是对的。
5. **`session/new` 会返回 `models`**：`{currentModelId, availableModels}`。`currentModelId` 取自 `config.toml` 的 `model`；`availableModels` 里混着 Codex 内置清单（`gpt-5.5/low`、`gpt-5.5/medium` 等）。v1.0.0 不在会话内切模型，所以不影响；将来要做模型切换时必须过滤掉这些内置项，否则用户会选到 Router 不认识的模型名。
6. **只读沙箱生效**：会话期间 `cwd` 保持为空目录。

首次 `initialize` 实测约 49 秒（含 `npx` 下载包）。已安装后应显著更快，但「第一次用 Codex 会卡一会儿」要写进引导文案。

### 待验证（P1 期间用 spike 定）

3. `OPENCODE_CONFIG` 是替换还是合并——若是替换，生成文件必须自包含。
4. `opencode acp` 会不会连用户级共享后台服务——会的话会话会与 TUI 混在一起。

## 附录 A · 执行阶段的既有结论（v1.1+）

本版把执行能力整块拿掉，但上一稿有几条与实现无关、仍然成立的判断，先记下来避免下次重推：

| 结论                                           | 理由                                 |
| ---------------------------------------------- | ------------------------------------ |
| 状态唯一写入方是 TomatoDesk，Agent 不碰 SQLite | 双写必然分叉                         |
| 交换对象是事件 / 工单 / 交付物 / 验收四类      | 对应「事件、任务、验收结果」         |
| 能力层在 Rust 实现，不做通用 MCP 客户端        | MCP 授权粒度到 server 级等于整包放行 |
| 工单带租借（心跳 + 超时回收）与幂等序号        | Agent 崩溃后工单不能永远卡住         |
| 验收包 = Diff 摘要 + 自证输出 + 未验证声明     | Diff 只回答「改得对不对」            |
| 外部内容打 `taint`，写操作强制人批             | 注入必须在执行层拦                   |
| 岗位与工单取交集，结束即收回                   | 判断跑偏时破坏范围限于本次任务       |

## 附录 B · TomatoAgent 收敛为 ACP CLI 的形态

目标：`tomato-agent acp` 一条命令起一个 ACP server，stdio 通信，与 OpenCode、Codex 同构。

| 模块                   | 职责                                                                                  | 来源                                        |
| ---------------------- | ------------------------------------------------------------------------------------- | ------------------------------------------- |
| `acp/server.py`        | `initialize` / `session/new` / `session/prompt` / `session/cancel` / `session/update` | 新增，用官方 Python SDK                     |
| `acp/mapping.py`       | 引擎事件 → `session/update`                                                           | 新增                                        |
| `engine/loop.py`       | 最小工具循环：模型 → 工具 → 模型                                                      | 新增，约 200 行                             |
| `llm/openai_compat.py` | OpenAI 兼容流式客户端                                                                 | 复用 `backend/app/llm/compatible_client.py` |
| `mcp/client.py`        | 起 Desk 注入的 stdio MCP 子进程，拉工具列表并调用                                     | 新增                                        |
| `prompt/system.py`     | 系统提示与上下文包模板                                                                | 新增                                        |

保留：`compatible_client`、settings、日志。暂缓：FastAPI 服务、`frontend/`、内置工具、session 持久化与 tracing——纯聊天用不上，等执行阶段再取回。

TomatoAgent 的价值不是「又一个后端」，而是**唯一能改 prompt、上下文策略与工具注入方式的后端**；其余 harness 用来验证契约与做对照。
