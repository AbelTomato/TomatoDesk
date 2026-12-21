# 后续排期：v1.3.0 暂缓的三项功能

- 状态：第 1、2 项已在 v1.4.0 完成；第 3 项继续暂缓
- 创建日期：2026-12-17
- 最后更新：2026-12-18
- 负责人：待定

## 背景

v1.3.0 的范围收敛为「朝闻夕拾」模块。此前讨论过的另外三项功能确认延后，记录在此，等朝闻夕拾落地后再排期。

## 1. Provider 与 Router Chain 独立保存

### 现状

- 设置页 `AgentSection` 维护一份包含 `providers + routes` 的完整草稿，底部只有一个全局「保存」。
- 后端 `RouterConfigService::save` 一次校验并写入整份 `router.toml`；路由链引用不存在的 provider 会拒绝保存。
- 密钥随全局保存写入 Credential Manager。

### 目标

- 每个 provider 卡片内可独立保存 / 放弃修改（含新增、修改、删除与密钥）。
- Router Chain 面板独立保存。
- `router.toml` 仍是唯一真源，不拆文件。

### 设计方向

- 后端提供局部保存命令：`save_router_provider`（按 `originalId` 新增/更新，含密钥迁移）、`delete_router_provider`、`save_router_routes`。
- 保存时读取磁盘当前配置，合并局部变更 → 形状校验 → 原子落盘 → 异步重载网关。
- 路由链编辑器只列出已保存的 provider；新建未保存的 provider 不可被引用。
- provider 改 id 时同步迁移路由链引用；删除被引用的 provider 时先确认，再自动从链中移除。
- 卡片内展示「未保存 / 已保存 HH:mm」，取代底部全局保存提示。

### 已确认（v1.4.0）

- Router Chain 整块保存。
- 每次独立保存后沿用异步重载网关，失败只提示。
- 删除被引用的 provider 时先确认，再自动从链中移除；若移除后某条路由链变空则拒绝删除并提示先调整该路由。
- 旧对话内切模型接受「重建会话 + 重放最近 6 轮」（机制已有），切换后不显示提示文案。
- 旧会话记忆的模型不在 Router 列表时静默切换为第一个可用模型并持久化，不保留不可用展示；仅当网关就绪且模型列表非空时触发。
- 全新安装未选 harness 时自动使用第一个可用项；`pick_default_provider` 保留作兜底，只从界面移除「默认 / Auto」选项。

### 结果（v1.4.0 已完成）

- 后端 `RouterConfigService` 新增 `save_provider` / `delete_provider` / `save_routes`，命令层对应 `save_router_provider` / `delete_router_provider` / `save_router_routes`；统一走「读盘合并 → 全量形状校验 → 写凭据 → 原子落盘」，改名迁移密钥并重写路由链引用，删除时自动摘引用且链变空则拒绝，坏文件不覆盖。
- 前端 `AgentSection` 拆成「磁盘基线 + 工作草稿」，provider 卡片与 Router Chain 面板各自保存 / 放弃并显示「未保存 / 已保存 HH:mm」；路由链只列已保存 provider；旧整份保存与独立密钥命令已移除。见 `docs/execution-plans/2026-12-18-v1.4.0-router-save-and-model-picker.md`。

## 2. 模型选择移入对话框 + Harness 移至设置页 + 记忆模型

### 现状

- 顶栏有 Agent 与模型两个选择器，只影响新建会话。
- 会话创建时把 `provider_id + model` 写入 `agent_conversations`，旧会话不支持换模型。
- 设置页 Agent Runtime 只有只读探测列表。

### 目标

- 模型选择器移入对话输入框（参考 Codex 底部输入框布局），顶栏只保留网关状态与启动按钮。
- Agent harness 选择移到设置页，不再设置默认 Agent / 默认模型。
- 记忆上次使用的模型：新对话沿用上次模型；进入旧对话使用该会话上次使用的模型。

### 设计方向

- 全局记住上次模型（settings 表）；会话行保留并更新自己的 `model`。
- 旧对话内切换模型：更新会话 `model`，重启 ACP 会话并重放最近 6 轮；流式生成中禁用选择器。
- 设置页提供「当前 Agent」单选并持久化；旧会话仍使用自己的 `provider_id`。
- 记忆模型已不在 Router 模型列表时静默切换为第一个可用模型并持久化，不保留不可用展示；仅当网关就绪且模型列表非空时触发。

