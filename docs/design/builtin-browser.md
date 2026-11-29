# 内置浏览器能力设计（草案）

- 状态：草案，两处开放决策待定；首期落地范围见下节
- 创建日期：2026-11-28
- 最后更新：2026-11-29

## 首期落地范围（2026-11-29 调整）

第一处使用不是「Agent 调试 localhost」，而是**随手记的链接标题补全**：隐藏 WebView2 窗口 + 独立会话，用户首次登录后复用 profile。理由有三个：有真实失败样本（7 条知乎记录）、能顺带落下窗口生命周期与 profile 隔离这块地基、且不依赖 CDP。

因此本文以下关于 CDP / Playwright / 权限闸门的部分**暂缓**，等抓取这条链路跑通后再回到本文推进。执行计划见 `docs/execution-plans/2026-11-29-browser-capture-slice.md`。

这条路径的选择本身也验证了一件事：浏览器能力不必一步做成「Agent 的浏览器」，先让它服务一个具体功能，地基照样能沉淀。

2026-11-29 落地情况：隐藏窗口抓取、独立 `browser-profile`、可见登录窗口与来源升级规则已实现（`src-tauri/src/infrastructure/browser_fetch.rs`、`src-tauri/src/platform/mod.rs`）。窗口生命周期与 profile 隔离这两块地基可直接复用，CDP 与权限闸门仍按本文后续推进。

## 目标

为工作站提供内置浏览器，用于本地项目快速 Web 调试，并作为 TomatoAgent 的浏览器操作通道。用户看到的页面与 Agent 操作的是同一个会话。

## 前提

- TomatoAgent 是独立 Python 进程（Tauri shell + FastAPI 本机协议），浏览器能力必须跨进程暴露。
- 目标平台仅 Windows，WebView2 的 CDP 是官方支持路径，不考虑 WKWebView 第二套实现。
- Agent 可达地址范围待定，设计按「默认 loopback、可加白名单」预留。

## 可复用的既有边界

- `ToolDeclaration(capabilities, side_effect)`（Tomato-Agent `backend/app/agent/policies.py`）：浏览器动作沿用读/写划分。
- `DesktopCapabilityBridge` 信封（`backend/app/desktop/capability_bridge.py`）：复用 `instance / session / run / project / request / nonce / timestamp / grant`，新增 `browser` 操作族；服务端由 TomatoDesk 的 Rust 承担。

## 关键技术事实

Playwright 官方支持自动化 WebView2：设置 `WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS=--remote-debugging-port=<port>`，Python 侧 `chromium.connect_over_cdp("http://127.0.0.1:<port>")` 即可接管。无障碍快照、actionability 自动等待、ref 失效处理、网络与控制台事件均可直接复用。

## 三个方案

|            | 选项 1 · 宿主只做通道        | 选项 2 · 宿主做工具层     | 选项 3 · 双模                 |
| ---------- | ---------------------------- | ------------------------- | ----------------------------- |
| 工具实现方 | Python Playwright / 现成 MCP | TomatoDesk Rust           | 默认选项 2 子集，高级切选项 1 |
| 工作量     | 小                           | 大                        | 中                            |
| 闸门粒度   | 整体开关                     | 每动作可拦截可审计        | 分级                          |
| 主要风险   | CDP 端口无鉴权               | 自动等待与 ref 处理难追平 | 两套状态需保持一致            |

推荐选项 1 先做 spike 验证：端口可开、Playwright 可连、可点击可截图、关闭后端口不可达。选项 2 的真实成本在 actionability 等待与 ref 失效，而非动作本身。

## 设计要点

- 状态：Rust 只保留窗口存活、当前 URL、CDP 开关与端口、attach 的 `run_id`；ref／代际／环形缓冲留在 Playwright 进程。
- 权限：调试端口默认关闭；每次开启使用随机空闲端口；仅监听 loopback 并限制 `--remote-allow-origins`；生命周期跟随调试开关，关闭即失效，UI 明示。
- 隔离：浏览器使用独立 WebView2 profile，与主窗口 cookie 互不影响；新窗口不加入任何 capability 文件，页面无法访问应用 IPC。
- 界面：用户可随时接管；接管后 Agent 写操作被拒。
- 扩展：Playwright trace / HAR、chrome-devtools-mcp 连同一端口做性能深挖、本地 dev server 发现、控制台报错一键存随手记。

## 待确认

1. 实现路线：先 spike / 直接双模 / 自建工具层。
2. 窗口形态：内嵌分屏 / 独立窗口 / 两者可迁移。
3. Agent 可达地址范围（回环 / 回环 + 白名单 / 不限制）。
