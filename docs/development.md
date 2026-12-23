# 开发与构建

本文档记录 TomatoDesk 的开发环境、常用命令、安装包构建、CI 与发布流程。项目背景与功能介绍见 `README.md`。

## 环境要求

- Node.js 与 pnpm（`package.json` 的 `packageManager` 指定 pnpm 11.3.0）。
- Rust stable MSVC 工具链。
- Windows 开发还需要 WebView2 和 Visual Studio C++ Build Tools。

### 本机工具链（当前开发机）

- 开发前先检测当前环境是 Windows 原生还是 WSL2 Ubuntu；若为 WSL，可通过 `/mnt/c/Windows/System32/WindowsPowerShell/v1.0/powershell.exe` 调用 Windows PowerShell。
- WSL 内的 Linux Rust 工具链位于 `/home/abeltomato/.cargo/bin`，当前 `cargo` 为 1.99.0。
- Windows 端 Rust 工具链位于 `C:\Users\AbelTomato\.cargo\bin`，当前 `cargo` / `rustc` 为 1.99.1，活动 toolchain 为 `stable-x86_64-pc-windows-msvc`。
- Windows 目标的 Rust 检查和构建必须使用 Windows Cargo，优先调用 `scripts/windows-cargo.ps1`，不要用 WSL Cargo 代替 Windows MSVC 工具链；从 WSL 调用时用 `wslpath -w` 转换仓库路径，见「从 WSL 调用 Windows Cargo」。

## 常用命令

```bash
pnpm install
pnpm dev
pnpm build
pnpm lint
pnpm test
pnpm check:design
pnpm tauri dev
pnpm tauri:dev
```

- `pnpm tauri:dev` 是常规开发入口：在 `tauri dev` 基础上叠加 `src-tauri/tauri.dev.conf.json`（`productName` / `identifier` 换成开发专用），因此本机可以同时运行已安装的生产版与开发版。直接 `pnpm tauri dev` 会退回共享数据目录、共享热键，只适合临时调试。
- **别在带进程注入的 shell 里跑 GUI**：从 WorkBuddy（或其他会向子进程注入 DLL 的工具）的集成终端启动 Tauri 时，注入的 `tsbx.dll` 会被代码完整性拦在 `msedgewebview2.exe` 里，Chromium 渲染进程起不来，表现为「窗口和 WebView2 外壳都出现，但用户 `setup` 不执行、数据库不迁移、stderr 无报错」。用系统终端、Explorer 双击或 VS Code 集成终端启动即可。排查时可用 `Microsoft-Windows-CodeIntegrity/Operational` 事件 3033 确认，而不是去重装 WebView2 运行时。
- `pnpm check:design`：扫描 `src/`，检查旧色板 token、硬编码白色文字、彩色填充底，以及 `backdrop-blur` 是否只出现在浮层组件。规范见 `docs/design/design-language.md`。
- `pnpm test`：运行 Vitest 单测，覆盖 Markdown 协议白名单、收件箱批量与撤销、Agent 会话状态与模型回退、下拉键盘逻辑等纯函数模块。
- 开发模式下可用 URL 参数单独预览界面，不需要启动 Tauri 窗口：
  - `?styleguide`：设计基座（色板、排版、组件）。
  - `?preview&view=inbox|tasks|captures|repos|search|settings`：用 `src/features/dev/fixtures.ts` 的假数据渲染页面，`&repo=<id>` 直接进仓库详情，`&thread=<id>` 直接开该仓库下的 PR / Issue 详情页，`&message=<id>` 直接定位收件箱里的某条消息。
  - `?capture`：快速收集窗口。
  - `?preview` 与 fixtures 只在 `import.meta.env.DEV` 下生效，生产构建会被摇掉。

- 邮件连接器联调可用 `src-tauri/tests/email_probe.rs`（默认 `#[ignore]`）：设置 `TOMATODESK_IMAP_HOST` / `TOMATODESK_IMAP_USER` / `TOMATODESK_IMAP_PASS` 后运行 `cargo test --manifest-path src-tauri/Cargo.toml probe_imap -- --ignored --nocapture`；不设账号时只验证 TLS 握手与服务器问候。包装脚本会吞掉裸 `--`，这条直接调 cargo。背景见 `docs/execution-plans/2026-11-26-inbox-email-connector.md`。

## 构建缓存布局

Rust 编译缓存统一放在仓库外的 `D:\AbelTomato_Files\Developer\build-cache\tomatodesk`。路径由 `scripts/setup-build-cache.ps1` 写进 `.cargo/config.toml` 的 `[build] target-dir`；该文件是本机配置，已加进 `.gitignore`，不入库（CI 上没有这个文件，走 runner 的默认目录）。