### 已确认（v1.4.0）

- 接受旧对话切模型的「重建会话 + 重放最近 6 轮」代价，切换后不显示提示文案。
- 全新安装未选择 harness 时自动使用第一个可用项；后端 `pick_default_provider` 保留作兜底。
- 记忆模型不在 Router 列表时静默切换为第一个可用模型并持久化，不保留不可用展示。

### 结果（v1.4.0 已完成）

- 对话页顶栏移除 Agent 与模型下拉，只留网关状态/启动与后端熔断提示；模型选择器移入 `Composer` 底部工具条（新对话显示并写入全局记忆，旧对话只改会话 `model`，流式期间禁用）。
- 后端新增 `set_conversation_model` 语义的 `set_agent_conversation_model` 命令与 `agent.selected_provider_id` / `agent.last_model` 偏好键；`create_conversation` 按「显式 → 已选 harness / 记忆模型 → 自动兜底」解析。
- 静默回退只在网关 `ready` 且 `/v1/models` 非空时生效；新对话记忆模型不可用或旧对话模型不在列表时持久化为第一个可用模型，失败不提示。
- 设置页 `AgentRuntimeSection` 改为「当前 Agent」单选并持久化，未选择或选择失效时高亮自动选中项并标「自动」。见 `docs/execution-plans/2026-12-18-v1.4.0-router-save-and-model-picker.md`。

## 3. 思考强度选择

### 现状

- Router 代码未处理 `reasoning` / `effort` 字段。
- `/v1/models` 只返回模型 id，没有能力元数据。
- Codex 驱动生成的 `config.toml` 未写 reasoning 相关配置。

### 目标

- 模型选择弹层内加入思考强度滑杆（参考 Codex：Low / Medium / High / Extra High + 重置为默认）。
- 强度随会话与全局记忆保存，并传递给 harness 与上游。

### 设计方向

- 会话表增加 `reasoning_effort`（可空）；settings 记住上次强度。
- Codex：在生成 `config.toml` 写入 `model_reasoning_effort`（需实测 `codex-acp` 字段与取值）。
- TomatoAgent：增加读取环境变量并写入请求 `reasoning_effort` / `reasoning.effort`。
- Router：responses / chat / messages 协议翻译时透传或映射强度字段；需要模型能力来源（Router 配置或静态表），不支持的模型隐藏或禁用滑杆。

### 待确认

- 档位是否就定 4 档 + 默认；是否要 Minimal / None。
- 首版覆盖哪些 harness（Codex / TomatoAgent / OpenCode）。
- 模型能力由 Router 配置声明还是 Desk 内置映射。

## 排期结论

- v1.4.0：第 1 项（Provider / Router Chain 独立保存）+ 第 2 项（模型选择移入对话框 + Harness 移至设置页 + 记忆模型）。实施计划见 `docs/execution-plans/2026-12-18-v1.4.0-router-save-and-model-picker.md`。2026-12-21 已完成实现、验证与版本发布准备（版本号 1.4.0、发布说明就绪），待推送与打标签。
- 第 3 项（思考强度选择）：v1.4.0 不做，继续暂缓；将来启动前先做 codex-acp 字段与 Router 透传的可行性探针，并确定模型能力声明来源。

## 进度记录

- 2026-12-17：建立本排期文档，记录三项暂缓功能的设计方向与待确认点。
- 2026-12-18：确认 v1.4.0 范围为第 1、2 项，第 3 项不做；第 2 项确认旧会话模型失效时静默切换为第一个可用模型、不保留不可用展示、切换不显示提示。已建立 v1.4.0 实施计划。
- 2026-12-18：v1.4.0 步骤 1-7 完成并验证（Rust 全量测试 456 库单测 + 集成测试通过、clippy/fmt 无告警；前端 `lint` / `test` 174 / `check:design` / `format:check` / `build` 通过）；第 1、2 项标记完成，第 3 项继续暂缓。
- 2026-12-21：v1.4.0 版本与发布准备完成（版本号 1.4.0、`docs/releases/v1.4.0.md`、README 更新），代码已合入 `main`，待推送与打标签。
