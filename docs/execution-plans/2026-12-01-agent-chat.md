# 实施计划：v1.0.0 Agent 接入（跨仓）

- 状态：M0 / M1 / M3 完成；M2 端到端由 TomatoAgent 与 Codex 跑通（OpenCode 推迟 v1.1）；M4 / M5 由 v1.0.0 runbook 的 T1–T11 收口，v1.0.0 已发布（2026-12-09）。仍缺证据：干净机首装（T12a）与 0.9.3 → 1.0.0 自动更新（T12b）
- 创建日期：2026-12-01
- 最后更新：2026-12-16
- 负责人：Desk 侧 + Router 侧 + Agent 侧（三个仓库各自推进）

## 目标

在 v1.0.0 交付「工作站内聊天 Agent」：Desk 通过 ACP 驱动 Codex / OpenCode / TomatoAgent，通过 MCP 把工作站只读数据交给它们，所有出网流量经 TomatoRouter 统一翻译与选路。

规范见 `docs/design/agent-integration.md`；Agent 侧交接契约见 `docs/design/agent-acp-contract.md`。

## 背景与现状

- Desk 当前 v0.9.x：采集、收件箱、待办、GitHub 同步、内置浏览器均已可用；无 Agent 能力。
- Router 当前形态：只暴露 `POST /v1/responses`，无 chat 入口；无单实例标识、无优雅关停、无配置重载；`AppState` 持 `Arc<Config>`，改配置必须重启进程。
- TomatoAgent 当前形态：9 月的 runtime-only 快照，无 `policies.py` / `capability_bridge.py`，需按 ACP 契约重做 CLI 形态。
- Codex Desktop 正在使用 Router 的 8787 端口，任何改造都不能打断它。

## 范围

### 包含

- Router：chat completions 入口、生命周期五件套、`/healthz` 元信息。
- Desk：ACP client、假 harness、归一化事件、四张表、流式聊天前端、MCP 数据面十个工具、Router 托管/附着、三个 harness 的描述符与配置投影。
- Agent：`tomato-agent acp` 最小实现（chat + MCP + ACP）。
- 打包：Router 随包分发；TomatoAgent 用 PyInstaller onedir；三个可执行文件统一走 `bundle.resources`。

### 不包含

工单与任务执行、写操作、能力票据、验收包、浏览器操作、PR；多 harness 并行；右侧常驻面板；语音与图片输入。

## 跨仓划分与依赖

```
M0 Router 改造 ─────┐
  (独立仓库)         ├──→ M2 端到端 ──────┐
M1 Desk 骨架 ────────┘                     │
F4 冻结 ──→ M3 数据面完整 ────────────────┼──→ M5 发布
F1 冻结 ──→ M4 TomatoAgent ───────────────┘
```

| 里程碑 | 仓库 | 依赖 | 可并行 |
| ------ | ---- | ---- | ------ |
| M0 Router 改造 | Tomato-Router | 无 | 与 M1 并行 |
| M1 Desk 骨架 | TomatoDesk | 无 | 与 M0 并行 |
| M2 端到端 | Desk + Router | M0、M1 | 否 |
| M3 数据面完整 | Desk | F4（已冻结） | 与 M4 并行 |
| M4 TomatoAgent | Tomato-Agent | F1（已冻结） | 与 M3 并行 |
| M5 Codex + 打包 + 发布 | Desk | M2、M4 | 否 |

**关键路径**：M1 → M2 → M4 → M5。M0 不在关键路径上，但 M2 依赖它，所以 M0 必须在 M1 完成前收尾。**M3 与 M4 不依赖 M2 收尾**：M3 只要 F4 冻结，M4 只要 F1 冻结。

### 契约冻结点

| 冻结 | 计划时点 | 内容 | 影响 |
| ---- | -------- | ---- | ---- |
| F1 | M1 开工前 | `agent-acp-contract.md` | Agent 侧可独立开工 |
| F2 | M1 结束 | 归一化事件表 | 前端与 driver 按此对接 |
| F3 | M0 结束 | Router 两个入口 + `/healthz` 字段 | Desk 投影与探测按此写 |
| F4 | M2 结束 | MCP 工具 schema 与截断规则 | M3 只加工具不改契约 |

