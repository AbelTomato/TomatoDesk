# 实施计划：M1 · Desk 骨架（ACP client + 流式 UI）

- 状态：已完成（2026-12-01），验证全绿；M2 可直接把假 agent 换成 `opencode acp`
- 创建日期：2026-12-01
- 最后更新：2026-12-01 16:35
- 上级计划：`docs/execution-plans/2026-12-01-agent-chat.md`（M1 展开）
- 规范依据：`docs/design/agent-integration.md` §3.1、§8、§9、§10

## 目标

不接任何真实 harness，用假 ACP agent 把「发送 → 流式出字 → 取消 → 崩溃恢复」这条链路在 Desk 内部完整跑通，并定下归一化事件与四张表。M1 结束时，M2 只需要把假 agent 换成 `opencode acp`，前端与状态机一行不改。

## 背景与现状

- Desk 当前 v0.9.3：采集、收件箱、待办、仓库、搜索、设置六个视图，自建导航栈（`src/app/navigation.ts`），命令层统一 `CommandResult<T>`，迁移到 0011。
- 没有状态管理库（无 zustand），前端跨组件通信用 DOM CustomEvent（`src/lib/events.ts`）+ Context（`useNavigation` / `useToolbar`）；后端用 `app.emit` 推 Tauri 事件。
- `tokio` 当前只开了 `rt` / `sync` / `time`，**没有 `process` 与 `io-util`**——M1 要起子进程，必须补。
- 无任何 Agent 相关代码，`agent` 视图不存在。

## 范围

### 包含

- ACP client（帧编解码、请求路由、能力协商、超时、取消、进程回收）。
- 假 ACP agent（可吐流、可取消、可中途退出）。
- 归一化事件模型 + 16ms 合帧 + Tauri 事件广播。
- 迁移 `0012`：四张表 + 启动时把残留 `streaming` 改 `interrupted`。
- 第七个导航视图「对话」与前端流式渲染骨架。
- `agent.*` 命令层（会话 CRUD、发送、取消、探测）。

### 不包含

真实 harness（M2）、Router 托管与 `router.toml` 投影（M2）、MCP 数据面（M2/M3）、配置投影（M2）、工具时间线真实数据（M1 只渲染假数据）、右侧常驻面板。

## 技术方案

### 1. ACP client

模块 `src-tauri/src/infrastructure/agent/acp/`：

| 文件 | 职责 |
| ---- | ---- |
| `protocol.rs` | `initialize` / `session/new` / `session/prompt` / `session/cancel` / `session/update` 的 serde 类型，字段以官方 schema 为准 |
| `frame.rs` | JSONL 编解码：一行一帧；写侧加 `\n` 并 flush |
| `client.rs` | 请求 id 自增、pending 表（`HashMap<u64, oneshot::Sender<Result<Value, AcpError>>>`）、通知分发到 `mpsc` |
| `process.rs` | spawn、stdout 读循环、stderr 排空、退出回收 |
| `error.rs` | `AcpError`：`Spawn` / `Handshake` / `Protocol` / `Timeout` / `Cancelled` / `Exited` |

四个必须写对的细节：

1. **stderr 必须排空。** 不读的话管道 64KB 写满，子进程直接阻塞在日志上，表现为「握手卡住」。读进一个环形缓冲（保留最近 200 行）供错误展示，不直接打印。
2. **Windows 不弹黑框。** `tokio::process::Command` 加 `creation_flags(0x0800_0000)`（`CREATE_NO_WINDOW`），否则每次开会话闪一个终端窗口。不走 shell，直接 spawn 可执行文件。
3. **stdout 解析失败不要立刻杀。** 先记日志并跳过该行；连续 5 行解析失败才判 `Protocol` 错误并结束会话——否则一条混进来的日志就把会话打死了。
4. **取消是两段式。** 发 `session/cancel`（通知，无响应）→ 等 `stopReason: cancelled` → 2 秒没等到就 kill。`kill_on_drop(true)` 兜底，避免会话对象被丢弃时留孤儿。

超时：`initialize` 10s、`session/new` 30s、`session/prompt` 不设上限（由用户取消或进程退出终止）。

