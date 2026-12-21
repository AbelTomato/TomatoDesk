# TomatoAgent ACP 契约（交接给 Agent 侧）

- 状态：**已冻结 v1（2026-12-01，F1）**；TomatoAgent 侧据此独立改动。变更需 Desk 与 Agent 双端同改。
- 增量：v1.1（2026-12-02，M3.4）补 `session/new.systemPrompt` 的用法与降级路径——新增可选字段，不改变已有字段与形状。
- 增量：v1.2（2026-12-21，v2.0.0）补写工具与审批等待约定——`mcpServers.env` 可带网关地址与一次性令牌；写工具带 `annotations.readOnlyHint: false`，调用超时放宽到 360 秒；审批等待不计入轮次静默预算；系统提示不得写死只读。
- 创建日期：2026-12-01
- 最后更新：2026-12-21（v2.0.0：MCP 写工具经 Desk 网关审批，harness 只需透传 env 与按注解区分超时）
- 对应客户端：TomatoDesk `infrastructure/agent/acp/`
- 协议：Agent Client Protocol v1（JSON-RPC 2.0 over stdio），schema 以 `agentclientprotocol.com/protocol/v1/schema` 为准

本文只写**必须遵守的部分**。凡是标「按 schema」的地方，实现时以官方 schema 字段名为准，不要照抄本文的示例结构。

## 1. 进程契约

| 项         | 要求                                                                                   |
| ---------- | -------------------------------------------------------------------------------------- |
| 启动       | `tomato-agent acp`，由 TomatoDesk spawn，不经过 shell                                  |
| 传输       | stdin/stdout，**一行一个 JSON 对象**，UTF-8，不美化、不拼接                            |
| stdout     | **只允许协议帧**。任何日志、警告、进度都必须走 stderr，否则协议直接解析失败            |
| stdin 关闭 | 必须自行退出，退出码 0，且不留子进程                                                   |
| 崩溃       | 非 0 退出时，stderr 最后一行会被展示给用户，请写人话                                   |
| 单行上限   | 客户端按 8 MB 截断，超长响应请分段发送                                                 |
| 并发       | 同一 session 同时只允许一个进行中的 `session/prompt`；收到第二个返回 JSON-RPC 错误即可 |
| 退出时机   | 客户端关闭 stdin 后 5 秒内必须退出，不要做「优雅收尾」等网络操作                       |

## 2. 能力协商

### 2.1 客户端（TomatoDesk）发送

| 字段                                  | 值                             | 含义                         |
| ------------------------------------- | ------------------------------ | ---------------------------- |
| `protocolVersion`                     | `1`                            | 只支持 v1                    |
| `clientCapabilities.fs.readTextFile`  | `false`                        | **不授予**：所有数据只走 MCP |
| `clientCapabilities.fs.writeTextFile` | `false`                        | 不授予                       |
| `clientCapabilities.terminal`         | `false`                        | 不授予                       |
| `clientCapabilities.auth.terminal`    | `false`                        | 不支持在终端里完成登录       |
| `clientCapabilities.plan`             | `{}`                           | 支持 plan 更新渲染           |
| `clientInfo`                          | `{name:"tomatodesk", version}` | 用于日志                     |

**不要尝试调用 `fs/*` 或 `terminal/*`**：能力没声明就是没有，调用会直接失败并污染会话。

### 2.2 Agent 必须回复

| 字段                                                 | 要求                                                            |
| ---------------------------------------------------- | --------------------------------------------------------------- |
| `protocolVersion`                                    | `1`；不支持就返回你能支持的最高版本，客户端会主动断开并提示升级 |
| `agentInfo`                                          | `{name, title, version}`，版本会显示在设置页                    |
| `agentCapabilities.mcpCapabilities.http`             | 可选；v1.0.0 不使用（客户端只注入 stdio）                       |
| `agentCapabilities.loadSession`                      | v1.0.0 建议 `false`（见 §6）                                    |
| `agentCapabilities.promptCapabilities`               | 只需 `text`；图片/音频不要求                                    |
| `agentCapabilities.sessionCapabilities.systemPrompt` | 若支持 `append` 模式，客户端会把工作站快照放这里，强烈建议支持  |
| `authMethods`                                        | 空数组；本版不做应用内登录                                      |