**F1 与 F4 已于 2026-12-01 冻结**，F4 提前于 M2 收尾：

- F1：`docs/design/agent-acp-contract.md` v1（stdio 唯一、只读工具放行一次、工具清单十个）。
- F4：`docs/design/agent-integration.md` §6.5（十个工具、schema 约定、8 KB / 4 KB 截断、白名单、错误语义）。
- 提前冻结的理由：M2.3 的两个工具已经跑通协议形状，M3 是纯增量，不必等真实 harness 安装。
- 数据域开关只影响 `tools/list` 可见集合，不属于双端同改。

冻结后改动要走一次「双端同时改」，不接受单侧先改。

## 实施步骤

### M0 · Router 改造（Tomato-Router 仓库）

1. [ ] **chat completions 入口**
   - `src/server.rs`：注册 `POST /v1/chat/completions`，纳入鉴权层与 body limit。
   - 新增 `src/gateway/chat_ingress.rs`（或并入 `src/upstream/`）：解析 chat 请求 → 选 provider → 按上游 `wire_api` 走三条路。
   - 上游 `chat`：直接透传，只做模型映射与工具名映射（复用 `src/protocol/tools.rs` 的 `ToolRoutes`）。
   - 上游 `responses`：新增 chat→responses 请求构造（messages 数组 → `input`，`tools` 平移，`max_tokens` → `max_output_tokens`）。
   - 上游 `messages`：chat→messages 请求构造（`system` 提取、`tool_calls` 与 `tool_result` 位置映射）。
   - 响应侧：上游 SSE → chat SSE（`chat.completion.chunk`，`choices[0].delta.content`、`delta.tool_calls`、`finish_reason`、末帧 `data: [DONE]`）。
   - **首事件判定要改**：`gateway.rs` 现在等 Responses 的 `response.created`；chat 的首帧是带 `role` 的 delta，判定条件要按入口类型分支，否则降级逻辑失效。
2. [ ] **生命周期五件套**
   - `src/state.rs`：`Arc<Config>` 改为可替换（引入 `arc-swap`，`AppState` 用 `ArcSwap` 持有），为 reload 铺路。
   - `src/server.rs`：加 `POST /admin/shutdown`（受鉴权保护，触发 graceful shutdown，等在途流结束或 5s 超时）、`POST /admin/reload`（重读配置文件，重建 `AppState`，失败则保留旧状态并返回错误）。
   - `src/main.rs`：解析 `--parent-pid <pid>`，起一个 2s 间隔的父进程存活检查，父进程消失即优雅退出。仅在该参数存在时启用。
   - `src/config.rs` + `src/main.rs`：端口被占时先探测 `/healthz`；是 Router 则打印「已有实例运行于 :8787（pid 1234）」并以退出码 `3` 退出，不是 Router 才报端口冲突。
3. [ ] **`/healthz` 元信息**
   - 返回 JSON：`version`、`features: ["responses","chat"]`、`pid`、`instance_id`（启动时生成）、`uptime_seconds`。
   - 保持向后兼容：老客户端若按纯文本解析会失败，所以同时保留 `/readyz` 的简单语义，`/healthz` 直接升级为 JSON（Desk 是唯一消费者，Desktop 不读它）。
4. [ ] **测试**
   - `tests/`：三条上游路径的 chat SSE 翻译单测（mock 上游，断言帧序列与 `finish_reason`）。
   - 手工：`curl` 分别打 `/v1/responses` 与 `/v1/chat/completions`，确认 Codex Desktop 仍正常。

### M1 · Desk 骨架（TomatoDesk 仓库）

> 细化到可执行粒度见 `docs/execution-plans/2026-12-01-agent-m1-skeleton.md`；本节只保留出口判据。