### 2. 假 ACP agent

放 `src-tauri/src/bin/fake_acp_agent.rs`，用 feature 门控，不进发布包：

```toml
[features]
fixtures = []

[[bin]]
name = "fake-acp-agent"
path = "src/bin/fake_acp_agent.rs"
required-features = ["fixtures"]
```

行为：

- `initialize` 回显能力，声明 `mcpCapabilities.http`，不声明 `fs.*` / `terminal`。
- `session/new` 返回固定 `sessionId`，把传进来的 `mcpServers` 原样写进 stderr（用于断言注入正确）。
- `session/prompt` 按 30ms 一个字吐 `agent_message_chunk`，中途插一条 `agent_thought_chunk` 与一次 `tool_call`，最后回 `stopReason: "end_turn"`。
- 收到 `session/cancel` → 停吐、回 `stopReason: "cancelled"`。
- 环境变量 `FAKE_ACP_CRASH_AT=<n>`：吐到第 n 个 chunk 直接 `exit(1)`，用于测中途退出。

集成测试用 `env!("CARGO_BIN_EXE_fake-acp-agent")` 定位可执行文件，跑 `cargo test --features fixtures`。

### 3. 归一化事件与合帧

`src-tauri/src/domain/agent/event.rs` 定义事件枚举，`application/agent/stream.rs` 做合帧：

- 每个会话一条 `mpsc`，收集 `text.delta` / `reasoning.delta`。
- 一个 16ms tick 的合并任务：同一 `(conversation_id, message_id, kind)` 的 delta 拼成一个字符串，一次 `app.emit("agent-stream", batch)`。
- `tool.call` / `turn.completed` / `turn.failed` / `session.closed` 不合并，立即发——它们数量少且带语义。
- 批次结构：`{ conversationId, messageId, parts: [{kind, text}], events: [...] }`。

**不要按 token 逐个 emit**：这是长回复掉帧的主因，也是 M1 就要定死的事，否则 M2 接真实 harness 后前端会以为卡死。

### 4. 迁移 0012

`src-tauri/migrations/0012_agent.sql`，沿用现有风格（TEXT 主键、`strftime('%Y-%m-%dT%H:%M:%fZ','now')`、CHECK 约束、中文注释说明「为什么」）：

- `agent_providers`：`kind`（`acp`/`cli_stdout`）、`label`、`command`、`args_json`、`cwd`、`endpoint`（`responses`/`chat`）、`mcp_injection`（`acp`/`config`）、`readonly`、`enabled`、`probe_status`、`last_error`、时间戳。
- `agent_conversations`：`provider_id`（弱关联，不建外键，与 `tasks.origin_id` 一致）、`model`、`acp_session_id`（可空）、`title`、`last_message_at`。
- `agent_messages`：`conversation_id`、`seq`、`role`、`content`、`status`（`streaming`/`complete`/`interrupted`/`failed`）、`stop_reason`、`error_code`。
- `agent_message_parts`：`message_id`、`ordinal`、`kind`（`text`/`reasoning`/`tool_call`/`tool_result`/`notice`）、`payload_json`。

索引：`agent_messages(conversation_id, seq)` 唯一；`agent_conversations(last_message_at DESC, id DESC)`。

同步在 `database.rs` 的 `MIGRATIONS` 追加 `version: 12`。

### 5. 前端

**导航**：`View` 加 `"agent"`，`VIEW_IDS` 加在 `search` 之后、`settings` 之前；`viewLabels` 给「对话」；`AppShell` 的 `navItems` 同步。`parseInitialNavigation` 的缺省仍是 `captures`，不改。

**store**：`src/features/agent/agentStore.ts`，`useSyncExternalStore` 实现，不引第三方库。

```
state = {
  conversations: ConversationSummary[],
  activeId: string | null,
  messages: Map<messageId, Message>,
  streaming: { messageId: string; pending: string } | null,
}
```

**这里有个必须避开的坑**：`getSnapshot` 每次返回新对象会导致无限重渲染。做法是 store 内部持有不可变快照，只有数据真的变了才换引用；订阅按 `messageId` 粒度注册，新 delta 只唤醒最后一条消息的组件。