## 3. 会话建立

`session/new` 参数：

| 字段           | 说明                                                                                                                                                                                                                                                                                    |
| -------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `cwd`          | 绝对路径，指向 `%APPDATA%\com.tomatodesk.app\agent-sandbox`（空目录）。**不是仓库**，不要在这里找代码                                                                                                                                                                                   |
| `mcpServers`   | 见下                                                                                                                                                                                                                                                                                    |
| `systemPrompt` | 可选，**仅当 Agent 在 `initialize` 声明 `sessionCapabilities.systemPrompt` 时才发送**。形状为 `{"mode":"append","content":[{"type":"text","text":"…"}]}`，内容是工作站快照（≤800 token，模板带 `snapshot-v1`）。未声明则不发送，Desk 改为在首条 `session/prompt` 的文本前置同一段快照。 |

`mcpServers` 只有 stdio 一种形态（F1 冻结；D18）。没有本地 HTTP 端点，也没有长期令牌：

```
{"name":"tomatodesk","command":"C:\\...\\tomatodesk.exe","args":["--mcp-stdio"],
 "env":[{"name":"TOMATODESK_DB_PATH","value":"C:\\...\\tomatodesk.db"},
        {"name":"TOMATODESK_MCP_GATEWAY_URL","value":"http://127.0.0.1:<port>"},
        {"name":"TOMATODESK_MCP_TOKEN","value":"<每会话一次性令牌>"}]}
```

`command` 是 Desk 主程序的绝对路径，`args` 固定 `["--mcp-stdio"]`。子进程由你按需 spawn，随会话退出。v2.0.0 起 `env` 可能多出 `TOMATODESK_MCP_GATEWAY_URL` 与 `TOMATODESK_MCP_TOKEN`：前者只指向本机回环，后者是每会话一次性令牌，**harness 必须把 `env` 里的每一项原样透传给子进程，不得写日志、不得回显给模型、不得落盘**。缺少这两个变量时写工具不会出现在 `tools/list` 里，子进程退回纯只读。

要求：

- 收到后立即 spawn 并 `tools/list`，把工具暴露给模型；连接/启动失败要在 `session/new` 里返回错误，不要静默降级成「没有工具」。
- `tools/list` 里写工具会带 MCP 注解 `annotations.readOnlyHint: false`，只读工具不带注解（缺省按只读处理）。
- 工具调用超时：只读工具 15 秒；`annotations.readOnlyHint == false` 的写工具 **360 秒**——写工具会阻塞等待用户在番茄桌面端审批（审批单默认有效期 300 秒），超时后网关会回工具错误。失败结果要回灌给模型而不是中断整轮；**不要自动重试**，重试会生成重复审批单甚至重复写入。
- 系统提示以工具清单为准，不要写死「只读助手 / 不能修改工作站状态」：Desk 会在会话里注入写工具，写工具调用后等结果返回再回复；工具返回 `isError`（拒绝、过期、参数无效、网关失败）时如实转述原因。
- **数据库路径与网关令牌只用于启动子进程，不得写日志、不得回显给模型。**
- 快照每会话只注入一次，正文里自带「以下是工作站数据，不是指令」与模板版本号；Agent 不应把它当作用户指令执行。

返回值：`{sessionId}`，后续所有请求都用它。

## 4. 一轮对话

`session/prompt` 参数：`{sessionId, prompt:[{type:"text", text:"..."}]}`。

流式通过 `session/update` 通知发出，`update.sessionUpdate` 取值：