5. [x] **ACP client**（`infrastructure/agent/acp/`）
   - 帧编解码：一行一个 JSON，stdout 只读协议帧，stderr 转发到日志。
   - 请求 id 管理 + 超时（`initialize` 10s、`session/new` 30s、`session/prompt` 无上限但受用户取消约束）。
   - 通知分发：`session/update` 映射为归一化事件。
   - 能力协商：`fs.readTextFile=false`、`fs.writeTextFile=false`、`terminal=false`。
6. [x] **假 harness**（`src-tauri/tests/fixtures/fake_acp_agent`）
   - 一个最小 Rust bin：按字吐 `agent_message_chunk`，支持 `session/cancel`，支持「吐到一半退出」用于测崩溃。
   - 它的作用是让前端与状态机不依赖真实 harness 就能跑通。
7. [x] **归一化事件 + 合帧**（`application/agent/stream.rs`）
   - 16ms 合帧，合并 `text.delta` 与 `reasoning.delta`。
   - Tauri event 单通道广播，前端按会话 id 过滤。
8. [x] **四张表**（`src-tauri/migrations/0012_agent.sql`）
   - `agent_providers` / `agent_conversations` / `agent_messages` / `agent_message_parts`，字段见规范 §8。
   - 索引：`agent_messages(conversation_id, seq)`、`agent_conversations(last_message_at)`。
9. [x] **前端骨架**（`src/features/agent/`）
   - `ChatPage` + 第七个导航项；`agentStore` 用 `useSyncExternalStore`。
   - `MarkdownStream`：分块解析 + 已闭合块 memo + 尾部 80ms 防抖。
   - `Composer`：Enter 发送 / Shift+Enter 换行 / Esc 取消。
10. [x] **崩溃恢复**
    - 发送时以 `streaming` 落库；启动时扫描并改 `interrupted`。

### M2 · 端到端（Desk + Router）

> 细化到可执行粒度见 `docs/execution-plans/2026-12-01-agent-m2-end-to-end.md`（含 F3 回执与四处更正）；本节保留出口判据。

11. [ ] **Router 托管/附着**（`infrastructure/agent/router/`）
    - 启动时探测配置端口（默认 8787）→ `GET /healthz` → 判断是 Router 且 `features` 含 `chat`。
    - 附着：记录 `instance_id` 与 `pid`，只读 `/v1/models`、`/admin/status`；UI 标「外部实例」。
    - 托管：生成 `router.toml` → spawn（带 `--parent-pid`）→ 注入上游密钥到子进程环境 → 等 `/readyz`。
    - 退出时**不关停**托管实例（理由见规范 §5.2）。
12. [ ] **`router.toml` 投影 + 表单**
    - Desk 侧数据结构 → TOML：`[[providers]]`（`id`/`base_url`/`wire_api`/`api_key_env`/并发/熔断）+ `[providers.models]` + `[[routes]]`。
    - 密钥只写环境变量名，值在 spawn 时注入。
    - 表单覆盖三组：provider（含密钥录入）、模型映射增删行、路由优先级链上下排序。
    - **保存闸**：生成临时 TOML → `tomato-router.exe --config <tmp> --check` → 通过才落盘 → 无活跃流时 `POST /admin/reload`；任一步失败回滚文件并展示 Router 的原始报错。
    - 逃生口：「打开原始文件」；检测到文件被外部修改就切成只读展示，不覆盖。
13. [ ] **OpenCode 描述符与投影**
    - `command = "opencode"`、`args = ["acp"]`、`cwd` = 空沙箱目录。
    - 生成 `OPENCODE_CONFIG`：`providers.tomatodesk`（`settings.baseURL` 指向 Router 的 chat 入口、`env:["TOMATODESK_LLM_KEY"]`）+ 顶层 `model` + `policies` deny 编辑与 shell。
14. [ ] **MCP 数据面 + 两个工具**
    - `infrastructure/agent/mcp/`：stdio MCP server，作为主程序的 `--mcp-stdio` 子命令运行（规范 §6.1 / D18）。
    - 先实现 `workstation_overview` 与 `search_workstation`（复用 FTS5）。
    - `session/new` 带 `mcpServers`（stdio：主程序绝对路径 + `args:["--mcp-stdio"]`）。

### M3 · 数据面完整（Desk）

