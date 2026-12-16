# 实施计划：M5 · Codex 接入 + 打包 + 发布 v1.0.0

- 状态：已完成（本地打包半程与 Codex driver 真机验收均通过；CI 半程由 runbook T5/T6 完成，dry run 47872186749 全绿；发布收尾见 runbook T11–T13）
- 创建日期：2026-12-02
- 最后更新：2026-12-16
- 上级计划：`docs/execution-plans/2026-12-01-agent-chat.md`（M5 展开）
- 前置：M4 已完成（TomatoAgent 为默认 harness，探测 `ok`，端到端跑通）；Router 0.2.0 可托管/附着
- 规范依据：`agent-integration.md` §4.2–§4.4、§11、§12；`agent-acp-contract.md` §9
- 收口执行清单：`docs/execution-plans/2026-12-05-v1.0.0-release-runbook.md`（本计划剩余条目按 T1–T14 排序执行）

## 目标

干净机器装完 TomatoDesk 就能聊天：Router 与 TomatoAgent 随包分发，Codex 走探测用户环境；三个入口（TomatoAgent / Codex / 自定义）在设置页可切换；安装包增量控制在 60–100MB，v1.0.0 走现有 tag → Release 流程发布。

## 背景与现状

已就位：

- Router 0.2.0：chat 入口、生命周期五件套、`/healthz` JSON、`--check` 两段式；`router/spawn.rs:103` 已有四级二进制查找（`TOMATODESK_ROUTER_BIN` → 同级 → `resources/` → PATH → 调试构建猜仓库）。
- TomatoAgent：`backend/dist/tomato-agent/`（`tomato-agent.exe` + `_internal/`），31.34 MB，onedir 形状已冻结；契约 §10 十条通过。
- 打包链：`scripts/build-installer.ps1` → `pnpm tauri build --bundles nsis` → 产物落 `%TEMP%\TomatoDesk\cargo-target\release\bundle\nsis` → 拷进 `artifacts/installers/<版本>/<短提交号>/` → 生成 `latest.json`/SHA256/manifest。
- 发布链：`release.yml` 在 `v*` tag 上跑 `ci.yml` 检查 + 校验版本一致 → windows-2025 构建 NSIS → 用 `docs/releases/<tag>.md` 当正文。

缺口：

| 缺口 | 现状 |
| ---- | ---- |
| `bundle.resources` | `tauri.conf.json` 没有这一段，安装包里没有 Router 与 TomatoAgent |
| 构建产物来源 | Release workflow 只 checkout 本仓，没有跨仓产物，直接打 tag 会产出「缺依赖」的安装包 |
| Codex | 未接入；`npx` 在 Windows 只有 `npx.cmd`，`acp::spawn` 的 `resolve_program`（M4 落地）是前提 |
| 会话目录 | `CODEX_HOME` 按会话生成；删会话与启动时各清一次（`prune_sandbox`） |
| 全局开关 | `agent.enabled` 已实现（T8，2026-12-08）：关闭后回到 v0.9.x 行为，新增表与 `router.toml` 保留 |
| 版本 | 0.9.3 |

## 范围

### 包含

- Codex 描述符、`CODEX_HOME` 投影、MCP 注入方式的 spike 与落地。
- `stage-binaries` 脚本、`bundle.resources`、运行时二进制解析实测。
- 体积、文件数、误报、卸载残留的记录与决策。
- 五类错误文案与三种引导态；`agent.enabled` 全局开关。
- 版本 1.0.0、release notes、`docs/development.md`、三条负向用例、干净机器验收。

### 不包含

- OpenCode 接入（推迟 v1.1，理由见 D-M5-6）。
- 已有会话内切换 Agent / 模型（ACP 会话是长进程，切换要重建 session 并重放历史；v1.0.0 只对新建生效）。
- 代码签名证书采购（只做扫描与记录；若必须签名，单开一个计划）。
- 自动更新之外的分发渠道（winget / scoop）。
- 写操作、工具审批 UI、能力票据。

## 技术方案与决策

### D-M5-1 Codex 走 `npx`，注入能力先在 spike 里定

