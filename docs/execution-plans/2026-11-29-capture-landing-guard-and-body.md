# 实施计划：抓取落点校验与正文抓取（v0.9.0）

- 状态：已完成（P0 于 22:42 收尾，P1 于 23:10 落地，未实机验证）
- 创建日期：2026-11-29
- 最后更新：2026-11-29
- 关联：`2026-11-29-browser-capture-slice.md`（v0.8.0 首刀，本计划修它暴露的缺陷并接上正文）、`2026-11-28-link-metadata-layering.md`、`docs/design/builtin-browser.md`

## 目标

两件事，顺序不能反：

1. **P0 止血**：抓取结果不再改写用户保存的链接地址，也不再能把登录页/验证页当成抓取成功。
2. **P1 功能**：正文也走同一份浏览器会话，登录墙站点的详情页不再是一片空白。

## 背景与现状

v0.8.0 上线后实测 7 条知乎记录：4 条拿到真标题，3 条被污染。

| 记录             | 实际落地页                          | 写库结果                                       |
| ---------------- | ----------------------------------- | ---------------------------------------------- |
| 安全验证         | `zhihu.com/account/unhuman?type=...` | 标题「安全验证 · 知乎」，URL 被覆盖             |
| 两条知乎首页     | `www.zhihu.com/signin?next=...`      | 标题「知乎 - 有问题，就会有答案」，URL 被覆盖   |

根因是两处缺陷叠在同一行代码上：

1. **URL 被无条件覆盖**：`upgrade_link_labels` 的 SQL 是
   `UPDATE captures SET title = ?2, summary = ?3, url = ?4, label_source = ?5`，
   `?4` 传的是浏览器最终地址。知乎未登录会把 `zhuanlan.zhihu.com/p/<id>` 跳到
   `www.zhihu.com/signin`，原地址和摘要一起被覆盖，摘要只剩知乎的站点介绍。
2. **落地页只认一种信号**：`is_login_wall` 只比对「标题 == host+path」。
   `/signin` 和 `/account/unhuman` 的标题都是正常中文文案，判定为 false，
   于是被当成抓取成功，来源还升级成了 `webview`。

致命的地方在于顺序：误判成功 → 触发写入 → URL 被覆盖 → 状态落 `resolved`，
之后不会再重试。数据是**不可逆**的，当前这 3 条只能重存。

另外 3 条 `failed` 目前无法定位原因：抓取路径没有任何日志，只有
`enrich_failures` 计数，看不出是超时、窗口建不出来还是被拦截。

正文这条链路则完全没接会话：`get_capture_body` → `fetch_web_text` 是纯 reqwest，
无 cookie、不执行 JS，所以知乎的正文永远是空。而且它会返回登录墙的
「请登录后查看」段落并缓存进 `body`，之后不再回源。

## 范围

### 包含

**P0 止血**

- 抓取结果不再改写 `captures.url`，地址只在用户自己编辑时变。
- 落地页分类（同页 / 登录墙 / 陌生页面），命中前两类时只落状态、不落标签。
- 抓取失败可诊断：沿用 `eprintln!`，输出 URL、耗时、失败原因，不引入新依赖。
- 回填脚本加只读审计 `--report-tainted`，列出 URL 命中登录/验证路径的记录。
- 登录入口常驻：设置页新增「网页抓取」区块，可随时打开所选站点的登录窗口，
  不再依赖某条记录恰好处于 `need_login`。

**P1 功能**

- 正文抓取接入隐藏窗口：HTTP 优先，拿不到或疑似拦截页再开浏览器。
- 详情页显式「用浏览器读全文」，异步事件回填，不阻塞面板打开。

### 不包含

- URL 归一化（canonical 重写、去跟踪参数）与短链跟随。先让地址稳定，再谈归一。
- 站点适配器、CDP、可见浏览器 UI。
- 已污染记录的自动恢复：原地址已丢，脚本没有恢复依据。
- 正文来源字段 `body_source`：等内容抓取跑稳再单独加迁移。
- 抓取总开关：仍然靠并发 1 + 超时兜底。