```powershell
./scripts/setup-build-cache.ps1
```

- 新克隆或换机器后先跑一次。`windows-cargo.ps1` 与 `build-installer.ps1` 会自己调用它，直接跑这两个脚本不需要单独执行。
- **为什么不放 `%TEMP%`**：那是系统存储感知的清扫区。2026-12-08 出现过 `CACHEDIR.TAG` 消失、`libsqlite3-sys` 的 `bindgen.rs` 丢失，而指纹仍判「构建脚本是最新的」，`include!` 直接失败。缓存放在会被清扫的位置，等于让它自己坏掉。
- **为什么不放 `\\wsl.localhost`**：Windows Cargo 在 UNC 路径上创建增量锁文件与原子重命名会失败，见下节。
- **所有入口都落这一个目录**：裸 `cargo`、`pnpm tauri:dev`、两个包装脚本、自动化任务。不要为并行构建另设 `CARGO_TARGET_DIR` —— cargo 对同一 target 加独占锁，第二个进程会打印 `Blocking waiting for file lock` 并排队，等几十秒远小于一次冷编。
- 单一目录带来一个摩擦：dev 实例运行中执行 `cargo build` 会撞「exe 被占用」（Windows 不能覆盖运行中的 exe）。`cargo test` / `clippy` / `check` 不产出同名 exe，`tauri build` 走 `release/`，都不受影响。
- `[profile.dev]` 只保留行号级调试信息（`debug = "line-tables-only"`），依赖不带调试信息（`[profile.dev.package."*"] debug = false`）。断点与 panic 回溯仍有文件名与行号，但悬停看不到变量值。这是 `debug = true` 下单个 `.pdb` 到 250 MB 的直接原因。
- 查看与回收：

```powershell
./scripts/clean-build-cache.ps1          # 只读：列出各目录体积
./scripts/clean-build-cache.ps1 -Purge   # 清遗留目录（src-tauri\target、%TEMP%\TomatoDesk\cargo-*、artifacts\cargo-target）
./scripts/clean-build-cache.ps1 -Reset   # 清主缓存，下次全量重编
```

## Agent 联调与假 harness

M1 的 ACP 链路不依赖真实 harness：`src-tauri/src/bin/fake_acp_agent.rs` 是一个只吐协议帧的假 agent，由 `fixtures` feature 门控，**发布构建不带它**。

```bash
cd src-tauri
# 单测 + 集成测试（帧编解码、请求路由、合帧、迁移、流式/取消/崩溃）
cargo test --features fixtures
# 只编假 agent，供 `pnpm tauri:dev` 里的对话页探测
cargo build --features fixtures --bin fake-acp-agent
```

- 集成测试用 `env!("CARGO_BIN_EXE_fake-acp-agent")` 定位可执行文件，覆盖正常流式、取消、中途崩溃（`--crash-at`）、1MB stderr 压力、探测、重启恢复六个场景。
- 手工联调时假 agent 与 `tomatodesk.exe` 同目录（调试构建产物），`probe_agent_providers` 会优先读环境变量 `TOMATODESK_FAKE_ACP`，其次找同目录的同名文件。
- 假 agent 的开关都是参数优先、环境变量兜底：`--delay-ms`、`--crash-at`、`--stderr-bytes`，对应 `FAKE_ACP_DELAY_MS` / `FAKE_ACP_CRASH_AT` / `FAKE_ACP_STDERR_BYTES`。
- 没有 harness 时应用照常可用：对话页显示引导态，采集、收件箱、待办不受影响。

## Agent 出网：Router 探测与托管

`src-tauri/src/infrastructure/agent/router/` 负责三件事：探测 8787 上是什么、把表单投影成 `router.toml`、按需拉起 Router。开发期注意：

```bash
cd src-tauri
# 探测 + 托管 + --check 闸的集成测试（依赖真实 tomato-router，缺失则跳过）
cargo test --features fixtures --test router_gateway
```