**组件**（`src/features/agent/`）：

| 组件 | 职责 |
| ---- | ---- |
| `ChatPage` | 布局：左会话列表（窄屏折叠）、右消息流 + 输入框 |
| `MessageList` | 虚拟化窗口：只渲染最近 80 条，向上滚动按需加载 |
| `MessageItem` | 单条消息，订阅自己的 id |
| `MarkdownStream` | 分块解析：按空行与代码围栏切块，已闭合块 memo，尾部纯文本 + 80ms 防抖后升级为 Markdown |
| `Composer` | Enter 发送 / Shift+Enter 换行 / Esc 取消；只读提示常驻下方 |
| `ProviderBanner` | 未探测到 harness 时的引导态 |
| `ToolTimeline` | 渲染 `tool_call` / `tool_result`；M1 用假数据 |

Markdown 复用现有依赖：`react-markdown` + `remark-gfm` + `rehype-sanitize`（已在 `package.json`），不新增库。

### 6. 命令层

`src-tauri/src/commands/agent.rs`，沿用 `CommandResult<T>` 与 `CommandError::{validation, not_found, internal}`：

- `list_agent_conversations` / `create_agent_conversation` / `get_agent_messages`
- `send_agent_message`（返回 `messageId`，后续内容走事件）
- `cancel_agent_turn`
- `probe_agent_providers`

`lib.rs` 注册命令，`setup` 里起 `application::agent::stream` 的合帧任务，并跑一次「残留 streaming → interrupted」。

## 实施步骤

1. [x] 补依赖：`tokio` 加 `process`、`io-util`；确认 `serde`/`serde_json`/`uuid` 够用，不引新 crate。
2. [x] `domain/agent/`：`event.rs`（归一化事件）、`message.rs`（`Message` / `MessagePart` / `MessageStatus`）。
3. [x] `infrastructure/agent/acp/`：`protocol.rs` → `frame.rs` → `client.rs` → `process.rs`，先写单测再接假 agent。
4. [x] `src/bin/fake_acp_agent.rs` + `Cargo.toml` 的 feature 与 `[[bin]]`。
5. [x] 迁移 `0012_agent.sql` + `database.rs` 注册；补 repository（`agent_providers` / `agent_conversations` / `agent_messages` / `agent_message_parts`）。
6. [x] `application/agent/session.rs`：会话生命周期（建会话 → 握手 → 发送 → 收事件 → 收尾）。
7. [x] `application/agent/stream.rs`：16ms 合帧 + `app.emit`。
8. [x] `commands/agent.rs` + `lib.rs` 注册 + 启动时 `interrupted` 修复。
9. [x] 前端：`navigation.ts` / `AppShell.tsx` 加第七个视图；`lib/api.ts` 补类型与封装。
10. [x] `agentStore.ts`（含快照缓存）+ `useAgentStream`（监听事件、批量灌入）。
11. [x] `ChatPage` / `MessageList` / `MessageItem` / `Composer` / `ProviderBanner` / `ToolTimeline`。
12. [x] `MarkdownStream`：分块 + memo + 尾部防抖。
13. [x] 崩溃恢复联调：`FAKE_ACP_CRASH_AT=5` 跑一次，确认消息落 `interrupted` 且重启后不转圈。
14. [x] 文档：`docs/development.md` 补 `--features fixtures` 的测试命令；开发日志记录。

## 涉及文件与模块

新增：

- `src-tauri/migrations/0012_agent.sql`
- `src-tauri/src/domain/agent/{mod,event,message}.rs`
- `src-tauri/src/application/agent/{mod,session,stream}.rs`
- `src-tauri/src/infrastructure/agent/{mod,acp/{mod,protocol,frame,client,process,error}}.rs`
- `src-tauri/src/infrastructure/db/repositories/agent_*.rs`
- `src-tauri/src/commands/agent.rs`
- `src-tauri/src/bin/fake_acp_agent.rs`
- `src/features/agent/{ChatPage,MessageList,MessageItem,MarkdownStream,Composer,ProviderBanner,ToolTimeline,useAgentStream,agentStore}.tsx|ts`

修改：