## 实施步骤

### P0 止血

1. [x] **去掉 URL 写入**：`upgrade_link_labels` 移除 `url` 参数与 SQL 里的 `url = ?4`，
   只写 `title` / `summary` / `label_source`。同步修改 `apply_labels` 的两个调用点
   （HTTP 分支的 `stored_url`、浏览器分支的 `page.url`）与相关测试。
2. [x] **落地页分类**：`browser_fetch.rs` 新增

   ```rust
   pub enum Landing { Same, LoginWall, Foreign }
   pub fn classify_landing(original: &Url, landed: &Url, title: &str) -> Landing
   ```

   判定规则（按序短路，先命中先返回）：

   | 条件                                                                | 结果      |
   | ------------------------------------------------------------------- | --------- |
   | 归一后的 host 与 path 都相同（忽略尾斜杠、忽略 query/fragment）      | `Same`    |
   | path 命中 `signin\|login\|signup\|register\|passport\|oauth\|captcha\|unhuman\|verify\|challenge` | `LoginWall` |
   | 标题命中拦截页文案（`安全验证` / `验证码` / `人机验证` / `请先登录` / `Just a moment` / `Attention Required` / `Access denied`） | `LoginWall` |
   | host 与 path 都变了                                                  | `Foreign` |
   | 其余（仅 query 变化、http→https、同 path 换 host 后缀）              | `Same`    |

   host 归一：小写、去尾点、去 `www.` / `m.` / `mobile.` 前缀。
   标题词表刻意收窄，只放明确的拦截页文案——正常文章标题里出现「登录」二字很常见。
3. [x] **分流写回**：`enrich_capture` 的浏览器分支改成

   ```text
   Same      → 正常写标签（webview）
   LoginWall → EnrichState::NeedLogin，不写 title/summary
   Foreign   → EnrichState::Failed，不写 title/summary
   ```

   HTTP 分支同样校验 `canonical_url`：`LoginWall` / `Foreign` 一律视为本次 HTTP 结果
   不可信、返回 `None` 交给浏览器层复判；`Same` 才用 canonical 生成标签。
   正文长度阈值属 P1（步骤 10），这里不动正文链路。
4. [x] **审计**：`backfill_capture_labels` 增加 `--report-tainted`，只读打印
   url 命中上述敏感路径、或 `label_source = 'webview'` 但 url 与标题明显不符的记录，
   不写库、不联网。
   实现时补了一件事：`Database::open` 会跑迁移，那本身就是写操作，所以新增
   `open_read_only`（`SQLITE_OPEN_READ_ONLY`，不建目录、不跑迁移）。否则「不写库」
   只是句空话。`--report-tainted` 与 `--apply` / `--fetch` 互斥，避免只读模式被写成
   带副作用的模式。
5. [x] **日志**：`enrich_capture` 每个分支输出一行日志，含 capture id、原始 URL、
   最终 URL、分类结果、耗时。超过 5 秒的抓取单独标一行慢请求。
   偏离计划的一点：不写 `eprintln!`，写 `<数据目录>/capture-enrich.log`。登录窗口那一轮
   已经证明这条链路上的 stderr 到不了终端（同一进程的 libpng 警告能打出来，登录路径
   一行都没有），只打暗处等于没加。为此把 `platform` 里原有的 `login_log` 抽成通用的
   `append_log`，登录与补全各写各的文件。
6. [x] **文案**：`need_login` 的提示从「需要登录才能读到真实标题」改为
   「需要登录或通过验证」，覆盖 `unhuman` 这一类。同时改掉详情页「用浏览器抓取」
   这个会误导的按钮名——它只重跑抓取，不开窗口，应叫「重新抓取」。