- 可执行文件查找顺序：`TOMATODESK_ROUTER_BIN` → 主程序同级目录（含 `resources/`）→ `PATH` → 调试构建下的同级仓库产物 `../Tomato-Router/target/release/`。所以本地开发不必设环境变量。
- 探测端口默认 8787；开发时用 `TOMATODESK_ROUTER_PORT` 改到 18787，避免碰到 Codex Desktop 正在用的实例。
- 探测与就绪轮询的 HTTP 客户端一律 `no_proxy()`：reqwest 默认读 `HTTP_PROXY`，本机装了代理工具时会把发往 127.0.0.1 的请求也丢给代理，表现为「网关活着但探测超时」。
- 托管模式传 `--parent-pid <Desk 的 pid>`：Desk 退出或崩溃时 Router 自己收掉（v1.0.2 起）。v1.0.0/1.0.1 故意不传，为的是 Desk 关掉后 Codex Desktop 仍能用 8787；代价是升级时安装包覆盖不了正在跑的 `tomato-router.exe`，1.0.1 的自动更新就卡在「无法打开要写入的文件」。要共用网关的用户自己起一个外部实例，Desk 探测到会附着，不抢也不杀（规范 §5.3 / D19）。
- 上游密钥只进子进程环境：`router.toml` 里写 `api_key_env` 的变量名，值在 Credential Manager（键名 `router-key:<provider id>`）。变量名由 Desk 按 id 派生（`TOMATO_UPSTREAM_<ID>`），设置页不让人填；手工写的名字原样保留。密钥随保存一起写入，改 id 时凭据自动迁移，删 provider 时凭据一并清理。

工程进度和验证记录见 `docs/execution-plans/` 与 `docs/development-logs/`。

## 本地接 TomatoAgent（harness 投影）

应用启动时会补一条 `tomato-agent` 描述符（`ensure_builtin_provider`）：**只在缺失时写**，用户改过的命令与开关不会被升级冲掉。可执行文件按下面的顺序找，全找不到也照样写，但 `enabled=false`、探测记 `missing`，界面上会明确写「未找到可执行文件」。

1. `TOMATODESK_TOMATO_AGENT_BIN`
2. 主程序同级 `tomato-agent/tomato-agent.exe`（打包后的落点）
3. 主程序同级 `resources/tomato-agent/tomato-agent.exe`
4. 调试构建猜 `../TomatoAgent/backend/dist/tomato-agent/tomato-agent.exe`
5. `PATH` 上的 `tomato-agent`

启动上下文由 `infrastructure/agent/drivers/` 组装，**这是全仓唯一按 harness 分支的地方**。`application` 层不出现 `match harness`，否则「换 harness 不改上层」这个前提就破了。TomatoAgent 的四个变量：

| 变量                      | 取值                                                                           |
| ------------------------- | ------------------------------------------------------------------------------ |
| `TOMATODESK_LLM_BASE_URL` | `http://127.0.0.1:<当前端口>/v1`，端口取网关**当前**端口（可能已退到随机端口） |
| `TOMATODESK_LLM_API_KEY`  | Credential Manager 的 `router-token`；缺失时用占位 `tomatodesk-local`          |
| `TOMATODESK_LLM_MODEL`    | 会话选的模型 → 否则 `/v1/models` 的第一个                                      |
| `TOMATODESK_LLM_WIRE_API` | 恒为 `chat`，不进库                                                            |

网关不 Ready 时**不 spawn**，直接报「网关未就绪」——起一个必然 401 的进程只会让用户以为「模型没响应」。

手工验证真实产物（不经过 UI，也不发 prompt）：

```powershell
$env:TOMATODESK_TOMATO_AGENT_BIN = "D:\...\TomatoAgent\backend\dist\tomato-agent\tomato-agent.exe"
cd src-tauri
cargo test --features fixtures --test tomato_agent_handshake -- --ignored --nocapture
```

这条用例走完整的 `drivers::plan` → `acp::spawn` → `initialize`，断言握手到的是 `tomato-agent`、协议版本 1、并且声明了 `sessionCapabilities.systemPrompt`（快照因此能随 `session/new` 发）。缺 `TOMATODESK_LLM_MODEL` 时产物退出码 2 并在 stderr 打印 `missing config: TOMATODESK_LLM_MODEL`，探测失败会把最后 5 行 stderr 一起带出来。

## 首字延迟

新会话的第一句话要等多久，拆成四段看：进程启动、`initialize`、`session/new`，然后才是等上游出第一个字。前两段是 Desk 的账，最后一段是上游的账，混在一起看不出该优化谁。

```powershell
$env:TOMATODESK_TOMATO_AGENT_BIN = "D:\...\TomatoAgent\backend\dist\tomato-agent\tomato-agent.exe"
cd src-tauri
cargo test --test first_token_latency -- --ignored --nocapture
```

2026-12-08 本机（Windows 11，上游 `gpt-6.1-sol`，npx 缓存已命中）各跑 5 次取中位，单位毫秒：

| harness          | 进程启动 | `initialize` | `session/new` | 首个正文分片 | 三段合计 | 含启动 |
| ---------------- | -------- | ------------ | ------------- | ------------ | -------- | ------ |
| TomatoAgent      | 65       | 1365         | 1             | 11254        | 12656    | 12709  |
| Codex            | 24       | 6892         | 110           | 2588         | 9537     | 9558   |
| 假 Agent（基准） | 40       | 40           | 0             | 1            | 42       | 82     |