> 开工条件：F4 已冻结（`agent-integration.md` §6.5），不需要等 M2 的真实 harness。
> 细化计划：`docs/execution-plans/2026-12-01-agent-m3-data-plane.md`。

15. [x] 补齐其余八个工具（共十个）：`list_captures` / `get_capture` / `list_tasks` / `list_inbox` / `get_inbox_message` / `list_repos` / `get_thread` / `get_recent_activity`。
    - 同步把 `acp/process.rs` 的 `READ_ONLY_TOOLS` 改为从 `mcp::tools::specs()` 派生，不再手写两个。
16. [x] 按冻结规则补齐新工具的字段白名单、单次 ≤8KB 与正文 ≤4KB 截断、`truncated` 提示（形状已在 M2.3 定死，M3 不改协议）。
17. [x] 会话开始注入快照（≤800 token，模板带版本号）；先协商 `sessionCapabilities.systemPrompt`，不支持则拼首条用户消息。
18. [x] 设置页「Agent」一节：数据域开关（邮件正文默认开）、harness 探测状态、Router 模式与端口。
    - 数据域开关的存储已定：迁移 `0013` 的 `app_settings` 单键 JSON（见细化计划 D-M3-1）；开关只影响 `tools/list` 可见集合与调用结果。
    - Router 模式与端口在「Agent 网关」一节已有徽标，数据面一节不再重复，避免同一个数字在相邻两节各出现一次。

> 补充（2026-12-02）：M3 收口。验收由 `src-tauri/tests/mcp_stdio.rs` 真起 `tomatodesk --mcp-stdio` 子进程完成：十个工具的名称与顺序、逐个调用、关域隐藏与拒绝、运行中改开关即时生效、邮件正文开关两态、白名单哨兵、库缺失不崩。数据面因此可以在不接真实 harness 的情况下独立验收，M4 只需按同一份清单对接。

### M4 · TomatoAgent（Tomato-Agent 仓库）

> 开工条件：F1 已冻结（`agent-acp-contract.md` v1）。MCP 只走 stdio；验收第 4 条在 M3 落地前后各跑一次。
> Desk 侧细化计划：`docs/execution-plans/2026-12-02-agent-m4-tomatoagent.md`（第 22 条展开，含三处硬缺口与六个决策）。

19. [x] 按 `agent-acp-contract.md` 实现 `tomato-agent acp`：`acp/server.py`、`acp/mapping.py`、`engine/loop.py`、`mcp/client.py`、`prompt/system.py`、`llm/openai_compat.py`。
20. [x] 环境变量只接 Router 地址与本地 token；`WIRE_API` 恒 `chat`，不实现 responses 客户端。
21. [x] 跑完契约里的 10 条验收清单。
22. [ ] Desk 侧把默认 harness 切到 TomatoAgent，验证「换 harness 未改 `domain` / `application`」。

> 补充（2026-12-02）：19–21 已由 Agent 侧交付，证据见 `TomatoAgent/docs/acceptance/2026-12-02-M4.5打包与M4.6验收复验.md`：onedir 产物 31.34 MB、契约 §10 十条 12/12（第 4 条用 Desk 真实 `--mcp-stdio`，十工具）、连续 20 轮 20/20 `end_turn` 且无 MCP 残留、握手中位约 1.0s。第 22 条在 Desk 侧，被三处缺口挡住：`acp::spawn` 无 env 参数、`Provider` 无启动上下文、没有描述符写入口（`lib.rs:155` 仍无条件写 `fake` 描述符）。同一处会连带探测恒 `Failed`，因为 `probe_one` 与 `ensure_session` 共用 `spawn`。

### M5 · Codex + 打包 + 发布（Desk）

> 细化计划：`docs/execution-plans/2026-12-02-agent-m5-codex-packaging.md`。

