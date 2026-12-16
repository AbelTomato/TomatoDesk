# 实施计划：Session 标题总结

- 状态：已完成（2026-12-16；代码、自动化测试与文档已收口，真实网关下的人工走查待用户执行）
- 创建日期：2026-12-15
- 最后更新：2026-12-16
- 负责人：Agent

## 目标

首轮对话完成后，复用当前会话模型概括这一轮问答生成会话标题；模型不可用、超时或返回无效内容时静默保留首条消息截断标题。同时支持手动重命名与手动重新生成标题。

## 背景与现状

- 会话标题目前由 `AgentConversationRepository::adopt_title_from_first_message` 在发送首条消息时截取首行前 24 字生成，没有手动重命名，也没有模型总结。
- Desk 不直连上游，模型调用走本地 TomatoRouter；现有 `GatewayRuntime::endpoint()` 已提供端口、就绪状态、本地令牌与模型列表，Router 提供 `POST /v1/chat/completions`。
- 前端侧栏与顶栏标题来自 `state.conversations`，turn 结束后不会再次拉取列表，因此标题更新需要独立事件通知。

## 范围

### 包含

- 迁移 `0016_agent_title_source.sql`：为 `agent_conversations` 增加 `title_source`（`first_message` / `generated` / `manual`）。
- 会话领域模型与仓储：标题来源字段、手动重命名、条件写入生成标题、首轮消息查询。
- Router chat 客户端：`infrastructure/agent/router/chat.rs`，请求 `/v1/chat/completions`。
- 标题生成服务：首轮完成后后台触发一次；输入只取首轮用户与助手正文并裁剪；清洗模型输出；手动重新生成允许覆盖 manual；同一会话去重；失败静默降级。
- 事件与命令：`AgentEvent::TitleUpdated` 走现有 `agent-stream` 通道；新增 `rename_agent_conversation` 与 `regenerate_agent_conversation_title`。
- 前端：会话摘要增加 `titleSource`，处理 `title_updated` 事件与标题优先级合并，侧栏加入重命名、重新生成入口及失败轻提示。
- 测试与文档：后端单测/集成测试、前端单测、开发日志。

### 不包含

- 不新增「标题总结模型」设置项，不修改 `router.toml`。
- 不对旧会话做启动时批量回填；旧会话可通过手动重新生成更新标题。
- 不每轮刷新标题，自动生成只发生一次。

## 实施步骤

1. [x] 新增迁移与领域/仓储改动：`title_source` 字段、`TitleSource` 枚举、重命名与条件更新方法、首轮消息查询。
2. [x] 新增 Router chat 客户端与标题生成服务：prompt 组装、输入裁剪、输出清洗、模型选择与降级、去重与事件发送。
3. [x] 接入会话生命周期：首轮完成后后台触发；新增重命名/重新生成命令并注册。
4. [x] 前端 API、store 与页面：`titleSource`、`title_updated`、标题合并优先级、侧栏行内重命名与重新生成按钮。
5. [x] 补充测试并执行验证命令，修复发现的问题。
6. [x] 更新本计划进度与当天开发日志。

## 涉及文件与模块

- `src-tauri/migrations/0016_agent_title_source.sql`：新增标题来源列。
- `src-tauri/src/infrastructure/db/database.rs`：注册迁移 16。
- `src-tauri/src/domain/agent/conversation.rs`、`mod.rs`：`TitleSource` 与会话字段。
- `src-tauri/src/infrastructure/db/repositories/agent_conversation.rs`：标题来源读写、重命名、条件更新。
- `src-tauri/src/infrastructure/db/repositories/agent_message.rs`：`first_turn` 查询。
- `src-tauri/src/infrastructure/agent/router/chat.rs`、`router/mod.rs`：chat completion 客户端。
- `src-tauri/src/application/agent/title.rs`、`mod.rs`：标题生成服务与纯函数。
- `src-tauri/src/application/agent/session.rs`：首轮完成触发、重命名/重新生成入口。
- `src-tauri/src/domain/agent/event.rs`：`TitleUpdated` 事件。
- `src-tauri/src/commands/agent.rs`、`commands/dto.rs`、`lib.rs`：新命令与校验。
- `src/lib/api/agent.ts`：类型与命令封装。
- `src/features/agent/agentStoreCore.ts`、`agentStore.ts`、`ChatPage.tsx`：状态与侧栏交互。
- `src/features/agent/agentStoreCore.test.ts`：前端单测。

## 验证方式

- Rust：`cargo test`（Windows Cargo，带 `--features fixtures`）覆盖标题清洗/裁剪、仓储条件更新、chat 客户端成功/非 200/超时、标题服务成功与降级、首轮自动触发。
- 前端：`pnpm test`、`pnpm lint`、`pnpm build`、`pnpm check:design`。
- 人工走查：首轮完成后侧栏标题自动更新；网关未启动或模型报错时保留截断标题；手动重命名后自动生成不覆盖；重新生成失败保留原标题并出现轻提示。

## 风险与回滚

- 风险：模型返回带引号、前缀或 Markdown 的内容导致标题难看——通过纯函数清洗与单测约束。
- 风险：列表刷新晚于标题事件返回，把新标题覆盖回旧标题——前端按 `titleSource` 优先级合并。
- 风险：手动重命名与后台生成竞态——数据库条件更新 `title_source != 'manual'`，前端事件合并同样保护 manual。
- 回滚：移除新增命令与前端入口；迁移 0016 只增加一列且有默认值，回退代码后旧逻辑忽略该列即可，不影响已有数据。

## 完成标准

- [x] 首轮完成后自动生成标题，失败时静默保留截断标题。
- [x] 支持手动重命名与手动重新生成标题，手动标题不被自动覆盖。
- [x] 后端与前端测试、构建与检查全部通过。
- [x] 实施计划与开发日志已更新。

## 进度记录

- 2026-12-15：创建计划，开始实施。
- 2026-12-16：后端（迁移 0016、领域与仓储、Router chat 客户端、标题服务、命令）与前端（store 合并优先级、侧栏行内重命名/重新生成）落地；补测试并跑通验证命令，详见 `docs/development-logs/2026-12-16.md`。
- 2026-12-16 审阅修正：自动触发条件从发送时的 `assistant.seq == 2` 改为收尾后判断「当前消息是会话第一条完整完成的助手回复且 `title_source == first_message`」。原实现下首轮失败或取消后重试会追加 `seq > 2` 的消息，永远不触发自动总结；现在重试成功的那条会被认作首条完成回复，第二轮以后仍不会重复总结。`first_turn` 同步改为优先取完整回复、取消留下的半截回复只作兜底。
- 2026-12-16 验证：`pnpm test` 145 通过、`lint`/`build`/`check:design`/`format:check` 全绿；Windows Cargo `test --features fixtures -j 1` 全绿（413 单测 + 15 `agent_stream` + 5 `mcp_stdio` + 3 `router_gateway` + 1 `email_probe`）；`fmt --check`、`check --locked`、`clippy` 通过。
- 2026-12-16 遗留：真实网关下的人工走查（首轮自动更新标题、网关未启动降级、手动重命名竞态）尚未执行，代码与自动化测试已覆盖对应路径。