7. [x] **常驻登录入口**：`SettingsPage` 新增「网页抓取」区块，一个输入框加一个按钮，
   填站点地址即可打开该站点的可见登录窗口（复用 `open_browser_login`，回调为空）。
   正文说明三件事：会话独立于主窗口、只存在本机 `browser-profile`、所有站点共用一份会话。
   托盘菜单不加项——托盘已经四项，再加会让「快速收集」更难找。

   这条是为了修掉一个设计错位：登录是全局行为（一个 profile 服务所有站点），
   入口却绑在单条记录的 `need_login` 状态上。bug 让 `need_login` 几乎不出现时，
   用户就完全找不到登录口。

### P0 追加：登录窗口白屏（步骤 7 衍生，先于 P1）

7b. [x] **自检与可见化**：窗口建好之后补三件事——`on_page_load` 与标题事件各打一行
   `[login]` 日志；builder 里的初始地址之后再**显式 `navigate` 一次**；建好后立刻读
   `window.url()`，读不到就说明 webview 控制器没建起来。
   再加一个 8 秒 / 20 秒两拍看门狗：8 秒仍停在 `about:blank` 就补导航，20 秒仍空白就把
   白板换成能读的说明页（当前 URL + 让它去反馈 `[login]` 日志）。
   白板是最差的失败态：用户看不出该等还是该关，也留不下任何线索。

   实测证据（`com.tomatodesk.app.dev`，20:28 那次启动）：
   profile 里 `Cache` 文件数为 **0**、`Network\Cookies` 与 `History` 的写入时间停在
   建目录那一刻、全目录 grep 不到 `zhihu`、WebView2 那组进程**没有任何 TCP 连接**
   （系统代理 `127.0.0.1:7890` 正常，命令行 301 可达）。
   结论：环境建起来了，导航压根没发起，不是站点拒绝、也不是网络问题。
   另一个被排除项：主窗口在同一个 runtime（158.0.8127.89）里渲染正常，
   所以不是 WebView2 运行时缺失或被第三方 DLL 注入拖死这类全局故障。

7c. [x] **定性完成：同步命令里建窗口造成重入死锁**。
   日志（`login.log`）停在「profile 目录 …」之后、`窗口创建成功` 之前，且同一秒内
   `browser-profile` 那组 msedgewebview2 已经起来——说明窗口和 WebView2 环境都动了，
   卡在 wry 的 `create_environment` → `webview2_com::wait_with_pump`（GetMessage 循环
   里等环境创建回调）。机制是：`#[tauri::command] pub fn` 是**同步**命令，直接在
   WebView2 的 IPC 事件回调里执行 `build()`，等于在 WebView2 自己的回调里再建一个
   WebView2，回调永远等不到，主线程被嵌套消息泵拖住——窗口留成白板、点 X 也没反应。
   抓取窗口一直正常，因为它由 `tauri::async_runtime::spawn` 里的后台线程发起。
   修法：`open_site_login` 与 `open_capture_login` 改为 `async`，把 `build()` 放进
   `spawn_blocking`，与抓取窗口走同一条已验证的路径。

### P1 正文抓取

8. [x] **`fetch_article`**：`browser_fetch.rs` 新增入口，与 `fetch_page` 共用开窗逻辑，
   但用独立的抽取脚本。`BrowserPage` 增加 `content: Option<String>`，只有
   `fetch_article` 填。

   ```js
   const BLOCKS = "h1,h2,h3,h4,p,li,blockquote,pre";
   for (const root of ["article", "main", '[role="main"]', "body"]) {
     const node = document.querySelector(root);
     if (!node) continue;
     lines = Array.from(node.querySelectorAll(BLOCKS))
       .map((el) => (el.innerText || "").replace(/\s+/g, " ").trim())
       .filter(Boolean);
     if (lines.length) break;
   }
   content = lines.join("\n").slice(0, 20000);
   ```

   用 `innerText` 而非 `textContent`：前者受 CSS 影响，能排除折叠的评论区与推荐位，
   比 HTTP 版 `scraper` 的抽取干净。上限沿用 `MAX_BODY_CHARS = 20_000`。