23. [ ] `codex-acp` 接入：`npx -y @zed-industries/codex-acp`，首次启动提示「需要下载」。
24. [ ] `CODEX_HOME` 投影：`config.toml` 见规范 §4.4；每会话一个目录，删会话时一并清理。
25. [ ] spike 结论落地：`mcpServers` 是否透传、是否尊重 `CODEX_HOME`，按结果切换 `mcp_injection`。
26. [ ] 打包（两个可执行文件统一走 `bundle.resources`，**不用 `externalBin`**）
    - `tomato-router.exe`：单文件，进 resources。
    - `tomato-agent`：PyInstaller onedir（exe + `_internal/`）整目录进 resources；Tauri 的 sidecar 只接受单文件，onedir 必须用 resources + `resource_dir()` 拼绝对路径。
    - MCP server 不单独打包：它是主程序的 `--mcp-stdio` 子命令（D18），`mcpServers.command` 直接指向主程序。
    - spawn 一律用绝对路径，因为要控制 cwd、环境变量与 `--parent-pid`。
27. [ ] 体积与误报：记录安装包增量（预期 60–100MB）；对 onedir 产物做一次多引擎扫描，误报补签名而不是改打包方式。
28. [ ] 性能与文案：首字延迟、长回复滚动、五类错误文案（harness 未装 / 网关未启动 / 上游不可达 / 超时 / 已取消）。
29. [ ] 文档与 release notes：`docs/releases/`、`docs/development.md` 补打包说明。

> 补充（2026-12-02）：核对 `release.yml` 与 `tauri.conf.json` 后确认两个新缺口——安装包没有 `bundle.resources`，且 Release workflow 只 checkout 本仓。直接打 tag 会产出「没有 Router 与 TomatoAgent」的安装包。细化计划把「产物来源」单列为 D-M5-4：优先在 CI 跨仓构建，权限或时长不可接受时退到「预构建产物 Release + 固定 tag 下载」。两者的唯一入口都是 `scripts/stage-binaries.ps1`。

## 涉及文件与模块

### TomatoDesk

- `src-tauri/migrations/0012_agent.sql`：四张表
- `src-tauri/src/domain/agent/`：`provider.rs`、`conversation.rs`、`message.rs`、`part.rs`、`event.rs`
- `src-tauri/src/application/agent/`：`session.rs`、`stream.rs`、`context.rs`、`probe.rs`
- `src-tauri/src/infrastructure/agent/`：`acp/`、`drivers/`、`mcp/`、`process/`、`router/`
- `src-tauri/src/commands/agent.rs`：会话 CRUD、发送、取消、重试、探测、设置
- `src-tauri/src/lib.rs`：注册命令与启动时探测
- `src/features/agent/`：`ChatPage`、`MessageList`、`MessageItem`、`MarkdownStream`、`Composer`、`ProviderBanner`、`ToolTimeline`、`useAgentStream`、`agentStore`
- `src/features/settings/`：`RouterConfigForm`（provider / 模型映射 / 路由三组）、`HarnessSection`（探测状态）
- `src/app/navigation.ts`、`src/app/AppShell.tsx`：第七个导航项
- `src-tauri/tauri.conf.json`：`bundle.resources` 声明 Router、TomatoAgent onedir 目录（不用 `externalBin`）

### Tomato-Router

- `src/server.rs`：新路由（chat 入口、`/admin/shutdown`、`/admin/reload`）、`/healthz` JSON
- `src/state.rs`：`Arc<Config>` → `ArcSwap`
- `src/gateway/chat_ingress.rs`：chat 请求入口与首事件判定
- `src/upstream/`：chat 响应的 SSE 反向翻译
- `src/protocol/chat.rs`：chat→responses / chat→messages 请求构造
- `src/main.rs`：`--parent-pid`、退出码 3、启动探测
- `src/config.rs`：端口占用分类

### Tomato-Agent

- `backend/app/acp/`：`server.py`、`mapping.py`
- `backend/app/engine/loop.py`
- `backend/app/mcp/client.py`
- `backend/app/prompt/system.py`
- `backend/app/llm/openai_compat.py`：复用 `compatible_client`

## 验证方式