- `src-tauri/Cargo.toml`：tokio features、`[features] fixtures`、`[[bin]]`
- `src-tauri/src/infrastructure/db/{mod.rs,database.rs}`：注册迁移与仓储
- `src-tauri/src/commands/mod.rs`、`src-tauri/src/lib.rs`：注册命令与启动任务
- `src/app/navigation.ts`、`src/app/AppShell.tsx`：第七个视图
- `src/lib/api.ts`：Agent 相关类型与 invoke 封装

## 验证方式

| 项 | 命令 / 步骤 | 预期 |
| -- | ----------- | ---- |
| 编译与单测 | `cargo test --features fixtures` | 帧编解码、超时、合帧、迁移全绿 |
| 静态检查 | `cargo clippy --all-targets -- -D warnings` | 无警告 |
| 前端 | `pnpm lint && pnpm test && pnpm build` | 全绿 |
| 流式 | 用假 agent 发一句 200 字的话 | 逐字出现，不卡顿；DevTools 里事件频率 ≈60/s 而非每 token 一次 |
| 取消 | 生成中途按 Esc | 保留已生成内容并标「已停止」，进程被回收（任务管理器无残留） |
| 崩溃 | `FAKE_ACP_CRASH_AT=5` | 消息标 `failed`，可重试；重试生成新消息，旧的折叠保留 |
| 重启恢复 | 流式中杀应用再启动 | 该消息变 `interrupted`，不出现永远转圈的消息 |
| stderr 压力 | 假 agent 持续写 stderr 1MB | 握手不受影响（验证排空正确） |
| 窗口 | 每次新建会话 | 不闪控制台窗口 |

## 风险与回滚

| 风险 | 对策 / 回滚 |
| ---- | ----------- |
| tokio 缺 feature 导致子进程不可用 | 第一步就补 `process`/`io-util`，不等到写 client 才发现 |
| stderr 未排空造成死锁 | 假 agent 专门写 1MB stderr 做压力用例 |
| `useSyncExternalStore` 快照不稳定导致死循环 | store 内缓存快照，引用不变不换；单测覆盖「无变化不重渲染」 |
| 事件风暴拖垮前端 | 16ms 合帧在 Rust 侧完成，前端只做批量灌入 |
| 迁移写坏 | 沿用现有备份机制（`migration_backup`）；0012 只建表不改旧表，可单独回退 |
| 假 agent 混进发布包 | `required-features = ["fixtures"]`，发布构建不带该 feature |

## 完成标准

- [x] 假 agent 能流式出字、能取消、能重试，三场景均有集成测试（`src-tauri/tests/agent_stream.rs`，7 条）。
- [x] 重启后无幽灵消息，残留 `streaming` 全部转 `interrupted`（仓储单测 + 集成测试各一条）。
- [x] 事件频率经合帧后 ≤ 每秒 60 批（16ms tick；单测断言 200 个 delta 压成 ≤5 批且不丢字）。
- [x] `cargo test --features fixtures`（196 单测 + 7 集成）、`clippy -D warnings`、`pnpm lint/test/build` 全绿。
- [x] M2 接入 `opencode acp` 时，前端与 `domain`/`application` 无需改动（本计划的最终判据）。

## 实施记录

按计划的 14 步顺序落地，落点与计划一致，另有六处实现层面的调整，均记录在下方「与计划的偏差」。

### 后端

| 模块 | 文件 | 说明 |
| ---- | ---- | ---- |
| 领域 | `src-tauri/src/domain/agent/{mod,event,message,conversation,provider}.rs` | 归一化事件、消息/分片、会话、harness 描述符 |
| ACP | `src-tauri/src/infrastructure/agent/acp/{mod,protocol,frame,client,process,error}.rs` | 帧编解码、请求路由、能力协商、stderr 排空、`CREATE_NO_WINDOW`、两段式取消 |
| 存储 | `src-tauri/migrations/0012_agent.sql`、`repositories/agent_{provider,conversation,message}.rs` | 四张表 + 三个仓储（消息与分片同仓储） |
| 应用 | `src-tauri/src/application/agent/{session,stream}.rs` | 会话生命周期、16ms 合帧 |
| 命令 | `src-tauri/src/commands/agent.rs`、`lib.rs` | 六个命令 + 启动时补描述符、修残留 `streaming` |
| 假 agent | `src-tauri/src/bin/fake_acp_agent.rs` | `required-features = ["fixtures"]`，参数优先于环境变量 |