- 描述符：`harness=codex`、`command="npx"`、`args=["-y","@zed-industries/codex-acp"]`、`cwd`=空沙箱、`endpoint=responses`、默认 `enabled=false`（探测通过才让用户打开）。
- `npx` 解析依赖 M4 的 `resolve_program()`：Windows 命中的是 `npx.cmd`，必须走 `cmd.exe /C`。裸写 `"npx"` 会 `program not found`，这条在 M5 第一步就要实测，不靠推断。
- `mcp_injection` 由 spike 定：
  - 若 `codex-acp` 透传 `session/new.mcpServers` → 保持 `acp`，与另两个 harness 同路径。
  - 若不透传 → 标 `config`，在 `config.toml` 写 `[mcp_servers.tomatodesk]`（`command` = 主程序绝对路径、`args=["--mcp-stdio"]`、`env.TOMATODESK_DB_PATH`）。
  - 两种都配会双份工具，模型会选错，所以必须二选一。

### D-M5-2 `CODEX_HOME` 按会话隔离

```text
%APPDATA%\com.tomatodesk.app\agent-sandbox\<provider id>\codex-home\<conversation id>\
  config.toml
  auth.json（不生成，留空；Codex 侧要求存在时由它自建）
```

`config.toml`（规范 §4.4）：

```toml
model = "<conversation.model 或网关首选>"
model_provider = "tomatodesk"
approval_policy = "never"
sandbox_mode = "read-only"
web_search = "disabled"

[model_providers.tomatodesk]
name = "TomatoRouter"
base_url = "http://127.0.0.1:<port>/v1"
wire_api = "responses"
env_key = "TOMATODESK_LLM_KEY"
requires_openai_auth = false
```

- env：`CODEX_HOME=<上面目录>`、`TOMATODESK_LLM_KEY=<router token 或占位>`。
- 目录生命周期：会话删除时连同目录删除；启动时扫一遍沙箱，把 `agent_conversations` 里没有引用的会话目录清掉（进程退出时删不掉的情况很常见，不能只靠删除动作）。实现见 `session.rs` 的 `delete_conversation` 与 `prune_sandbox`。
- 不写 `~/.codex`，也不读它：Codex Desktop 正在用，碰一下就是两个产品互相覆盖配置。

### D-M5-3 两个产物走 `bundle.resources`，路径以实测为准

```jsonc
// src-tauri/tauri.conf.json
"bundle": {
  "resources": {
    "binaries/tomato-router.exe": "tomato-router.exe",
    "binaries/tomato-agent/": "tomato-agent/"
  }
}
```

- 源目录 `src-tauri/binaries/` 由 `scripts/stage-binaries.ps1` 生成，`.gitignore` 忽略；**不入库**。
- **目录必须写 `"binaries/tomato-agent/": "tomato-agent/"`**。换成 `"binaries/tomato-agent/**/*": "tomato-agent/"` 会拍平：`_internal/` 消失，82 个文件塌成 79 个（`cacert.pem`、`py.typed`、`LICENSE` 同名覆盖），exe 仍能启动但一跑工具就崩。2026-12-02 已实测两种写法，只有前者保留结构。
- 运行时查找顺序统一封装（Router 已有，TomatoAgent 照抄）：
  1. 环境变量覆盖（`TOMATODESK_ROUTER_BIN` / `TOMATODESK_TOMATO_AGENT_BIN`）
  2. 主程序同级 `<name>`
  3. 主程序同级 `resources\<name>`（dev 构建与某些安装布局）
  4. PATH
  5. 调试构建猜兄弟仓库产物