| 里程碑 | 命令 / 步骤 | 预期 |
| ------ | ----------- | ---- |
| M0 | `cargo test`、`cargo clippy --all-targets -- -D warnings` | 全绿 |
| M0 | `curl -N` 打 `/v1/chat/completions` | 收到 `chat.completion.chunk` 流并以 `[DONE]` 结束 |
| M0 | 重复启动第二个实例 | 退出码 3，stderr 有「已有实例」 |
| M0 | Codex Desktop 正常对话 | 未被打断 |
| M1 | `cargo test`（含假 harness 集成测试） | 流式、取消、崩溃三场景通过 |
| M1 | 前端手工 | 假 harness 出字不卡顿；重启后无幽灵消息 |
| M2 | 手工提问「我最近收了什么」 | 给出真实条目并指到具体 id |
| M2 | 表单里填一个非法 `base_url` 或空 provider | 被 `--check` 拦下，展示 Router 原始报错，原配置未被覆盖 |
| M2 | 关掉 Desk 后再开 Codex Desktop | Desktop 仍可用（托管实例未被带走） |
| M3 | 连续使用一周 | 不需要手动贴数据给 Agent |
| M4 | 契约 10 条清单 | 全过 |
| M5 | 干净机器安装 | 装完即可聊天；缺 Codex/OpenCode 只影响对应 harness |

跨仓联调固定跑三条负向用例：杀掉 harness 进程、关掉 Router、把上游密钥改错。三条都必须给出可读错误，且不影响工作站其他功能。

## 风险与回滚

| 风险 | 回滚方式 |
| ---- | -------- |
| Router chat 入口影响现有 Responses 路径 | 入口独立路由与独立模块；出问题先摘掉 `/v1/chat/completions` 路由，Desktop 不受影响 |
| `AppState` 改造引入并发问题 | 保留旧 `Arc<Config>` 路径，用 feature flag 切换；reload 失败保留旧状态 |
| 托管模式误杀 Desktop 实例 | 启动时强制探测 `instance_id`；无法确认归属时不接管，只报错 |
| 配置投影字段随 harness 版本失效 | 每个 harness 独立投影模块；失效报「配置不兼容」，可单独回退该 harness |
| ACP 契约变动影响 Agent 侧 | 契约按版本号冻结；变动走双端同改，单侧不先行 |
| 打包后体积与杀软误报 | Router 进包先做签名评估；误报则回落「探测用户自装」 |

全局开关：`agent.enabled = false` 时回到 v0.9.x 行为，新增表保留不删。

## 完成标准

- [ ] 三个 harness 可在设置页切换，切换不需要重启应用。（TomatoAgent 与 Codex 两条已支持；OpenCode 推迟到 v1.1）
- [x] 接入 Codex 时未改动 `domain` / `application` 以外的代码（抽象成立的判据）。
- [ ] 关掉 Desk 后 Codex Desktop 仍可用；关掉 Router 后工作站其他功能仍可用。（关 Router 后工作站可用已由 T4 验证；Desk 退出即断网关，Codex Desktop 需自起外部 Router 实例，未满足）
- [ ] 干净机器装完即可聊天，无需手动装 Router 与 Python。（T12a 干净机首装无执行记录）
- [x] 表单保存必须过 `--check`，非法配置不会写进 `router.toml`。（v1.0.1 起保存改为 Rust 侧校验，不再起 `--check` 子进程；非法配置仍不会写入）
- [x] 三条负向用例（杀 harness、关 Router、错密钥）都给出可读错误。（runbook T4，2026-12-07）
- [x] 规范、契约、执行计划与开发日志状态一致。

## 进度记录