同一时段绕过 harness、直连网关的对照（`/v1/responses` 与 `/v1/chat/completions` 各 5 次）：中位 2.6–3.0 秒，区间 2.5–5.0 秒。

这张表的五个读法：

1. **`initialize` 才是 Desk 能控的那一段。** TomatoAgent 的 1.4 秒是 PyInstaller onedir 冷起；Codex 的 6.9 秒几乎全花在 `npx` 拉起 node 上——`进程启动` 只用了 24ms，是因为 `npx.cmd` 立刻返回，真正的启动发生在 `initialize` 里。想缩短首字，先看这一列。
2. **`session/new` 近乎免费**（1–110ms）。它不含 MCP 注入：真实会话要多一次 stdio 握手，而测试进程注入不进去（`current_exe()` 是测试二进制，不是 `tomatodesk.exe`）。所以真实值会比表里略高。
3. **「首个正文分片」不能当回归基线。** 它由上游 TTFT 决定，同一天不同时段能差一个数量级——本机实测网关直连的中位在 2.9 秒到 11.6 秒之间漂。表里 TomatoAgent 11.3 秒、Codex 2.6 秒的差**不是**「Codex 快四倍」，原因见第 4 条。
4. **TomatoAgent 在发请求之前有一段静默期。** 直连它的 ACP 逐行追踪显示：`session/prompt` 之后 8–18 秒内既没有任何输出，也没有发出模型请求，然后才 `POST /v1/chat/completions`。这段与上游无关（同窗口网关直连只要 2.6 秒），也与 Desk 无关（Desk 只负责把 prompt 写进 stdin）。归因要看 TomatoAgent 仓，v1.0 先记录。
5. **Codex 会先吐一条提示。** `Model metadata for \`gpt-6.1-sol\` not found, using fallback`是以`agent_message_chunk` 发出来的，用户看到的第一个字是它。测量按前缀把它排除，否则 Codex 会被量成「4ms 出字」——那一轮其实还在等上游。

**Codex 冷启动单独说明。** 上表是 npx 缓存已命中的热态。全新机器上第一次 `npx -y @zed-industries/codex-acp` 要下载约 173MB，2026-12-07 实测约 11 分钟，期间没有任何输出。所以「装了 Codex，第一句话等了十一分钟」不是启动慢，是下载；探测据此单独给出 `not_installed`，文案与「起不来」分开。

测量脚本的坑记一笔：只调 `AcpProcess::kill()` 不够。Windows 上它只杀直接子进程，Codex 是 `npx.cmd → cmd.exe → node.exe`，`cmd.exe` 死了 `node.exe` 还握着管道，读侧任务等不到 EOF，测试跑完不退出。用例里用 `taskkill /F /T /PID` 按整棵树收尸，pid 取自 `AcpProcess::pid()`。

## 首启计时与安装体积

装完之后「双击多久能看见界面」只能量打包版。两个坑先说：

1. **必须经资源管理器启动。** 从工具沙箱里 `Start-Process` 拉起的打包版没有 WebView2 渲染进程，界面白屏、也不建库，量出来的时间是假的。用 `explorer.exe <某个 .cmd>` 起，才是用户的双击路径。
2. **`t0` 取进程 `StartTime`**，不要用脚本开始时间。拿 `Get-Process tomatodesk | Sort-Object StartTime -Descending` 过滤安装目录，再用 CDP 轮询 `http://127.0.0.1:<port>/json/list`，`Runtime.evaluate` 读到 `readyState === 'complete'` 且正文超过 20 字才算界面可读（主窗和随手记面板是两个 page target，任一个到即可）。

启动脚本用环境变量指路，不要动生产 profile：

```bat
set WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS=--remote-debugging-port=9232
set WEBVIEW2_USER_DATA_FOLDER=%TEMP%\tomatodesk-probe-profile
start "" "<安装目录>\tomatodesk.exe"
```

2026-12-09 实测（0.9.3 打包版、热缓存、全新 WebView2 profile）：界面可读 **1.67–1.75 秒**，三个数落在 1.7 秒附近，浮动比 CDP 判据本身还小。

体积口径：安装包看 `bundle\nsis\*.exe`；装后总量与 `tomato-agent/` 文件数用 `Get-ChildItem -Recurse -File | Measure-Object Length -Sum`。0.9.3 基线是安装包 28.60 MiB、装后 87 文件 65.01 MiB、其中 `tomato-agent/` 84 文件 32.84 MiB。

## 历史链接回填脚本