9. [x] **正文稳定判定**：标题 800 ms 静默之后，每 300 ms 读一次 content 长度，
   连续两次相同即收；总超时从 20 秒压到 10 秒（正文抓取不需要等满标题的预算）。
   空正文不算稳定——那通常意味着 `article` 还没渲染出来，继续等。
10. [x] **分层正文抓取**：`application/captures.rs` 新增 `read_capture_body`

   ```text
   已有 body 非空                    → 直接返回
   fetch_web_text 非空且 > 200 字符  → 写回
   否则 → browser_slots() → fetch_article
   ```

   200 字符阈值用来剔除「请登录后查看」这类拦截段落，避免把它缓存成正文。
   同时必须在 `enrich_state` 不是 `resolved` 时跳过——标题都没拿到，正文必然也不对。
11. [x] **命令与事件**：新增 `fetch_capture_body` 命令（异步，立即返回当前 body），
    完成后 `emit("capture-body-ready", id)` / `emit("capture-body-failed", id)`。
    保持 `get_capture_body` 的 HTTP 快路径不变，详情页打开不会被浏览器拖住。
12. [x] **前端**：`CaptureDetail.tsx` 在 `kind === "link"` 且 body 为空时显示
    「用浏览器读全文」，与现有「打开登录窗口 / 重试」并列；监听两个事件刷新正文区。

## 涉及文件与模块

| 文件                                                       | 改动                                                             |
| ---------------------------------------------------------- | ---------------------------------------------------------------- |
| `src-tauri/src/infrastructure/db/repositories/capture.rs`  | `upgrade_link_labels` 去掉 url 写入；补 URL 不变的回归测试        |
| `src-tauri/src/infrastructure/browser_fetch.rs`            | `Landing` 分类、`fetch_article`、正文抽取脚本、正文稳定判定       |
| `src-tauri/src/application/captures.rs`                    | 按分类分流写回、`read_capture_body`、eprintln 日志                |
| `src-tauri/src/commands/captures.rs`                       | 新增 `fetch_capture_body`；`get_capture_body` 加拦截页阈值        |
| `src-tauri/src/commands/mod.rs` / `lib.rs`                 | 注册新命令                                                       |
| `src-tauri/src/bin/backfill_capture_labels.rs`             | 新增 `--report-tainted`                                          |
| `src/features/captures/CaptureDetail.tsx`                  | need_login 文案、正文按钮、事件监听                              |
| `src/features/settings/SettingsPage.tsx`                   | 新增「网页抓取」区块：站点地址输入 + 打开登录窗口                 |
| `src/features/captures/CapturesPage.tsx`                   | 列表角标沿用，不放新状态                                         |
| `docs/releases/v0.9.0.md`                                  | 发布说明（修复项 + 已知限制：污染记录不可恢复）                  |

无数据库迁移。这一点是刻意的：修 bug 不应该顺带改 schema。

## 验证方式

- 单元测试：
  - `classify_landing`：跨 host 跳 signin、同 host 跳 signin、`/account/unhuman` 标题拦截、
    正常博客同页、http→https、仅 utm 参数变化、`example.com` ↔ `www.example.com`。
  - `upgrade_link_labels`：用内存库断言成功写标签后 `url` 与 `updated_at` 都不变。
  - 正文抽取脚本：`parse_scrape` 处理带 `content` 的单层与双层编码 JSON。
