# 实施计划：内置浏览器抓取（链接标题补全第一刀）

- 状态：已随 v0.8.0 发布；两项实机验证仍待补（见「完成标准」）
- 创建日期：2026-11-29
- 最后更新：2026-11-29
- 关联：`docs/execution-plans/2026-11-28-link-metadata-layering.md`（本计划执行其 P1 与 P3 的首刀）、`docs/design/builtin-browser.md`（本计划是浏览器能力的第一处落地）

## 目标

让登录墙站点（知乎、公众号等）的链接随手记能拿到真实标题，同时落下「独立会话的浏览器窗口」这块地基，供后续 Agent 浏览器能力复用。

## 为什么是这一刀

三个理由，按重要性排：

1. **有真实失败样本**：2026-11-28 实测 7 条知乎记录只能写 URL 推导值，标题是纯数字。
2. **它逼出必须现在解决的东西**：数据模型还是一次性的（补过一次就锁死），不先改，任何新抓取能力都用不到历史记录。
3. **它是浏览器能力的最小实例**：窗口生命周期、独立 profile、会话授权、外部内容处理，后续 Agent 调试全部复用。

如果只想让标题可读，剪贴板锚文本（P0）更便宜；先做浏览器的理由是它同时是地基，不只是为了标题。

## Spike 结果（2026-11-29，已完成）

环境：Windows + WebView2 + tauri 2.12.7，用一个临时 bin（已验证后删除）跑真实窗口。

| 问题                      | 结论                                                                                                    | 证据                                           |
| ------------------------- | ------------------------------------------------------------------------------------------------------- | ---------------------------------------------- |
| 单窗口独立 data directory | **可以**。`WebviewWindowBuilder::data_directory(PathBuf)`，无 feature 门槛，目录不存在时 Tauri 自动创建 | 两次运行各自生成 `EBWebView`（15 MB / 7.1 MB） |
| 隐藏窗口能否正常加载      | **可以**。`visible(false)` 不影响加载与标题事件                                                         | `TITLE=Example Domain`，`visible=false`        |
| 会话是否隔离              | **是**。同一 cookie 在 A 目录可读，B 目录为空                                                           | `A: spike=1` / `B: 空`                         |
| 跨进程是否持久            | **是**。带 `Max-Age` 的 cookie 在 A 目录第二次运行仍存在                                                | `A/set → A/probe = spike=1`                    |
| 拿标题的方式              | `on_document_title_changed` 回调即可，不需要轮询 `window.title()`                                       | —                                              |
| 知乎无会话                | 标题是 `zhuanlan.zhihu.com/p/<id>`，即拦截页                                                            | 可直接作为「未登录」信号                       |

未验证：带真实登录会话时知乎是否给真标题；WebView2 的 UA 是否被单独风控。这两条只能等实现后由你在应用内登录一次才能确认。

四条设计影响：

1. **「抓到了没」不能只看非空**：标题等于 `host+path` 时视为失败，转 `need_login`，否则会把拦截页当成成功写库。
2. **标题事件会多次触发且可能早于 SPA 渲染**：需要静默窗口（约 800 ms）再落库，否则会抓到中间态标题。
3. **一个 profile 可承载所有站点**：隔离目标是「与主窗口隔离」，不是「站点之间隔离」，不必按站点分目录。
4. **退出时的 `Failed to unregister class Chrome_WidgetWin_0` 是噪音**，不影响结果，不要当失败处理。

另一个教训：这类验证不要写在 `examples/` 下——该 target 拿不到 `tauri-build` 注入的 manifest，二进制启动即 `0xC0000139`（entrypoint not found）。用 `src/bin/` 或应用自身的 bin。

## 范围

### 包含

- 数据模型：`label_source` / `enrich_state` / `enrich_attempted_at` / `enrich_failures`，以及按来源单向升级的写回规则。
- 抓取：隐藏 WebView2 窗口加载页面，读 `document.title` 与 `og:description`，条件写回。
- 会话：首次遇到登录墙时提示「需要登录一次」，用户点开可见窗口自行登录，之后复用同一 profile。
- 失败可见：抓不到时前端显示「未能抓取 · 可重试」，不再静默退回兜底值。
- 回填脚本支持按来源筛选与强制升级，使 7 条历史记录可被重新处理。

### 不包含

- CDP / Playwright 接管、控制台与网络面板、Agent 浏览器工具接口（属 `builtin-browser.md` 后续阶段）。
- 可见的浏览器 UI、地址栏、多标签。
- 站点适配器（P2）、剪贴板 HTML 锚文本（P0）。
- 读本机 Chrome / Edge cookie 库。

## 实施步骤