### 前端

| 模块 | 文件 | 说明 |
| ---- | ---- | ---- |
| 导航 | `src/app/navigation.ts`、`AppShell.tsx` | 第七个视图「对话」，位于「搜索」与「设置」之间 |
| 命令 | `src/lib/api.ts` | Agent 类型、`AgentEvent` 判别联合、六个 invoke 封装 |
| 状态 | `src/features/agent/agentStoreCore.ts`、`agentStore.ts`、`useAgentStore.ts` | 外部 store + 快照缓存 + 按消息订阅 |
| 流 | `src/features/agent/useAgentStream.ts` | 监听 `agent-stream`，整批灌入 |
| 组件 | `ChatPage` / `MessageList` / `MessageItem` / `MarkdownStream` / `Composer` / `ProviderBanner` / `ToolTimeline` | 分块 Markdown + 尾部 80ms 防抖、贴底跟随、只读提示 |

### 验证结果

| 项 | 命令 / 步骤 | 结果 |
| -- | ----------- | ---- |
| 后端单测 | `cargo test --features fixtures --lib` | 196 passed |
| Agent 集成测试 | `cargo test --features fixtures --test agent_stream` | 7 passed（流式 / 取消 / 崩溃 / stderr 1MB / 探测 OK / 探测 Missing / 重启恢复） |
| 静态检查 | `cargo clippy --features fixtures --all-targets -- -D warnings` | 无警告 |
| 前端 | `pnpm lint`、`pnpm test`（75 passed）、`pnpm build`、`pnpm format:check`、`pnpm check:design` | 全绿 |
| 合帧频率 | 单测 `hub_caps_event_rate_and_preserves_text` | 200 个 delta 压成 ≤5 批，拼接后与原文一致 |
| 崩溃 | 集成测试 `crash_marks_message_failed`（`--crash-at 5`） | 消息落 `failed`，`error_code = harness_exited` |
| 重启恢复 | 集成测试 `restart_turns_leftover_streaming_into_interrupted` | 残留 `streaming` → `interrupted`，已生成内容保留 |

### 与计划的偏差

1. **取消宽限期取 3 秒**（计划写 2 秒）。契约 §5、§9 承诺给 harness 3 秒，取契约值，避免对端按 3 秒实现却被提前杀掉。
2. **tokio 额外加了 `macros`**（计划只要求 `process` + `io-util`）：`#[tokio::test]` 需要它，属于测试依赖。
3. **仓储拆成三个文件**覆盖四个实体：`agent_message_parts` 与 `agent_messages` 同仓储，避免每个分片多一次连接锁与事务边界。
4. **`application` 模块改为 `pub`**：集成测试要驱动会话生命周期；外部消费者只有本仓测试。
5. **领域层多两个文件** `conversation.rs` / `provider.rs`（计划只列了 `mod`/`event`/`message`），避免把描述符塞进 `mod.rs`。
6. **store 拆成 `agentStoreCore.ts` + `agentStore.ts`**：状态逻辑与命令接线分离，单测不需要拉起 Tauri（计划只列了 `agentStore.ts`）。
7. **假 agent 增加命令行参数** `--delay-ms` / `--crash-at` / `--stderr-bytes`（参数优先于环境变量）：集成测试并行跑，进程级环境变量会互相干扰；计划里的 `FAKE_ACP_CRASH_AT` 仍然可用。
8. **`session/prompt` 未设首块 45s / 块间 90s 超时**：M1 按计划「不设上限」实现，契约里的这两条留到 M2 接真实 harness 时再补。

## 进度记录

- 2026-12-01：计划创建，尚未开工。关联开发日志 `docs/development-logs/2026-12-01.md`。
- 2026-12-01 16:35：M1 全部 14 步完成，后端 196 单测 + 7 集成、前端 75 单测与构建全绿；上述偏差已记入「实施记录」。