- 手工回归（必须先做 P0 再做 P1）：
  1. 未登录存一条知乎文章链接 → 列表出现「需要登录」→ 详情 URL 仍是原文章地址。
  2. 点「打开登录窗口」登录后关窗 → 标题变成文章标题，URL 仍不变，来源 `webview`。
  3. 已登录状态下再存一条 → 直接拿到标题，不开可见窗口。
  4. 普通博客（GitHub / 个人站）→ 不开窗口即 `http_meta`，URL 不变。
  5. 触发安全验证的链接 → `need_login`，标题保持链接推导值，不写成「安全验证 · 知乎」。
  6. 正文：登录过的知乎文章点「用浏览器读全文」→ 正文出现；未登录 → 提示需要登录。
  7. 设置页「网页抓取」填 `zhihu.com` → 打开登录窗口 → 登录 → 保存一条新链接直接拿到标题，
     不需要任何记录先落到 `need_login`。
- 审计：`backfill_capture_labels --report-tainted` 在当前库上应报出 3 条污染记录。
- 门禁：`cargo fmt` / `cargo clippy -D warnings` / `cargo test`；
  `pnpm lint` / `tsc --noEmit` / `test` / `build` / `check:design`。

## 风险与回滚

| 风险                                                          | 应对                                                                 |
| ------------------------------------------------------------- | -------------------------------------------------------------------- |
| 不再跟随重定向后，短链记录保留 `t.co` 一类地址                | 可接受：标题仍然正确，地址是用户自己粘的；短链白名单留到后续         |
| 跨 host 一律判 `Foreign`，会误伤合法的镜像跳转                | 误判代价只是不写标签，记录退回「未能抓取」可手动改，不会污染数据     |
| 标题词表过宽，把正常文章判成登录墙                            | 词表只放明确拦截文案，且要求 path 也变化；单测覆盖「登录鉴权设计」这类标题 |
| 正文抓取与标题补全抢同一个浏览器名额                          | 复用同一个 `browser_slots()`，串行排队，不新开信号量                 |
| 正文抽取把导航和推荐带进来                                    | `article` → `main` → `body` 优先级 + 20 000 字上限；不滚动、不点展开  |
| `fetch_article` 拖慢详情页                                    | 只在显式按钮触发，`get_capture_body` 保持 HTTP 快路径                |

回滚：P0 与 P1 分成两个提交，P1 出问题可以单独 revert，P0 不受影响。
已污染记录无法通过代码回滚恢复，只能重存——审计脚本的作用是让剩下的污染可见，
不是修复它们。

## 完成标准

- [x] 抓取流程任何分支都不再写 `captures.url`，有单测覆盖。
- [x] 登录页与验证页不再被写成标题，状态落 `need_login`。
- [x] 7 条历史记录里剩余的污染被 `--report-tainted` 全部列出，用户可据此重存。
- [ ] 登录后的知乎文章能抓到正文，详情页不再「没有可展示的正文」。代码链路已通，**未实机验证**（需在应用里登录后点「用浏览器读全文」）。
- [x] 门禁全绿，开发日志与本计划进度已更新。
- [x] 未验证项写进发布说明：登录墙站点正文抽取质量、慢站点超时表现。

## 进度记录

- 2026-11-29：计划创建。P0 根因已定位到 `upgrade_link_labels` 的 `url = ?4` 与
  `is_login_wall` 的单信号判定；P1 方案沿用 `2026-11-29-browser-capture-slice.md`
  的地基。未开始编码。
- 2026-11-29（补充）：确认登录入口只有详情页 `need_login` 分支一处
  （`CaptureDetail.tsx` 的 `EnrichStatus`），且该状态被误判 bug 压掉，等于入口不存在。
  新增 P0 步骤 7：设置页常驻登录入口。按钮改名（「用浏览器抓取」→「重新抓取」）
  归在步骤 6，尚未执行。