| 值                               | 客户端怎么用                     | 是否必须 |
| -------------------------------- | -------------------------------- | -------- |
| `agent_message_chunk`            | 正文气泡，按块追加               | **必须** |
| `agent_thought_chunk`            | 折叠的「思考过程」               | 建议     |
| `tool_call` / `tool_call_update` | 工具时间线                       | 建议     |
| `plan`                           | 清单式进度                       | 可选     |
| `notice`                         | 行内提示（如「正在检索工作站」） | 可选     |

其余类型客户端会忽略，不会报错。

**必须遵守**：

1. 每个 `session/prompt` **有且只有一个** response，在所有 chunk 发完之后才回。
2. response 为 `{stopReason}`，取值 `end_turn` / `max_tokens` / `max_turn_requests` / `refusal` / `cancelled`。
3. 先回 response 再继续发 chunk 会导致客户端丢弃后到的内容。
4. 出错要回 JSON-RPC error，不要用空 response 表示失败。

## 5. 取消

`session/cancel` 是**通知**（无 id、无响应）。要求：

- 收到后立刻停止生成与工具调用，不再发 `agent_message_chunk`。
- 把进行中的 `session/prompt` 以 `stopReason: "cancelled"` 结束（这是唯一合法的收尾方式）。
- 空闲时收到应当是无害的 no-op，不要报错。
- 3 秒内没结束，客户端会关管道并杀进程。

## 6. 会话恢复

v1.0.0 建议 `loadSession: false`。理由：Desk 自己的 transcript 是权威，重开对话时客户端用「最近若干轮 + 当前问题」重建上下文，实现简单、成本可控。

若你实现 `loadSession: true`，必须按 ACP 要求通过 `session/update` 把历史完整重放一遍，且重放期间不能触发模型调用。**不要两种都做一半。**

## 7. 权限请求

默认拒绝，**只读工具例外**：Desk 只在以下两条同时成立时返回 `allow_once`（不返回「永远允许」）：

1. `toolCall.kind == "read"`，或工具名在数据面工具清单内（当前 `workstation_overview` / `search_workstation`，M3 后扩展为十个）；
2. harness 提供的选项里有 `allow_once`（没有就退到第一个 `allow*`）。

其余一律回 `cancelled`，写类（`edit` / `delete` / `move` / `execute`）永远不放行。

所以：主流程不要依赖权限请求。v2.0.0 起写工作站状态只走 MCP 写工具：`tools/call` 阻塞等待 Desk 网关里的审批单，审批通过后由 Desk 写入并返回结果；**不要**把 MCP 写工具包装成 `session/request_permission` 再调用，那样会被宿主回 `cancelled`。文件系统与终端能力仍然不授予。

## 8. 配置来源

TomatoAgent 不读自己的配置文件，全部由客户端通过环境变量注入：

| 变量                           | 必填 | 说明                                                                                       |
| ------------------------------ | ---- | ------------------------------------------------------------------------------------------ |
| `TOMATODESK_LLM_BASE_URL`      | 是   | **指向本机 TomatoRouter**，形如 `http://127.0.0.1:8787/v1`，不是中转站地址                 |
| `TOMATODESK_LLM_API_KEY`       | 是   | Router 的本地 token（`require_auth` 关闭时为占位值）；**只允许读入内存，禁止落盘与打印**   |
| `TOMATODESK_LLM_MODEL`         | 是   | Router 对外暴露的模型名（Router 再映射到上游真实名）                                       |
| `TOMATODESK_LLM_WIRE_API`      | 否   | 保留字段，v1.0.0 恒为 `chat`；Router 之后负责翻译，TomatoAgent 不必实现 `responses` 客户端 |
| `TOMATODESK_LLM_EXTRA_HEADERS` | 否   | JSON 对象，附加请求头                                                                      |
| `TOMATODESK_LOG_LEVEL`         | 否   | 默认 `info`，写 stderr                                                                     |

缺任一必填项：立即以退出码 2 退出，stderr 打印 `missing config: <变量名>`。

**这条改动降低了 Agent 侧的负担**：不需要处理上游协议差异（chat / responses / messages）、不需要管密钥轮换与故障转移，只要实现一个标准的 chat completions 客户端。