早期版本把整条 URL 当标题，列表里一批链接记录长得一样。`src-tauri/src/bin/backfill_capture_labels.rs` 用当前 `link_label` 规则重算缺失的标题与摘要，与应用内的即时保存、后台补全共用同一套命名。先退出 TomatoDesk，再按需运行（注意 `--features maintenance`，见下条）：

```bash
# 预览：只打印将要发生的变化，不写库、不联网
cargo run --manifest-path src-tauri/Cargo.toml --features maintenance --bin backfill_capture_labels

# 开发版数据目录（com.tomatodesk.app.dev）
cargo run --manifest-path src-tauri/Cargo.toml --features maintenance --bin backfill_capture_labels -- --dev

# 确认后写库：先用 VACUUM INTO 备份到库文件旁的 backup/
cargo run --manifest-path src-tauri/Cargo.toml --features maintenance --bin backfill_capture_labels -- --apply

# 额外联网抓页面标题与描述，来源记为 http_meta；抓不到时退回 URL 推导并记为 url
cargo run --manifest-path src-tauri/Cargo.toml --features maintenance --bin backfill_capture_labels -- --apply --fetch

# 重写同来源的记录（例如把历史 url 来源的 7 条重新处理一次）
cargo run --manifest-path src-tauri/Cargo.toml --features maintenance --bin backfill_capture_labels -- --apply --fetch --force
```

- 这个 bin 挂在 `maintenance` feature 后面（`Cargo.toml` 的 `required-features`）。原因：`src/bin/` 下的每个 bin 都会被建成独立可执行文件，Tauri 打包时还会把它当 sidecar 塞进安装包——实测多带一个 4.86 MB、用户用不到的裸 exe，也扩大了杀软误报面。发布构建不带这个 feature，所以安装包里没有它。跑它的单测要显式加 feature：`cargo test --features maintenance --bin backfill_capture_labels`。

- `--db <path>` 显式指定库文件；缺省按 `APPDATA` + identifier 找默认数据目录，路径不存在时直接报错，不会新建空库。
- `--source <url|http_meta>` 指定写入标签的来源，缺省在 `--fetch` 时为 `http_meta`、否则为 `url`；`--source http_meta` 必须配合 `--fetch`。
- `--force` 才允许重写同来源的记录；默认只升级更高来源或补缺失字段。
- 标签按来源单向升级（`webview > site_api > http_meta > clipboard > url`），`manual`（用户改过标题）永不被覆盖。同来源且不缺字段时默认只补空着的一侧，标题或摘要已有内容就原样保留。
- 只写 `title` / `summary` / `label_source`，不动 `note` / `body` / `archived_at` / `created_at` / `updated_at`，因此列表顺序不变；`captures_fts` 由 `AFTER UPDATE` 触发器自动同步。
- 脚本没有 Tauri 运行时，开不了内嵌浏览器，因此产不出 `webview` 来源：需要登录会话的站点请在随手记详情里点「用浏览器抓取」。
- 库文件被占用时最多等 5 秒（`Database` 的 `busy_timeout`），仍失败说明应用还在写，退出应用后重跑。

## 构建 Windows 安装包

在 Windows PowerShell 中运行：

```powershell
./scripts/build-installer.ps1
```

脚本使用 Windows MSVC Cargo，并将安装包、签名文件（`*.exe.sig`）、`latest.json`、SHA-256 校验文件和构建清单写入 `artifacts/installers/<版本>/<短提交号>/`。`artifacts/` 为本地构建产物，不纳入版本控制。

打包需要 updater 签名密钥：优先读取环境变量 `TAURI_SIGNING_PRIVATE_KEY`，未设置时回退到 `~/.tauri/tomatodesk.key`；两者都不存在时脚本直接失败，避免产出无法自动更新的安装包。

### 随包分发的 Router 与 TomatoAgent

安装包里带两个兄弟仓库的产物：`tomato-router.exe` 与整个 `tomato-agent/` 目录（PyInstaller onedir，含 `_internal/`）。它们**不入库**，由 `scripts/stage-binaries.ps1` 暂存到 `src-tauri/binaries/`，再由 `tauri.conf.json` 的 `bundle.resources` 打进安装包。`build-installer.ps1` 会在 `pnpm tauri build` 之前自动调用它，所以正常流程不需要单独执行。

单独暂存（想先看看产物版本与体积时）：

```powershell
./scripts/stage-binaries.ps1
```

源路径解析顺序：参数（`-RouterSource` / `-AgentSource`）→ 环境变量（`TOMATODESK_ROUTER_SRC` / `TOMATODESK_AGENT_SRC`）→ 兄弟仓库默认位置（`../TomatoRouter/target/release/tomato_router.exe`，找不到再试旧的 `tomato-router.exe`；`../TomatoAgent/backend/dist/tomato-agent`）。CI 里用环境变量指向 `vendor/` 下的 checkout。产物缺失时脚本直接失败，并提示先构建哪个仓库。