1. [x] **Spike**：已验证独立 data directory、隐藏窗口加载、会话隔离与跨进程持久；知乎在无会话时返回 URL 形式的标题。结论见上节。
2. [x] **迁移 `0010_capture_label_source.sql`**：加四个字段（带默认值），把现有标题非空的 link 记录标为 `label_source = 'url'`、`enrich_state = 'resolved'`，标题缺失的留 `pending`。
3. [x] **升级规则**：`webview > site_api > http_meta > clipboard > url`，`manual` 永不覆盖。仓储改为按来源 rank 条件更新，仍不写 `updated_at`。
4. [x] **抓取路径** `infrastructure/browser_fetch.rs`：入队 → 隐藏窗口加载 → 等待标题稳定（800 ms 静默）→ 读标题与描述 → 关闭窗口 → 条件写回。全局并发 1，单次超时 20 秒。
5. [x] **登录态**：判定为登录墙时写 `enrich_state = 'need_login'`，前端出「打开登录窗口」，可见窗口用同一 profile；关窗后自动重试一次，也可手动重试。
6. [x] **脚本**：`backfill_capture_labels` 增加 `--source` 过滤与 `--force`，用于把历史记录按新来源重新升级。
7. [x] **前端**：`CapturesPage` 与 `CaptureDetail` 显示补全状态，失败可点重试。

## 实施结果（2026-11-29）

分层顺序与计划略有不同：每次补全先走 HTTP + `meta`（便宜、大多数站点够用），拿不到真标题才开隐藏窗口。理由是登录墙站点在 HTTP 层就已经失败，没必要为一条普通博客链接开窗口；两层写库共用同一条来源升级规则。

| 位置                                                    | 落地内容                                                                                                   |
| ------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------- |
| `migrations/0010_capture_label_source.sql`              | 四个字段 + 历史标记（link → `url`；标题缺失 → `pending`）+ 补全状态部分索引                                |
| `domain/capture.rs`                                     | `LabelSource`（声明顺序即 rank）、`EnrichState`，`Capture` / `CaptureSummary` / `NewCapture` 带上新字段    |
| `db/repositories/capture.rs`                            | `upgrade_link_labels`（rank 比较、`manual` 免疫、不动 `updated_at`）、`set_enrich_state`、候选集查询        |
| `infrastructure/browser_fetch.rs`                       | 隐藏窗口抓取、标题静默判定、`eval_with_callback` 读 `document.title` 与 `og:description`、登录墙判定        |
| `platform/mod.rs`                                       | `browser-profile` 目录、隐藏抓取窗口、可见登录窗口（关窗回调走模块级注册表，可服务不同记录）                |
| `application/captures.rs`                               | HTTP → 浏览器分层抓取、`pending / resolved / failed / need_login` 写回、事件通知、登录关窗后单次重试        |
| `commands/captures.rs`                                  | `retry_capture_enrich`、`open_capture_login`；`update_capture` 改动标题时标 `manual`                        |
| `bin/backfill_capture_labels.rs`                        | `--source url\|http_meta`、`--force`；同来源默认只补缺失字段，`--force` 才重写同层                          |
| `CapturesPage` / `CaptureDetail`                        | 列表角标「抓取中 / 需要登录 / 未能抓取」，详情按状态给登录、重试、用浏览器抓取三个入口                     |

与计划的偏差（3 处）：

1. **没有加「抓取开关」设置项**。风险表里写着「模式默认关闭（设置项）」，但仓库目前没有通用偏好存储，加一张设置表会把这刀撑大。当前默认开启，靠「并发 1 + 超时 20 秒 + 失败可见」兜住资源风险；实测确认拖慢再补开关。
2. **脚本不能产出 `webview` 来源**。脚本是独立 bin，没有 Tauri 运行时，开不了 WebView2；7 条历史记录靠详情页「用浏览器抓取」重新升级，而不是脚本批量跑。
3. **登录后重试是自动的**：关掉登录窗口触发一次重试（仅当记录仍是 `need_login`），不要求用户再点一次「重试」。

## 发布记录

- v0.8.0（2026-11-29）：`chore: release v0.8.0` 把 `package.json`、`Cargo.toml`、`Cargo.lock`、`tauri.conf.json` 四处对齐；`docs/releases/v0.8.0.md` 作为 Release 正文。标签 `v0.8.0` 推送后 CI 与 Release 均通过，产物 `TomatoDesk_0.8.0_x64-setup.exe`（15.4 MB）及 `.sha256` / `.sig` / `latest.json` / `manifest.json`，`latest.json` 已指向 0.8.0。

## 涉及文件（开工前的预估，实际见上表）