- **实测结论（2026-12-02）**：Windows 上资源目录就是 exe 所在目录，安装后布局为 `TomatoDesk.exe` / `tomato-router.exe` / `tomato-agent\tomato-agent.exe` / `tomato-agent\_internal\...`。主程序同级的第 2 条就能命中，`resources\` 那条留着做兜底。

### D-M5-4 产物来源：先在 CI 里跨仓构建，不通则退「预构建产物 Release」

`release.yml` 目前只 checkout 本仓，直接打 tag 会产出没有 Router/TomatoAgent 的安装包。两条路：

| 方案 | 做法 | 代价 |
| ---- | ---- | ---- |
| **A（默认）** | release job 增加两步：checkout Tomato-Router 与 TomatoAgent → 各自构建（`cargo build --release`；`uv sync --locked` + PyInstaller）→ `stage-binaries` | 需要跨仓读权限（私有仓需 PAT）；release 时长 +10 分钟；TomatoAgent 需要固定 Python 3.12 |
| B（退路） | 手工把两仓产物发成一个固定 tag 的 Release assets，`release.yml` 下载 | 依赖手工步骤，但 CI 简单、可复现 |

先做 A；若权限或时长不可接受，切 B 并把 tag 命名规则（`bundled-deps-v1`）写进文档。无论哪条，`stage-binaries.ps1` 都是唯一入口，本地与 CI 共用。

### D-M5-5 体积预期与误报处理

- 原始增量：Router 9.6MB + TomatoAgent 31.34MB ≈ 41MB；NSIS 压缩后预计 +25–35MB，仍在「60–100MB 增量」的上界内。
- onedir 文件数数百：安装与首启变慢，且未签名时误报概率高于单文件。
- 误报处理顺序：先多引擎扫描定位 → 能靠签名解决就补签名 → 不能则记录并接受，**不改打包方式**（改回单文件会把启动时间推高，且 `_internal/` 是 PyInstaller 的既定形状）。

### D-M5-6 v1.0.0 只发 Codex 与 TomatoAgent，OpenCode 推迟 v1.1

- 理由：Codex 与 TomatoAgent 都经 Desk 托管的 Router 出网，模型池只有一份真源。OpenCode 有两套模型体系——它自带的模型，以及用户用 ccswitch 切到中转站的那套——硬接进来会让「模型下拉」出现两个真源，选错时表现为「有模型但打不通」。
- 技术依据：Router 的 `/v1/chat/completions` 与 `/v1/responses` 在 `gateway::execute` 前已统一，客户端调哪个入口与 provider 的 `wire_api` 无关，所以两个 harness 共用一份 `/v1/models` 即可，**模型列表不按 Agent 拆分**。
- 约束（写进发布说明）：`wire_api = chat` / `messages` 的 provider 只发出流式事件，非流式请求必须落在 `wire_api = responses` 的上游（`gateway.rs:138-155`）。Codex 与 TomatoAgent 都是流式，v1.0.0 不受影响。
- 兼容：`HarnessKind::Opencode` 保留在枚举里（旧库可读），设置页的 harness 选项不列它，播种也不写。

## 实施步骤

### M5.1 Codex 接入

1. [x] **S5 spike**：`npx.cmd -y @zed-industries/codex-acp` 起得来；记录 `initialize` 返回的能力位；`session/new` 带 `mcpServers` 后让 Agent 列工具，判断是否透传；对比 `CODEX_HOME` 指向临时目录与默认目录时是否读同一份配置。结论回写 `agent-integration.md` §4.2 与 §8 的「待验证」两行。
    - 2026-12-03 结论：能起来（首次约 49s，含 npx 下载）；`mcpServers` **透传有效**（探针 MCP server 被真实拉起），保持 `mcp_injection: "acp"`；`CODEX_HOME` **被尊重**（临时目录生成了 sqlite / installation_id / memories，`~/.codex` 未写入）；`session/prompt` 只发一个 `POST /v1/responses`，`Authorization: Bearer tomatodesk-local`，`model` 取自 `config.toml`。
    - 两条新发现：① 能力位里**没有** `sessionCapabilities.systemPrompt`，现有「不发 systemPrompt」的分支正确；② `session/new` 返回 `models.availableModels`，混着 Codex 内置的 `gpt-5.5/*`，将来做会话内切模型时要过滤。详见 `agent-integration.md` 的「已验证」小节。
2. [x] `drivers/codex.rs`：`config.toml` 投影 + `CODEX_HOME` 目录生成 + 两个 env；`wire_api="responses"`；model 回退顺序与 TomatoAgent 一致。
    - 2026-12-03：`plan()` 增加 `session_dir` 入参（探测传 `probe`，会话传会话 id），配置按会话隔离；`session.rs` 在 spawn 前真正落盘 `LaunchContext.files`（此前只生成不写，Codex 会退回读 `~/.codex`）。
3. [x] 内置 `codex` 描述符（`ensure_builtin_provider` 里加第二条），设置页可启用/探测。
    - 2026-12-03：`command` 由 `resolve_program("npx")` 解析（Windows 命中 `npx.cmd`），`enabled` 随 npx 是否存在；`args` 留空让 driver 用默认 `-y @zed-industries/codex-acp`。与计划里「`enabled=false`」的差异：下拉里要能看见 Codex，禁用会让它凭空消失；探测失败会在设置页显示原因。
4. [x] 会话目录清理：删会话时删 `codex-home/<conversation>`；启动时扫孤儿。
    - 2026-12-03：删会话走 `AgentRuntime::delete_conversation`（先杀进程、再删库、最后删目录，顺序反了 Windows 上会撞句柄占用）；启动时 `prune_sandbox` 按库里的引用清孤儿。
    - 与计划的差异：判定条件用「库里有引用」而不是「超过 7 天且无引用」。引用关系是强判断，留 7 天只会让垃圾多躺一周；描述符被删时连它的 `probe` 一起清（那里的 sqlite 同样是垃圾）。
    - 安全边界：一级目录只用 `remove_dir`（空才删），不递归；目录名过 `safe_component`，`..` / 分隔符 / 盘符一律拒绝；符号链接不跟随，只删链接本身。
    - 新增 `delete_agent_conversation` 命令与左栏删除入口（确认弹层），删当前会话后自动切到下一条。
5. [ ] 若 spike 判定不透传 `mcpServers`：`mcp_injection=config` 分支写进 `config.toml`，并加「不要两边都配」的用例（配置注入时 `session/new` 不重复带 `mcpServers`）。
6. [ ] 切换矩阵手工验收：TomatoAgent / Codex 各跑一轮提问、一次取消、一次关网关。

### M5.2 打包

7. [x] `scripts/stage-binaries.ps1`：参数化源路径，缺产物直接失败并打印「先构建 Tomato-Router / TomatoAgent」；拷贝后打印两边的版本（`tomato-agent.exe version`、`tomato-router.exe --version`）与 SHA256。
8. [x] `tauri.conf.json` 加 `bundle.resources`；`.gitignore` 加 `/src-tauri/binaries/`；`build-installer.ps1` 在 `pnpm tauri build` 之前调用 stage。
9. [ ] Release workflow 按 D-M5-4 方案 A 改造：跨仓 checkout → 构建 → stage → 构建 NSIS。`stage` 失败要让 job 明确失败，不能产出缺依赖的安装包。
10. [x] 运行时解析实测：装完检查 `tomato-router.exe` 与 `tomato-agent\` 的实际落点；`resolve_binary` / `resolve_harness_binary` 全部命中；dev 构建仍走兄弟仓库产物，不需要 stage。
    - 2026-12-02 打包落点已实测（见 D-M5-3）；`resolve_harness_binary` 属 M4，待 M4 落地后回来勾这一条。
    - 2026-12-08 收口（runbook T7）：隔离目录装包后布局与 onedir 形状正确、两个产物版本对、清空 `TOMATODESK_*` 后两个 resolve 都命中安装目录、网关落在 8787。**「dev 走兄弟仓库」这条判据被实测推翻**：`pnpm tauri:dev` 会把 `bundle.resources` 拷进 `target/debug`，dev 用的是那份拷贝（可能很旧），所以 stage 或空占位仍是必须的。同一次实测抓到 `service` 改名导致打包版网关不可用（已修）。详见 runbook T7 结果与 `docs/development-logs/2026-12-08.md`。
11. [x] 体积与文件数记录：安装包大小、`tomato-agent` 目录文件数、首启时间、Router 首启时间。写进 `docs/development.md`。
    - 2026-12-02：Router 9.19 MB、agent 30.48 MB / 82 文件、安装包 30.81 MB（0.1.0 为 3.5 MB，增量约 27 MB）。首启时间待干净机器验收时补。
12. [ ] 多引擎扫描（Defender + VirusTotal 手工上传），记录误报与处理结论。
13. [ ] 卸载检查：`%APPDATA%\com.tomatodesk.app` 残留（db、`router/`、`agent-sandbox/`）；确认没有写到 `~/.codex`。

### M5.3 体验与文案

14. [x] 首字延迟测量：`initialize` + `session/new` + 首个 `agent_message_chunk` 三段耗时，三个 harness 各 5 次中位；记录到 `docs/development.md`。
    - 2026-12-08（runbook T9）：`tests/first_token_latency.rs` 分开计时四段，表在 `docs/development.md`「首字延迟」。TomatoAgent 三段合计 12.66s（其中 `initialize` 1.37s、首块 11.25s）、Codex 9.54s（`initialize` 6.89s、首块 2.59s）、假 Agent 基准 0.04s；同窗口网关直连中位 2.6–3.0s。两个结论改变了这张表的读法：① 首个分片由上游 TTFT 决定（同日实测 2.9–11.6s 漂移），不能当回归基线；② TomatoAgent 在 `session/prompt` 之后有 8–18 秒静默期才发模型请求，是首字的主要来源，归因待 TomatoAgent 仓。Codex 冷启动（173MB 下载、约 11 分钟）单独标注。附带的长回复滚动检查通过（3111 字，p95 帧间隔 7.7–8.0ms）。
15. [ ] 五类错误文案（规范 §12）：harness 未装 / 网关未启动 / 上游不可达 / 超时 / 已取消。与 M4 的错误码映射合并成一张表，放在 `ProviderBanner` + 消息态里。
16. [x] 三种引导态：无 harness、网关未配、上游未配。对话页给出「下一步去哪」的按钮，不在空态里放一段说明书。
    - 2026-12-03：对话页顶栏收敛为「Agent 下拉 + 模型下拉 + 新对话」，网关徽标只在需要动手时出现（未启动 / 需升级 / 需令牌 / 端口被占 / 上游熔断）；版本、端口、模型数、`desktopNeedsConfig` 全部收进设置页。模型下拉在网关离线时回落到 `router.toml` 的模型键。两个选择器都标注「只影响新建会话」（D-A：模型切换只对新建生效，空闲会话改模型留到 v1.1）。

### M5.4 发布

17. [x] `agent.enabled` 全局开关：`app_settings` 键 + 设置页开关 + 启动短路（关闭时不播种描述符、不探测、对话页显示「已关闭」）。表与 Router 配置保留不删。
    - 2026-12-08：落地为 `domain/agent/enabled.rs`（缺键按开启，只认显式 `false`/`0`/`off`/`no`）+ `AgentRuntime` 的内存标志。关闭时拦三处：启动跳过播种、`probe` 只读回不 spawn、新建与发送返回 `agent_disabled`；打开时顺手补描述符。设置页新增「对话 Agent」一节（切换即落库），对话页出横幅并禁用输入。隔离安装 + CDP 实测三态通过，详见 runbook T8 结果。
18. [x] 三条负向用例跨仓跑：杀 harness 进程 / 关 Router / 改错上游密钥。三条都要可读错误，且工作站其他功能正常。
    - 2026-12-07：三条均通过（dev 实例 + CDP 驱动），文案表 20 个 code 各自一句、无重复。顺带修掉两处：5xx 文案补「或密钥」、网关徽章不再渲染英文枚举。详见 runbook T4 结果。
19. [x] 版本 0.9.3 → 1.0.0：`package.json` 与 `src-tauri/tauri.conf.json` 同步。
    - 2026-12-09：实际改四处——`package.json`、`src-tauri/tauri.conf.json`、`src-tauri/Cargo.toml`、`src-tauri/Cargo.lock`。后两处是 CI 的 `cargo * --locked` 闸要求的，只改前两处会让 checks job 报「lock file needs to be updated」。`cargo metadata --locked` 已验证一致。
20. [x] `docs/releases/v1.0.0.md`：新增能力、三个 harness 的取舍、体积变化、已知限制（无写操作、OpenCode 未接入、Codex 依赖 npx）。
    - 2026-12-09：按 `v0.9.3.md` 的结构写：主要变化（对话页 / 十个只读工具 / 两个 harness / 网关托管 / 错误文案与总开关）、升级须知（迁移到 0015、体积、未签名、外部实例、默认开启）、已知限制（八条）、安装。Release workflow 从 `docs/releases/<tag>.md` 取正文，空文件会直接失败。
21. [x] `docs/development.md` 补「打包与 stage」一节：产物来源、`stage-binaries` 用法、`resource_dir` 实测结论、CI 跨仓步骤。
    - 2026-12-09：已在 T5/T7/T10 中写完，无需另加一节。「随包分发的 Router 与 TomatoAgent」覆盖产物来源与 `stage-binaries` 用法，「产物落点（2026-12-02 实测）」是 `resource_dir` 结论，「跨仓构建」与「演练 Release workflow」覆盖 CI 步骤与 dry run。
22. [ ] 干净机器验收：新 Windows 用户或另一台机器装 1.0.0 → 录 provider → 分段测试 → 探测 harness → 提问出结果；再从 0.9.3 走自动更新升到 1.0.0，验证 updater 链路。
    - 拆成两段执行：干净机首装用本地 1.0.0 包（tag 前即可做，顺带复验空库首启不再弹伪造备份提示）；`0.9.3 → 1.0.0` 的自动更新必须有已发布的 Release 与 `latest.json`，只能排在 tag 之后。
23. [ ] 打 tag `v1.0.0`，走 Release workflow；核对 Release 产物大小、`latest.json` 版本、签名文件一致。
    - 顺序修正：tag 必须打在已合并进 `main` 的提交上（`docs/git-conventions.md` 要求 main 线性且标签与版本一致），所以先合并再打 tag，不是打完再合并。
24. [ ] 上级计划 M5 勾选、跨仓完成标准 7 条逐条回执、开发日志。

## 涉及文件与模块

- `src-tauri/src/infrastructure/agent/drivers/{mod,codex}.rs`：Codex 投影、目录生成与清理。
- `src-tauri/src/infrastructure/agent/router/spawn.rs`：抽成通用 `resolve_binary(name, env_override)` 供两边复用。
- `src-tauri/src/application/agent/session.rs`：内置描述符第二条、会话目录清理、引导态判定。
- `src-tauri/src/application/agent/settings.rs`：`agent.enabled` 读写。
- `src-tauri/src/lib.rs`：`agent.enabled=false` 时的启动短路。
- `src-tauri/src/commands/agent.rs`、`dto.rs`：开关命令、`stage` 后的版本查询（可选）。
- `src-tauri/tauri.conf.json`：`bundle.resources`、版本号。
- `src-tauri/binaries/`：stage 产物，gitignore。
- `scripts/stage-binaries.ps1`（新）、`scripts/build-installer.ps1`、`.github/workflows/release.yml`。
- `src/features/agent/ProviderBanner.tsx`、`src/features/settings/{HarnessSection,SettingsPage}.tsx`、`src/lib/api.ts`：错误文案与引导态。
- `package.json`、`docs/releases/v1.0.0.md`、`docs/development.md`、上级计划、本文件、开发日志。

## 验证方式

| 项 | 命令 / 步骤 | 预期 |
| -- | ----------- | ---- |
| Codex spike | `npx.cmd -y @zed-industries/codex-acp` + 手工喂帧 | 起得来、`initialize` 正常、`mcpServers` 是否透传有明确结论 |
| Codex 会话 | 设置页启用 → 新建会话提问 | 出字；工具时间线有调用（或按 `config` 注入后同样有） |
| `CODEX_HOME` | 会话期间检查目录 | 只写会话目录，`~/.codex` 的 mtime 不变 |
| stage | `./scripts/stage-binaries.ps1` | 两产物就位，打印版本与 SHA256；缺产物时失败并给提示 |
| resources | `./scripts/build-installer.ps1` 后检查安装目录 | `tomato-router.exe` 与 `tomato-agent\` 在实测落点，应用启动可用 |
| 干净机器 | 新环境安装 → 聊天 | 不需要装 Python / 手工装 Router |
| 升级 | 0.9.3 → 1.0.0 自动更新 | 提示、下载、重启安装、版本变更 |
| 负向 ×3 | 杀 harness / 关 Router / 错密钥 | 三条可读错误，其他功能正常 |
| 回归 | `cargo test --features fixtures`、`clippy -D warnings`、`pnpm lint/test/build` | 全绿 |
| 发布校验 | tag 后 Release job | 版本一致、`latest.json` 与 `.sig` 指向正确 |

## 风险与回滚

- **Release 缺跨仓权限**：方案 A 失败则切 B（预构建产物 Release），并把 tag 命名与下载地址写进文档；不要手工上传安装包绕过 workflow（会破坏 `latest.json` 校验）。
- **`npx` 首次下载**：首次启用 Codex 需要网络，`session/new` 30s 预算可能不够（npm 下载 + 冷启动）。对策：`session/new` 超时文案区分「正在首次下载」，并在设置页探测阶段先触发一次下载。若仍不稳，考虑探测阶段预跑 `npx --version` 预热缓存。
- **`codex-acp` 不尊重 `CODEX_HOME`**：会与 Codex Desktop 抢 `~/.codex`。对策：spike 先验；不尊重则把 Codex 标为「实验性」并默认禁用，v1.0.0 只保留 TomatoAgent 一条主力路径。
- **onedir 体积/误报**：超预期或大面积误报时，先补签名；不改回单文件（启动时间与体积都更差）。
- **二进制不入库**：干净 clone 直接 build 会失败。对策：`build-installer.ps1` 在 stage 失败时打印「先构建两个仓库」，CI 走方案 A；开发构建不依赖 stage（走兄弟仓库）。
- **`agent.enabled=false` 的语义**：关闭后旧会话仍可读、但发不出消息；界面要写清「历史保留，发送停止」，不要表现成数据丢失。
- **回滚**：1.0.0 出问题发 1.0.1 修补，不移动 tag；`agent.enabled=false` 可让 1.0.0 行为退回 0.9.x（表格与 Router 配置保留）。

## 完成标准

- [ ] 干净机器装完即可聊天，无需装 Python、无需手工装 Router。（T12a 干净机首装无执行记录）
- [x] TomatoAgent 探测 `ok` 且为默认；Codex 可启用、可出字；两者切换不需要重启应用。
- [x] 接入 Codex 未改 `domain` / `application` 的分层（只加 `drivers/codex.rs` 与描述符）。
- [ ] 关掉 Desk 后 Codex Desktop 仍可用；`~/.codex` 未被写入。（Desk 退出即断网关，Codex Desktop 需自起外部 Router 实例，未满足）
- [ ] 安装包增量在 60–100MB 内，体积/文件数/首启时间有记录。（实测安装包 30.81 MB，依赖 Router 9.19 MB + Agent 30.48 MB，与 60–100 MB 口径不一致，未勾选）
- [x] 三条负向用例与五类错误文案都有可读结果。（runbook T4，2026-12-07）
- [ ] 0.9.3 → 1.0.0 自动更新链路验证通过。（T12b 未执行）
- [x] 版本、tag、release notes、`docs/development.md`、上级计划与代码一致。

## 进度记录

- 2026-12-02 15:40：计划创建。核对 `release.yml` 只 checkout 本仓、`tauri.conf.json` 无 `bundle.resources`，确认直接打 tag 会产出缺依赖的安装包，因此把「产物来源」单列为 D-M5-4 并给出 A/B 两条路。Codex 前置依赖 M4 的 `.cmd` 解析；`CODEX_HOME` 定为按会话隔离且不碰 `~/.codex`。
- 2026-12-02 16:31：**本地打包半程落地**（M5.2 的 7、8、11）。新增 `scripts/stage-binaries.ps1`（参数 → env → 兄弟仓库默认路径三级解析，缺产物直接失败，打印版本/体积/SHA256 并写 `staged.json`）；`tauri.conf.json` 加 `bundle.resources`；`.gitignore` 加 `/src-tauri/binaries/` 与 `/vendor/`；`build-installer.ps1` 在 `pnpm tauri build` 前调 stage。实测两次完整 NSIS 打包：
  - 第一次用 `binaries/tomato-agent/**/*` 当 key，产物被拍平：`tomato-agent/` 下只剩 79 个文件、没有 `_internal/`，3 个同名文件（`cacert.pem` / `py.typed` / `LICENSE`）互相覆盖。结论：目录必须写 `"dir/": "目标/"`。
  - 第二次改正后 82 个文件与源目录逐一相同，`tomato-agent.exe version` 在打包目录里返回 `0.4.0`（exit 0），证明 `_internal` 可用。
  - 落点：资源目录即 exe 同级，安装后为 `TomatoDesk.exe` / `tomato-router.exe` / `tomato-agent\`。体积：Router 9.19 MB、agent 30.48 MB、安装包 30.81 MB（0.1.0 为 3.5 MB）。
  - `git status` 确认暂存目录未污染工作树（`build-installer.ps1` 的 dirty 检查不会被触发）。
  - 下一步：CI 半程（步骤 9）——跨仓 checkout + 构建 + stage，用 `TOMATODESK_ROUTER_SRC` / `TOMATODESK_AGENT_SRC` 指向 `vendor/`。