Router 的 Cargo 包名在 2026-12-02 改成 `tomato_router`，构建产物随之变成 `tomato_router.exe`；安装包内的文件名仍固定为 `tomato-router.exe`（`resolve_binary`、`bundle.resources` 和 Codex 配置都按这个名字找），由 `stage-binaries.ps1` 在暂存时改名。

暂存后会打印两边版本、体积与 Router 的 SHA-256，并写 `src-tauri/binaries/staged.json` 供打包后核对。

构建两个产物本身（与 workflow 用同一组命令，本地跑通即等价于 CI 的构建步骤）：

```powershell
cd ../TomatoRouter && cargo build --release --locked
cd ../TomatoAgent/backend
uv python install 3.12
uv sync --locked --group build --python 3.12 --python-preference managed
uv run --python-preference managed pyinstaller --clean --noconfirm tomato-agent.spec
```

Agent 必须用 **64 位** Python 3.12 构建。机器上同时装了 `Python312-32` 时，`uv sync --python 3.12` 可能挑到 32 位解释器，`tiktoken` 就会去编译 `i686-pc-windows-msvc` 目标并因该 target 未安装而失败（报错落在 tiktoken 上，看着像 Rust 环境问题）。`uv python install 3.12` 装一份 managed 64 位并固定 `--python-preference managed` 可以避免。

`resources` 的写法有一个坑：**目录必须用 `"dir/": "目标/"` 才会保留子目录结构**。写成 `"dir/**/*": "目标/"` 会把所有文件拍平到目标目录一层——onedir 的 `_internal/` 会被抹掉，同名文件还会互相覆盖（`cacert.pem`、`py.typed`、`LICENSE` 这类）。拍平后 `tomato-agent.exe version` 仍可能启动，但缺 `_internal` 里的运行时会话一跑工具就崩，且现象不像打包问题。判断方法很简单：打包后看 `tomato-agent/` 下是不是只有 `tomato-agent.exe` 和 `_internal/` 两项。

产物落点（2026-12-02 实测，Windows NSIS，Tauri 2.12）：`bundle.resources` 的目标路径相对资源目录，而 Windows 上资源目录就是 exe 所在目录。所以安装后是：

```text
<安装目录>\TomatoDesk.exe
<安装目录>\tomato-router.exe
<安装目录>\tomato-agent\tomato-agent.exe
<安装目录>\tomato-agent\_internal\...
```