- 2026-11-29（步骤 7 已完成）：新增 `commands/browser.rs` 与 `open_site_login` 命令，
  复用 `application::captures::parse_web_url`（改为 `pub(crate)`，接受省略协议的写法）；
  `SettingsPage` 加「网页抓取」区块，输入框 + 打开按钮 + 成功/失败提示。
  `platform::open_browser_login` 的回调参数改成 `Option`：设置页传 `None` 时**保留**
  已注册的回调，避免顶掉某条记录正在等待的登录后自动重试。
  验证：`tests` 147 + 12 通过（含 3 个新解析测试）、`clippy -D warnings` 干净、
  `tsc` / `lint` / `check:design` / `vitest 24` / `build` 全绿。未做实机点击验证。
- 2026-11-29（步骤 7 实机验证失败）：登录窗口能弹出，但整块白板且关不掉。
  排查结论见步骤 7b：profile 无缓存、无 cookie 写入、无 TCP 连接、
  目录内 grep 不到目标站点，即**导航从未发起**；主窗口同 runtime 渲染正常，
  排除运行时缺失与注入类全局故障。已加 `[login]` 日志、显式导航、8/20 秒看门狗
  与说明页兜底。下一步等用户回传 `[login]` 日志定性（步骤 7c）。
- 2026-11-29（步骤 7c 定性）：`login.log` 断在 `build()` 内部，证明不是「导航被丢弃」而是**建窗本身卡死**。
  两个命令改为 `async` + `spawn_blocking`，与抓取窗口同路径。诊断日志保留（`login.log`，v4），
  `LOGIN_DIAG_VERSION` 用于确认跑的是新二进制。待实机复测：日志应出现
  `窗口创建成功` → `页面事件 Started` → `标题变为 …`。
- 2026-11-29（7b/7c 复测通过）：`login.log` v4 完整走通
  `窗口创建成功 → 显式导航已提交 → about:blank → 页面事件 Started zhihu.com/signin
  → 标题变为「知乎 - 有问题，就会有答案」→ Finished → 登录后 Started www.zhihu.com
  → 标题「(1 封私信 / 2 条消息) 首页 - 知乎」`。
  profile 侧同步验证：`Network\Cookies` 由 20480 增长到 28672、`Cache` 71 个文件，
  会话确实落盘。登录窗口在 WebView2 里可用这一结论成立。
- 2026-11-29（新增已知限制）：
  第三方登录（微信 / QQ / 微博）走 `window.open` 弹窗，内嵌 webview 默认不宿主新窗口，
  点击表现为「没反应」。已加 `on_new_window` 日志（`站点请求新窗口 <url>`）让它可查，
  仍返回 `Deny`。真正支持需要建同环境的子窗口并接上 opener，且这段代码会在 WebView2
  回调里执行——正是 7c 那个死锁的温床，要单独设计，不并入 P0。
  扫码登录在 WebView2 里首次扫描无响应、二次提示会话超时，属于服务端风控节奏，
  不绕过，走手机号验证码即可。
- 2026-11-29（P0 步骤 1–3 完成）：止血落地。
  `upgrade_link_labels` 去掉 `url` 参数与 `SET url = ?4`，只写标签与来源；
  新增 `browser_fetch::classify_landing` + `Landing{Same,LoginWall,Foreign}`，
  判定顺序为「标题就是地址」→「同页」→「敏感路径」→「拦截页文案」→ `Foreign`；
  最后一条比原计划更严：**host 相同、path 变成 `/`（被踢回首页）也按 `Foreign` 处理**，
  因为那种情况下拿到的确实不是同一条内容。
  `enrich_capture` 浏览器分支三分流（Same 写标签 / LoginWall → NeedLogin /
  Foreign → Failed），`http_labels` 改为看 `WebMetadata.final_url`：LoginWall 与
  「Foreign + 落地页是首页」都返回 `None`（前者交给带会话的浏览器层，后者说明抓取跑偏），
  其余 Foreign 按原地址生成标签。
  额外补的一处计划外改动：`WebMetadata` 新增 `final_url`。HTTP 层原本跟随重定向后把
  最终地址丢掉了，元数据可能来自登录页或首页却毫无标记——那是同一类 bug 的 HTTP 版本。
  验证：`clippy --all-targets -D warnings` 干净，`cargo test` 153 + 12 通过
  （新增 6 个分类测试）。未实机验证；已污染的记录不会自动恢复。