| 文件                                                                                    | 改动                                     |
| --------------------------------------------------------------------------------------- | ---------------------------------------- |
| `src-tauri/migrations/0010_capture_label_source.sql`                                    | 新增四个字段与历史数据标记               |
| `src-tauri/src/domain/capture.rs`                                                       | `LabelSource` / `EnrichState` 枚举与字段 |
| `src-tauri/src/infrastructure/db/repositories/capture.rs`                               | 按来源升级的条件更新、待补全查询         |
| `src-tauri/src/infrastructure/browser_fetch.rs`                                         | 隐藏窗口抓取（新增）                     |
| `src-tauri/src/application/captures.rs`                                                 | 抓取调度与写回                           |
| `src-tauri/src/platform/mod.rs`                                                         | 浏览器窗口的创建与销毁                   |
| `src-tauri/src/bin/backfill_capture_labels.rs`                                          | `--source` / `--force`                   |
| `src/features/captures/CapturesPage.tsx`、`src/features/quick-capture/QuickCapture.tsx` | 状态显示与重试                           |

## 验证方式

- 单元测试：迁移默认值、升级规则（低来源不覆盖高来源、`manual` 免疫、NULL 可补）、`updated_at` 不变。
- 手动：未登录保存知乎链接 → 出现「需要登录一次」→ 登录 → 重试后标题变成真实文章标题；已手动改标题的记录不被覆盖；抓取失败显示可重试。
- 脚本：对真实库先 dry-run 看清单，再 `--force` 升级 7 条，核对备份与 `updated_at`。
- 门禁：`cargo fmt` / `clippy -D warnings` / `cargo test`，`pnpm lint` / `tsc` / `test` / `build` / `check:design`。

## 风险与回滚

| 风险                                        | 应对                                                                                       |
| ------------------------------------------- | ------------------------------------------------------------------------------------------ |
| 知乎即便带会话也可能按 UA / 指纹拦 WebView2 | 认输要可见（`enrich_state = failed` + 可重试），不做绕过；实测确认前不承诺能抓到           |
| 知乎要求验证码                              | 同上，转 `failed` 并让用户手动改标题                                                       |
| 隐藏窗口拖慢主线程或占内存                  | 全局并发 1、超时 20 秒、单 profile 复用（每个 profile 约 7–15 MB）；抓取开关待实测确认需要后再补（本轮未做） |
| 用户误把敏感站点登进去                      | 登录只发生在用户主动点击的可见窗口；profile 与主窗口隔离（已验证 cookie 不互通）           |
| 抓到的标题是拦截页而非文章                  | 标题等于 `host+path` 时判失败，不写库                                                      |
| 迁移出错                                    | 只加列不删列，可保留字段并关掉调用；写库前先 `VACUUM INTO` 备份                            |

## 完成标准

- [x] 用户手动改过的标题永不被覆盖（`source_upgrade_keeps_user_edits_and_list_order`、`manual_labels_are_never_replaced`）。
- [x] 抓取失败在界面上可见，不是静默退回（源码与 `?preview&view=captures` 可查；待实机确认）。
- [x] 门禁全绿，开发日志与关联计划的进度已更新。
- [ ] 登录墙站点的链接记录能拿到真实标题，且来源标记为 `webview`（需要你在应用内登录一次知乎后确认）。
- [ ] 历史 7 条可被重新升级，列表顺序不变（详情页「用浏览器抓取」逐条触发，`updated_at` 不动；需真实库验证）。

## 待验证清单（交给应用内实测）

1. 未登录保存一条知乎链接 → 列表出现「需要登录」→ 详情点「打开登录窗口」登录 → 关窗 → 标题变成文章标题，来源显示「内置浏览器」。
2. 手动改标题后重试抓取，确认标题不被改回、来源显示「手动修改」。
3. 普通站点（如 GitHub / 博客）保存后不开窗口即补全，来源显示「网页元数据」。
4. 抓取失败时详情出现「未能抓取 · 可重试」，点重试能重新走一遍。
5. 隐藏窗口不在任务栏出现、不抢焦点；连续保存多条链接时窗口串行、不叠加。

## 实测反馈（2026-11-29，v0.8.0 已发布后）

7 条知乎记录：4 条拿到真标题，3 条被污染（1 条安全验证页、2 条 signin 页），
且这 3 条的原始 URL 与摘要一起被覆盖。根因有两处：`upgrade_link_labels` 无条件
写入最终 URL，`is_login_wall` 只认「标题 == host+path」这一种信号。另有 3 条 `failed`
因缺少日志无法定位。

本计划的标题链路判定与写回规则由 `2026-11-29-capture-landing-guard-and-body.md`
接手修复，正文抓取也在该计划里推进；本篇不再追加实施步骤。