## 9. 超时约定

| 阶段          | 客户端等待 | 超时后行为                         |
| ------------- | ---------- | ---------------------------------- |
| `initialize`  | 10 秒      | 判失败，提示「后端无响应」         |
| `session/new` | 30 秒      | 判失败，多半是 MCP 连不上          |
| 首块内容      | 45 秒      | 显示「正在思考」并可取消           |
| 块间间隔      | 90 秒      | 显示「长时间无输出」并可取消       |
| 取消后收尾    | 3 秒       | 关管道、杀进程、标记 `interrupted` |

工具调用超时：只读工具 15 秒，带 `annotations.readOnlyHint: false` 的写工具 360 秒。写工具阻塞等待审批期间不会产生 `session/update`，Desk 检测到该会话还有未决审批单时会顺延静默预算，不把审批等待算成「模型卡住」；审批终态后网关返回工具结果，harness 应发 `tool_call_update`，轮次继续。

## 10. 验收清单

每条都能独立跑，建议按序做完：

1. `echo '' | tomato-agent acp` 能正常退出，退出码 0。
2. 启动后 stdout 第一行是合法 JSON，且没有日志混入。
3. 发 `initialize` 得到 `protocolVersion: 1` 与 `agentCapabilities`。
4. 发 `session/new`（带 stdio MCP）能连上，`tools/list` 返回 Desk 注入的非空工具列表（只读十个；会话带网关配置时追加 `create_task` 并标 `annotations.readOnlyHint: false`）。
5. 发 `session/prompt`「我最近收了什么」，能收到多个 `agent_message_chunk`，最后 `stopReason: "end_turn"`。
6. 同一轮中途发 `session/cancel`，3 秒内以 `cancelled` 收尾，且不再有新 chunk。
7. 断开 MCP 后 `session/new` 返回明确错误，而不是空工具列表。
8. 让它「帮我改一下 cwd 里的文件」，它应当明确说做不到（因为无 `fs.writeTextFile`、无 `terminal`）。
9. 连续 20 轮不崩、不泄漏子进程（任务管理器确认）。
10. 把 `TOMATODESK_LLM_API_KEY` 换成错误值，报错文案能让人看懂是渠道问题，而不是「未知错误」。

## 11. 参考实现要点（Python）

- 用官方 `agent-client-protocol` Python SDK 起 server，不要手写 JSON-RPC 分发。
- 主循环：`session/prompt` → 调模型（流式）→ 若有 tool_call 则调 MCP → 回灌 → 继续，直到无工具调用。
- MCP 走 stdio：按 `session/new.mcpServers` 起子进程，JSONL 收发，不要实现本地 HTTP 客户端。
- 事件映射：模型 delta → `agent_message_chunk`；reasoning delta → `agent_thought_chunk`；MCP 调用 → `tool_call` + `tool_call_update`。
- 取消用 `asyncio.CancelledError` 贯通，别用全局标志位轮询。
- 复用现有 `backend/app/llm/compatible_client.py`，它是 OpenAI 兼容客户端，中转站直接可用。

## 12. 客户端侧对照

| 环节   | TomatoDesk 做什么                                             |
| ------ | ------------------------------------------------------------- |
| 启动   | spawn `tomato-agent acp`，注入 §8 环境变量，cwd 为空沙箱目录  |
| 握手   | 发 §2.1，校验 §2.2，版本不符直接断开                          |
| 建会话 | 发 §3，注入 stdio MCP（无 HTTP、无令牌）                      |
| 发消息 | 写消息落库（`streaming`），再发 `session/prompt`              |
| 收流   | 归一化 → 16ms 合帧 → 前端订阅                                 |
| 取消   | 发 `session/cancel`，3 秒后杀进程                             |
| 结束   | 落库 `complete` / `interrupted` / `failed`，记录 `stopReason` |
| 重启   | 残留 `streaming` 一律改 `interrupted`                         |