- 2026-11-29（P0 步骤 4–6 完成）：P0 收尾。
  审计：`backfill_capture_labels --report-tainted`，三条判定——地址命中登录/验证路径
  （复用 `browser_fetch::auth_path_marker`，返回命中的标记词而不是布尔值）、
  标题退化成地址本身（同地址下 `classify_landing` 只剩这一条会返回 `LoginWall`）、
  `webview` 来源且地址是站点首页。与 `--apply` / `--fetch` 互斥。
  数据库侧新增 `Database::open_read_only` 与 `CaptureRepository::list_link_captures`：
  前者保证「不写库」是真的（`open` 会跑迁移），后者绕开候选集的来源过滤——污染记录的
  来源恰好是 `webview`，用候选集查询反而查不到。
  日志：`enrich_capture` 拆成 wrapper + `resolve_labels`，每个分支一行写
  `<数据目录>/capture-enrich.log`；`http_labels` 改为返回 `HttpProbe`，把「为什么没命中」
  （标题为空 / 请求失败 / 登录墙 / 被踢回首页 / 名额不可用）带到日志里。
  文案：「需要登录才能读到真实标题」→「需要登录或通过验证」，说明里补上「通过验证」；
  「用浏览器抓取」→「重新抓取」。
  实测：对生产库跑审计，7 条链接记录命中 3 条，与截图里被污染的三条完全一致
  （两条 `zhihu.com/signin`、一条 `account/unhuman`），判定依据与来源状态都对得上。
  验证：`clippy --all-targets -D warnings` 干净，`cargo test` 153 + 16 通过
  （新增 4 个审计测试），前端 `tsc` / `lint` / `format:check` / `vitest 24` / `build` 通过。
- 2026-11-29（P1 步骤 8–12 完成）：正文接上浏览器会话。
  `browser_fetch.rs` 抽出 `open_hidden_window`，`fetch_page` 与新增的 `fetch_article` 共用建窗、
  profile 与标题回调，只有抽取脚本和稳定判定不同；`BrowserPage` 加 `content: Option<String>`。
  正文脚本按 `article → main → [role=main] → body` 退让，`innerText` 取块级文本，20 000 字上限
  （截断点落在代理对中间会产出孤立代理项、让 JSON 解析整个失败，所以 JS 侧回退一位）。
  `read_article` 先等标题稳定再轮询正文长度，总预算 10 秒、每 300 ms 一轮、连续两次同长即收。
  `application::captures` 新增 `spawn_body_fetch` / `read_capture_body`：本地已有正文 → HTTP（≥200 字才写）
  → `browser_slots()` → `fetch_article`，落地页不是 `Same` 一律不写；`is_usable_body` 与
  `MIN_BODY_CHARS` 提到 `pub(crate)`，`get_capture_body` 的 HTTP 快路径也用它挡拦截段落
  （这是计划里「`get_capture_body` 加拦截页阈值」那条）。
  偏离一处：`enrich_state` 只拦 `need_login` / `pending`，不拦 `skipped`——用户手动改标题后状态就是
  `skipped`，标题与正文是两件事，全拦会让「用浏览器读全文」永远静默失败。
  事件：`capture-body-ready` / `capture-body-failed`；`Idle` 也发 ready，否则前端按钮会永远停在
  「正在用浏览器读取…」。
  验证：`cargo fmt --check` / `clippy --all-targets -D warnings` 干净，`cargo test` 155 + 16 通过
  （新增 1 个正文解析测试、1 个阈值测试）；前端 `tsc` / `lint` / `format:check` / `vitest 24` /
  `check:design` / `build` 通过。未实机验证正文抽取质量与慢站点超时。