- 2026-12-01：计划创建，尚未开工。关联开发日志 `docs/development-logs/2026-12-01.md`。
- 2026-12-01：M0（Router 改造）已在 Router 仓库另行开工，不占用本仓进度；M1 细化计划已产出（`2026-12-01-agent-m1-skeleton.md`）。
- 2026-12-01 16:35：**M1 完成**。ACP client、假 harness、归一化事件 + 16ms 合帧、迁移 0012 四表、第七个视图「对话」与流式渲染全部落地；后端 196 单测 + 7 集成测试、`clippy -D warnings`、前端 75 单测与构建全绿。偏差与验证明细见 `2026-12-01-agent-m1-skeleton.md` 的「实施记录」。下一步：M2 把假 agent 换成 `opencode acp`，前端与 `domain`/`application` 预期零改动。
- 2026-12-01 16:50：**M0 完成**（Router 0.2.0，chat 入口 + 生命周期五件套 + `--check` 契约化，63 单测 + 16 集成）。Desk 侧完成 F3 回执：用 release 二进制实测 `/healthz`、`/readyz`、`/v1/models`、`/admin/status`、`--check` 两段式与 chat 帧序列，全部可照写；发现一处缺口——`/healthz` 不含 `require_auth`，附着到开了鉴权的实例会「网关活着但界面说不可用」，Desk 改用 `/v1/models` 的 401 探测，不改 Router 契约。M2 细化计划已产出（`2026-12-01-agent-m2-end-to-end.md`），并更正跨仓计划四处与代码不符的表述：Desk 没有 loopback bridge（建议 MCP 改 stdio 优先）、`create_conversation` 写死 `fake`、`session/prompt` 缺首块/块间超时、`request_permission` 恒拒绝可能挡掉 MCP 工具。
- 2026-12-01 17:15：**M2.2 主体完成**。`infrastructure/agent/router/` 落地探测（`service` → `features` → `/v1/models` 三段判定，401 判「需令牌」）、`router.toml` 投影、`--check --structure-only --check-json` 保存闸、托管拉起与 stderr 诊断；命令层加 `get_agent_router_status`，对话页工具栏显示网关徽标。MCP 传输定为 stdio（规范 §6.1 / D18），托管实例不绑父进程（§5.2 / D19）。后端 217 单测 + 12 集成（含 5 条跑真实 Router 进程）、clippy 与前端 81 单测全绿。剩余：附着模式 `/admin/status` 读取与模式标注、随机端口回退、启动时托管决策。
- 2026-12-01 18:10：**Step 0 契约冻结完成**。F1（`agent-acp-contract.md` v1）与 F4（规范 §6.5）提前冻结：MCP 只走 stdio、权限改为只读工具 `allow_once`、工具清单统一为十个并逐项列出；F4 冻结 schema 约定、8KB/4KB 截断、白名单、错误语义与增量变更规则。跨仓依赖改为 M3 只依赖 F4、M4 只依赖 F1，不再等 M2 收尾；M3/M4 步骤补上 `READ_ONLY_TOOLS` 派生、快照能力位协商与数据域开关存储待定项。M2 计划补记两个代码缺口（spawn 无 env 注入、描述符无写入入口），留待 M2.4。验证：仅文档与注释，未跑构建。

- 2026-12-01 18:29：**M3 细化计划产出**（`2026-12-01-agent-m3-data-plane.md`）。确定数据域开关存 `0013 app_settings` 单键 JSON（MCP 子进程只读同库即可读到）、八个工具的入参与白名单、`tools/list`/`tools/call` 按域过滤、`READ_ONLY_TOOLS` 从 `specs()` 派生、快照六段与字符/字节双上限、`tools.rs` 先拆后补；并定下六处风险与回滚。M3 未开工。
- 2026-12-02 15:40：**M4 / M5 细化计划产出**。M4（`2026-12-02-agent-m4-tomatoagent.md`）只做 Desk 侧第 22 条：核对代码确认三处硬缺口（`acp::spawn` 无 env、`Provider` 无启动上下文、无描述符写入口且 `lib.rs:155` 仍无条件写 `fake`），定下「env 入库但拒密钥 / 驱动层唯一组装点 / 网关三件套取值顺序 / 探测与会话共用上下文 / spawn 补 `.cmd` 解析 / 内置描述符只补不覆盖」六个决策，OpenCode 推迟 v1.1。M5（`2026-12-02-agent-m5-codex-packaging.md`）覆盖 Codex 接入、`CODEX_HOME` 按会话隔离、`bundle.resources` + `stage-binaries`、体积与误报、五类错误文案、`agent.enabled` 与 1.0.0 发布；并指出 Release workflow 只 checkout 本仓，直接打 tag 会产出缺依赖的安装包。Agent 侧 19–21 按验收文档回执勾选。