打包目录里（`D:\AbelTomato_Files\Developer\build-cache\tomatodesk\release\`）也是同一套布局，可以直接 `.\tomato-agent\tomato-agent.exe version` 验证产物可用。体积参考（2026-12-09 复测）：Router 9.19 MiB + agent 32.84 MiB（84 个文件），装后整目录 87 文件 / 65.01 MiB，NSIS 安装包 28.60 MiB。

### 安装 / 卸载钩子（`src-tauri/windows/hooks.nsh`）

网关进程（`tomato-router.exe`）在升级与卸载时都会被占用：升级要覆盖它、卸载要删掉它，两个动作都会因为文件锁失败。`bundle.windows.nsis.installerHooks` 把 `windows/hooks.nsh` 同时挂到 `NSIS_HOOK_PREINSTALL` 与 `NSIS_HOOK_PREUNINSTALL`，两处都先收进程再动文件：

1. Restart Manager 关停占用 `$INSTDIR\tomato-router.exe` 与 `$INSTDIR\tomato-agent\tomato-agent.exe` 的进程（系统能力，不用装 NSIS 插件）。
2. 它靠 `WM_CLOSE`，对无窗口的控制台进程不一定生效，所以按「`Path` 落在 `$INSTDIR` 下」兜底强杀一次——**判据是路径不是进程名**，另一个安装目录里的同名 router 不会被误伤（已实测）。
3. `Sleep 600` 等句柄释放，再让模板的 `File` / `Delete` 正常执行。

两处共用同一段逻辑，但函数要写两份：卸载段只能 `Call un.*`，直接共用一个 `Function` 会被判成 `Call must be used with function names starting with "un."`。函数体放在 `!macro STOP_BUNDLED_PROCESSES` 里，`StopBundledProcesses` 与 `un.StopBundledProcesses` 各插一次。

调用方式必须是 `!insertmacro RestartManager_ShutdownFile`。标准 NSIS 库会用 ``!define X `!insertmacro ...` `` 给 `${}` 简写，`RestartManager.nsh` 没有这一层，写 `${RestartManager_ShutdownFile}` 会报 `Invalid command`。改完钩子先单独跑一遍 `makensis`：`%LOCALAPPDATA%\tauri\NSIS\makensis.exe /INPUTCHARSET UTF8 <release>\nsis\x64\installer.nsi`。

## CI 与 GitHub Release

GitHub Actions 在针对 `main` 的 Pull Request 和推送时运行 Windows 检查：前端 lint/build、Rust 格式检查、测试、check 和 Clippy。

发布版本时，先确保 `package.json` 与 `src-tauri/tauri.conf.json` 的版本一致，再推送匹配的版本标签：

```powershell
git tag v0.1.0
git push origin v0.1.0
```

Release workflow 会再次运行检查，验证标签与应用版本一致，在 Windows runner 上构建 NSIS 安装包，并发布安装程序、SHA-256 校验文件、签名文件和 `latest.json`。Release 正文取自 `docs/releases/<标签>.md`。当前安装包未进行代码签名。

### 跨仓构建（Router 与 TomatoAgent）

安装包里的两个依赖由 workflow 在 runner 上从源码构建，不接受手工上传的产物（手工上传会让 `latest.json` 与实际打包内容脱钩）：

1. `git clone --depth 1 --branch <ref>` 把两仓取到 `vendor/tomato-router` 与 `vendor/tomato-agent`，并把实际 commit 写入 `vendor/dependency-refs.txt` 便于事后复现。
2. Router 用 `cargo build --release --locked`（产物是 `target/release/tomato_router.exe`，包名用下划线）；Agent 在 `backend/` 下用 `uv python install 3.12`、`uv sync --locked --group build --python 3.12 --python-preference managed` 加 `uv run --python-preference managed pyinstaller --clean --noconfirm tomato-agent.spec`。Agent 必须是 64 位 3.12 的 onedir 产物，缺 `_internal/` 会直接失败。
3. `TOMATODESK_ROUTER_SRC` / `TOMATODESK_AGENT_SRC` 指向 vendor 产物，`build-installer.ps1` 内部调 `stage-binaries.ps1` 完成暂存。
4. 打包后用 `staged.json` 交叉校验：两侧版本必须与 vendor 源码里声明的版本一致，Router 的 SHA-256 必须与暂存文件实测一致，Agent 文件数过少视为 onedir 不完整。

ref 固定在工作流顶部的 `TOMATO_ROUTER_REF` / `TOMATO_AGENT_REF`（当前 Router `tomatodesk-v1.0.0`、Agent `tomatodesk-v2.0.0`）。依赖升级流程：先在对应仓库提交、打同名 tag 并推送，再改这两个变量。不要写分支名——分支会让同一个 TomatoDesk 标签在重跑时打进不同的依赖代码。

两仓都是公开仓库，runner 用匿名 HTTPS 克隆即可，不需要额外凭据；若转为私有，需要改用 deploy key 或 PAT 并存成 secret。

### 演练 Release workflow（dry run）

打 tag 之前先手动跑一次，不要拿正式发布当作第一次执行：

```powershell
gh workflow run release.yml --ref <分支或提交> -f dry_run=true
gh run watch                       # 或到 Actions 页面看
```

dry run 跑完整的构建与全部校验（含 `Verify release files` 与 `Verify staged dependencies`），只跳过「Verify tag matches application version」和「Publish GitHub Release」；产物留在 runner 上，不影响 Releases。`dry_run` 默认就是 `true`，tag 触发的运行则完全忽略这个输入，不会被误关成空跑。

一次全绿的标志：`checks` 与 `Build and publish Windows release` 两个 job 都通过，`Verify staged dependencies` 打印两仓版本、Agent 文件数与体积，最后一屏 `Report dry run` 列出所用的 `TomatoRouter` / `TomatoAgent` commit。

`checks` job 会在编译前放两个空占位（`src-tauri/binaries/tomato-router.exe` 与 `tomato-agent/`），因为 `tauri.conf.json` 的 `bundle.resources` 要求这两个路径存在，而它们被 `.gitignore` 排除。因此某台机器上 `resolve_binary` 找到的可能是 0 字节占位——判定已改为「非空文件才算可用」，依赖 Router 的测试会跳过而不是报 `os error 193`。

## 自动更新与签名

应用按后台常驻进程定位：启动 60 秒后检查一次更新，此后每 4 小时检查一次，节奏由 Rust 侧（`src-tauri/src/application/updater.rs`）发出 `update-check-due` 事件驱动，不依赖 WebView 定时器，主窗口隐藏时也会照常触发。发现新版本后：主窗口可见时显示右下角非阻塞卡片，隐藏时改发 Windows 系统通知，同时留一个右下角小胶囊；同一版本只提醒一次。下载与重启安装仍由用户确认，安装程序以 NSIS `passive` 模式运行，结束后自动重新启动应用。托盘菜单「检查更新」始终可用，是通知失败时的兜底。

开发构建不注册 updater 插件，前端也不发起任何检查（手动点击会提示「开发构建不检查更新」），避免开发版把自己当成已发布版本覆盖生产安装。

### 开发 / 生产共存

生产版与本机的开发版可以同时运行，五个维度各自隔离：

| 维度                  | 生产                   | 开发（`pnpm tauri:dev`）     |
| --------------------- | ---------------------- | ---------------------------- |
| identifier / 数据目录 | `com.tomatodesk.app`   | `com.tomatodesk.app.dev`     |
| 产品名                | `TomatoDesk`           | `TomatoDesk Dev`             |
| 随手记热键            | `Ctrl + Shift + Space` | `Ctrl + Alt + Shift + Space` |
| 凭据服务名            | `TomatoDesk`           | `TomatoDesk Dev`             |
| 检查更新              | 每 4 小时              | 不检查                       |

全局快捷键属于操作系统级命名空间，不随 identifier 隔离，必须单独区分；注册失败也只记一条警告，应用照常启动（托盘与界面仍可用），不会因为热键被别的软件占用而退出。

### 更新源

`src-tauri/tauri.conf.json` 的 `plugins.updater.endpoints` 指向：

```text
https://github.com/AbelTomato/TomatoDesk/releases/latest/download/latest.json
```

每个 Release 需要额外上传 `latest.json`，由 `scripts/generate-latest-json.ps1` 生成。Windows NSIS 直接复用安装包本身：清单中的 `url` 指向 `*-setup.exe`，`signature` 是同名 `.exe.sig` 文件的完整内容（不是路径）。`build-installer.ps1` 在本地打包后会调用该脚本。

### 签名密钥

| 内容     | 位置                                                                          | 是否入库 |
| -------- | ----------------------------------------------------------------------------- | -------- |
| 公钥     | `src-tauri/tauri.conf.json` 的 `plugins.updater.pubkey`                       | 是       |
| 私钥     | 本地 `~/.tauri/tomatodesk.key`、GitHub Secrets `TAURI_SIGNING_PRIVATE_KEY`    | 否       |
| 私钥密码 | GitHub Secrets `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`（当前密钥无密码，可留空） | 否       |

生成密钥：

```powershell
pnpm tauri signer generate -w "$HOME\.tauri\tomatodesk.key"
```

更换密钥前必须先发布一个“用旧钥签名、内嵌新公钥”的过渡版本，否则已装用户无法继续自动更新。私钥与密码需要离线备份，丢失后只能让用户手动重装。

### 发布前检查

- `package.json` 与 `src-tauri/tauri.conf.json` 版本一致，标签为 `v<版本>`。
- `docs/releases/<标签>.md` 存在，会同时作为 Release 正文和 `latest.json` 的更新说明。
- Release workflow 会校验 `latest.json` 的版本、`url` 指向与 `.sig` 内容一致，不一致直接失败。
- 首个带 updater 的版本（0.2.0）需要 0.1.0 用户手动安装一次，之后才能进入自动更新循环。

### 已知限制

- 安装包未做代码签名，SmartScreen 仍会提示未知发布者；updater 签名只保证更新包的完整性与来源。
- 只有单通道，没有灰度和回滚；`latest.json` 一经发布即对全部用户生效。
- 不支持降级，数据库迁移需保持“只增不删”。

## 从 WSL 调用 Windows Cargo

WSL 可以通过 Windows PowerShell 使用主机上的 MSVC Rust 工具链。项目源码通过 WSL UNC 路径传给 PowerShell，编译产物放在 Windows 本地目录：

```bash
project_win_path="$(wslpath -w "$PWD")"
powershell.exe -NoLogo -NoProfile -ExecutionPolicy Bypass \
  -File "${project_win_path}\\scripts\\windows-cargo.ps1" check
```

脚本把 `scripts/setup-build-cache.ps1` 解析出的仓库外缓存目录（见「构建缓存布局」）作为 `CARGO_TARGET_DIR`，也支持 `build`、`clippy` 和 `test` 命令以及额外 Cargo 参数，例如 `... build --release`。这样可以避免 Windows Cargo 在 `\\wsl.localhost` 文件系统中创建增量编译锁文件失败。

## 推荐的 IDE 配置

- [VS Code](https://code.visualstudio.com/) + [Tauri](https://marketplace.visualstudio.com/items?itemName=tauri-apps.tauri-vscode) + [rust-analyzer](https://marketplace.visualstudio.com/items?itemName=rust-lang.rust-analyzer)
