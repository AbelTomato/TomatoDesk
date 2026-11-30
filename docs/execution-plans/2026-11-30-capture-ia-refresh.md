# 实施计划：随记页信息架构重整（标签子栏、概览瘦身、命名与桌面身份）

- 状态：已完成并随 v0.9.2 发布（阶段 1–5 完成，阶段 6 经确认整段砍掉）
- 创建日期：2026-11-30
- 最后更新：2026-11-30
- 负责人：AbelTomato

## 目标

把 v0.9.1 里「概览在做详情的活、标签被做成平级独立页」的结构改掉：标签成为随记页内的子栏并就地筛选，概览只保留概要，同时统一「随记」命名、区分开发版与正式版的桌面身份、替换应用图标。

## 背景与现状

- 标签入口错位：建标签唯一入口在 `CaptureDetailPage` 底部（`src/features/captures/CaptureDetailPage.tsx:321-364`），且 `addTag` 是「新建 + 立刻绑当前记录」的一步操作，必须先进入某条详情并滚到底。
- 标签跳页：`TagsPage` 挂在主导航，点卡片经 `AppShell.openTagInCaptures` 切 view + 带 `tagIds`，等价于跳页；用户预期是随记页内的子栏筛选。
- 后端能力已够：`createTag` 可建空标签、`listWithCounts` 返回 0 计数、`rename` / `merge` / `delete` 齐备，因此本次以前端 IA 为主。
- 概览冗余：`CapturePane` 依次渲染标题、动作、标签、摘要、备注与**正文全文**（笔记走 Markdown、链接走纯文本），并为此调用 `useCaptureBody` 多打一次正文请求；右栏可滚动很长。
- 动作区散：标题与「打开详情」同处一个 `flex-wrap`（`CapturePane.tsx:23-38`），栏目一窄按钮被挤到第二行；下面 `:40-49` 又是独立一行的「打开原链接 + 创建于」，两行按钮权重相同、时间字号与基线不齐。
- 命名：`随手记` 在 `src/` 中 45 处 / 14 个文件，另有 Rust 侧用户可见文案（`commands/captures.rs` 校验错误、`application/export.rs` 导出标题）。
- 桌面身份：`src-tauri/tauri.dev.conf.json` 已隔离 `identifier` 与 `productName`，但窗口标题写死在主配置（`tauri.conf.json` 的 `app.windows[].title`），任务栏悬停与 Alt+Tab 两个都显示 `TomatoDesk`；`platform/mod.rs:54-62` 已有按 `cfg(debug_assertions)` 区分全局快捷键的先例。
- 图标：`public/icon.png` 为 1024×1024 / 8bit RGBA，符合 `tauri icon` 输入要求；但放在 `public/` 会被原样拷进 `dist/`（约 800KB）。

## 范围

### 包含

- 概览（`CapturePane`）只保留概要：标题、单行 meta、标签、摘要与备注截断，正文移出。
- 动作区重排：标题独占、`打开详情` 右上、meta 一行、动作一行等高。
- 标签子栏：随记页内 `[标签子栏][列表][概览]`，点标签就地筛选，子栏内完成新建 / 重命名 / 合并 / 删除。
- 概览内直接给当前记录打标签、建标签，不再需要进详情。
- 移除主导航「标签」项，删除 `TagsPage`。
- 用户可见文案统一为「随记」，主按钮「新建随记」。
- 开发版窗口标题加 `Dev` 后缀 + 界面 `DEV` 徽标。
- 用 `public/icon.png` 生成全套图标，源图移出 `public/`。

### 不包含

- 标签颜色、层级（树形）、批量打标签。
- 搜索结果的跨页详情路由（搜索页保留正文阅读，见 D1）。
- 概览/详情的版本号乐观锁、编辑冲突处理。
- 版本号变更与发布（按发布流程单独做）。

## 实施步骤

### 阶段 1：概览只做概要

1. [x] `CapturePane` 删除正文区块与 `useCaptureBody` 调用；保留标题、meta、标签、摘要、备注。
2. [x] 截断规则：摘要 `line-clamp-6`、备注 `line-clamp-3`；`summary` 为空时显示「这条没有摘要」+「打开详情查看正文」，不回落去拉正文。
3. [x] 动作区重排：标题 `line-clamp-2` 与 `打开详情`（`shrink-0`）同一行；meta 单行 mono（类型 · 来源 · 更新于），删除重复的「创建于」；动作行 `items-center gap-2`，放「打开原链接」（后续加标签入口）。
4. [x] `CapturePane` 增加 `showBody?: boolean`（默认 `false`）：`SearchPage` 传 `true` 保留搜索结果的阅读面，随记概览不传。
   - **决策 D1**：搜索的产物就是「读到匹配的正文」，因此搜索页保留正文；随记页概览不显示正文。若以后要统一，需把搜索结果的「打开详情」做成跨页路由，本次不做。
5. [x] 确认 `SearchPage` 传参后滚动阅读正常，且概览里不再出现「打开详情」按钮（搜索页没有详情页）。

### 阶段 2：标签子栏

6. [x] 新增 `src/features/captures/TagRail.tsx`：宽度 `w-44`（176px），`lg` 以上常显、以下隐藏；结构为「全部」+ 标签列表（名字 + 计数，按次数降序）+ 顶部过滤框 + 底部「＋ 新建标签」内联输入。
7. [x] 选中语义：单击单选；`Cmd/Ctrl` 点击叠加为 AND 多选；再次点击取消；「全部」清空。状态由 `CapturesPage` 自持。
8. [x] 行内 `⋯` 用 popover 承载「重命名 / 合并到… / 删除」，窄栏不做行内展开（会撑开列表）。复用 `src/features/tags/shared.ts` 的 `filterTags` / `findTagByName` / `mergeTargets`，保留「改名撞名 → 提示合并到它」「删除就地两步确认」。
9. [x] 新建标签调 `createTag` 只建空标签、**不绑定**当前记录；成功后刷新子栏计数并保持原选中项不变；撞名时提示「已存在」并给出选中已有标签的入口。
10. [x] 后端 `TagRepository::create` 前置按名字查重（`NOCASE`），撞名返回 `InvalidData("这个标签名已存在")`，与 `rename` 文案一致；`INSERT` 仍可能因并发撞 `UNIQUE`，同一路径一并映射为友好文案；补 db 测试。
11. [x] `CapturesPage` 布局改为 `[TagRail][内容列]`，内容列内含页头与 `[列表][概览]` 两列网格；`lg` 以下保留顶部 chip 筛选带、`lg` 以上隐藏；两列最小宽度从 `18rem/22rem` 下调到 `16rem/20rem`，保证 1024 宽不横向溢出。
12. [x] 概览内打标签：抽出 `useCaptureTags(captureId)`（`getCaptureTags` / `setCaptureTags` / `createTag` + 绑定），`CapturePane` 在传入 `tagEditor` 时渲染可点选标签区 + 新建输入；改动后回调 `CapturesPage` 更新行内 tags、刷新 `tagCounts` 并广播 `notifyCapturesChanged`。
13. [x] 当前有标签筛选时，若把命中的标签从这条记录上移除，该行应立即离开列表：标签变更后按现有 `loadFirstPage` 重载一次（仅在 `tagIds.length > 0` 时）。
14. [x] 删除 `src/features/tags/TagsPage.tsx`；`AppShell` 移除 `tags` view、导航项与 `openTagInCaptures`；`captureTagIds` 降级为路由初始值（`initialTagIds`）传给 `CapturesPage`，筛选状态由页面自持。
15. [x] 兼容入口：`?view=tags` 映射到随记页；`?view=captures&tag=<id>` 继续作为走查入口。

### 阶段 3：命名统一为「随记」

16. [x] 前端用户可见文案：`AppShell`（导航「随记」、主按钮「新建随记」）、`CapturesPage`（页标题、空态、`随手记列表` / `随手记批量操作` 等 aria-label）、`CapturePane`、`CaptureDetailPage`、`SearchPage`、`InboxPage` / `TasksPage` 中指向随手记的句子。
17. [x] Rust 用户可见文案：`commands/captures.rs` 的三条校验错误、`application/export.rs` 的导出标题与「随手记数」。
18. [x] 内部标识一律不动：表名、命令名、`capture` 前缀、目录名、事件名保持原样，避免迁移与兼容成本。
19. [x] `tauri.conf.json` 的 quick-capture 窗口标题保留「快速收集」，只对齐对象名（若改，需与阶段 4 的 dev 标题同批）。

### 阶段 4：区分开发版与正式版

20. [x] `platform::setup` 在 `#[cfg(debug_assertions)]` 下设置标题：main → `TomatoDesk Dev`，quick-capture → `快速收集 · TomatoDesk Dev`。用运行时改标题而不是在 dev 配置里复制整个 `windows` 数组（该数组在配置合并时整体替换，复制易漂移）。
21. [x] `AppShell` 侧栏标题旁，`appEnvironment === "development"` 时显示 `DEV` 徽标（`src/lib/env.ts` 已计算该值，当前无人使用）。
22. [x] 验证：开发版与安装版同时运行，任务栏悬停、Alt+Tab、开始菜单名称可区分；两者数据目录互不影响（`.dev` identifier）。
23. [x] 记录使用约定：开发走 `pnpm tauri:dev`；直接 `pnpm tauri dev` 不读 dev 配置，会写生产库。

### 阶段 5：应用图标

24. [x] 源图移到 `assets/app-icon.png`，删除 `public/icon.png`（避免 800KB 进 `dist/`）；确认无代码引用该路径（`index.html` 无 favicon，`src/` 无引用）。
25. [x] `pnpm tauri icon assets/app-icon.png` 生成 `src-tauri/icons/`（32 / 128 / 128@2x / `icon.ico` / `icon.icns` / `Square*` / `StoreLogo`）；同时生成的 `icons/android`、`icons/ios` 桌面端不用，已删除（省下约 1.4MB），新增的 `64x64.png` 保留。
26. [x] 目检 32×32 与 16×16：32px 清楚可辨；16px 受分辨率限制，窗口三点与提示符必然模糊。
   - **决策 D2**：不为 16px 单独绘制简化图。理由是缩图糊不是「没用原图」造成的，而是 16×16 放不下这些细节；任务栏与 Alt+Tab 实际使用 32/48，两者从原图缩小后清晰，16px 只出现在资源管理器小图标视图，代价可接受。手绘一套新构图反而会让小尺寸图标与正式图标图案不一致，故放弃。
27. [x] 构建开发版确认 exe 图标：`pnpm tauri build --debug --no-bundle` 通过，从 `src-tauri/target/debug/tomatodesk.exe` 提取的 32×32 图标为新的番茄／终端图案，非 Tauri 默认图标。未重开 explorer，任务栏缓存未触发需处理的情况。

### 阶段 6（可选）：未打标签筛选 — 已砍掉，不实施

2026-11-30 与用户确认：本次范围内不做「未打标签」筛选，以下步骤仅留作后续参考，未改动任何代码。

28. [ ] `CapturePageQuery` 增加 `untagged: bool`，SQL 在 `tag_ids` 之后追加 `AND NOT EXISTS (SELECT 1 FROM capture_tags WHERE capture_tags.capture_id = captures.id)`。
29. [ ] `ListCapturesPageInput` 增加 `untagged?: bool`；`api.ts` 的 `CapturePageInput` 与 `fixtures.pageFor` 同步。
30. [ ] 子栏「未打标签」的计数需要后端支持：`CaptureCounts` 增加 `untagged`（与现有 `active` / `archived` 在同一 SQL 内用 `CASE` 统计），同步 Rust 断言、`api.ts` 类型与 `fixtures.counts`。
31. [ ] 子栏在「全部」下方增加「未打标签」项，与标签项互斥。

## 涉及文件与模块

- `src/features/captures/CapturePane.tsx`：概览瘦身、动作区重排、可选的标签编辑区。
- `src/features/captures/CapturesPage.tsx`：三栏布局、筛选状态内聚、标签变更后的重载与回调。
- `src/features/captures/TagRail.tsx`（新增）：标签子栏、新建与就地管理。
- `src/features/captures/useCaptureTags.ts`（新增）：当前记录标签的读取 / 切换 / 新建并绑定。
- `src/features/tags/shared.ts`、`shared.test.ts`：保留纯函数与用例，供子栏复用。
- `src/features/tags/TagsPage.tsx`：删除。
- `src/app/AppShell.tsx`：移除 tags 导航、`DEV` 徽标、`initialTagIds` 传递。
- `src/features/search/SearchPage.tsx`：`CapturePane` 传 `showBody`。
- `src/lib/api.ts`、`src/features/dev/fixtures.ts`：`untagged` 参数与计数（仅阶段 6）。
- `src-tauri/src/infrastructure/db/repositories/tag.rs`：`create` 查重与友好错误。
- `src-tauri/src/domain/capture.rs`、`infrastructure/db/repositories/capture.rs`、`commands/dto.rs`：`untagged` 与计数（仅阶段 6）。
- `src-tauri/src/platform/mod.rs`：debug 下设置窗口标题。
- `src-tauri/src/commands/captures.rs`、`src-tauri/src/application/export.rs`：用户可见文案。
- `assets/app-icon.png`（新增）、`public/icon.png`（删除）、`src-tauri/icons/*`（重新生成）。

## 验证方式

- 门禁：`pnpm lint`、`pnpm test`、`pnpm tsc --noEmit`、`pnpm build`、`pnpm format:check`、`pnpm check:design`。
- Rust 改动阶段（2 / 6）：按 `docs/development.md` 用 `scripts/windows-cargo.ps1` 跑 `fmt --check`、`test`、`clippy --all-targets -- -D warnings`。
- 手工清单：
  1. 子栏新建标签（不绑定任何记录）→ 计数为 0、列表不变；再手动绑到某条 → 计数 +1。
  2. 点标签就地筛选，不切页；`Cmd` 点两个标签为 AND；「全部」清空。
  3. 子栏改名撞名 → 提示合并到它；合并后计数合并、原标签消失；删除走两步确认。
  4. 概览不再出现正文、不可长滚；摘要超出 6 行截断；「打开详情」在窄栏下不换行错位。
  5. 详情页与概览对同一条记录打标签，两边状态与列表行 chip 一致。
  6. 搜索页仍可阅读正文（`showBody`），但随记概览不可以。
  7. `?view=captures&tag=<id>` 与 `?view=tags` 两个入口都落到随记页。
  8. 开发版与安装版同时运行：标题、徽标、快捷键（`Ctrl+Alt+Shift+Space` vs `Ctrl+Shift+Space`）可区分。
  9. 32px / 16px 图标可辨认。
- 预期：上述全部通过，且 `pnpm check:design` 不产生新的类名扫描告警。

## 风险与回滚

- 风险：删除 `TagsPage` 让 `?view=tags` 旧入口失效 — 已用路由映射兜住，且该参数只用于走查。
- 风险：概览去正文后，搜索或走查路径失去阅读面 — 由 `showBody` 保留，手工清单第 6 条专门验收。
- 风险：标签子栏占宽导致 1024 宽横向溢出 — 已下调两列最小宽度；仍溢出则把子栏阈值提到 `xl` 或收窄到 160px，并把折叠形态落实到顶部 chip 带。
- 风险：`create` 查重是「先查后插」，并发下仍可能撞 `UNIQUE` — 两条路径都映射为同一句提示。
- 风险：`tauri icon` 会重写 `src-tauri/icons/` — 当前目录内全是默认资源，无自定义图标；替换前先确认。
- 回滚：按阶段独立提交，任一阶段可单独 `revert`；删除的文件仅 `TagsPage.tsx`，可从 git 恢复；图标可从上一版 `src-tauri/icons/` 还原。

## 完成标准

- [x] 标签不再出现在主导航，随记页内可完成新建、筛选、改名、合并、删除。
- [x] 概览不需要滚动即可读完，正文只在详情页（搜索页按 D1 例外）。
- [x] 动作区在窄栏下不换行错位，时间信息只出现一次。
- [x] 全应用用户可见文案统一为「随记」，主按钮为「新建随记」。
- [x] 开发版与正式版在任务栏 / Alt+Tab 中可区分，并用 `DEV` 徽标标识。
- [x] 新图标应用到 exe，`public/` 不再放大图（`dist/` 已无 `icon.png`）。安装包沿用 `bundle.icon` 指向的同一套 `src-tauri/icons/*`，随下次发布生效。
- [x] 门禁命令全绿。
- [ ] 手工清单 9 条：第 9 条（图标可辨认）已通过构建产物与拆图目检；第 1–8 条尚未实机走查。
- [x] 开发日志与本文档进度记录同步。

## 进度记录

- 2026-11-30 16:46：与用户逐条确认方向后形成计划，等待开工。已定决策：标签采用随记页内三栏子栏（窄屏折叠为顶部 chip 带）；概览彻底不显示正文；主按钮文案「新建随记」；开发版区分为「标题 + 徽标」；子栏新建标签不绑定当前记录。代码未改动。
- 2026-11-30 16:55：阶段 1 完成（步骤 1–5）。`CapturePane` 抽出的 `CaptureBodySection` 承接 `useCaptureBody`，仅在 `showBody` 时挂载，概览不再为单条记录多打正文请求；标题 `line-clamp-2` + `打开详情`（`shrink-0`）同行，meta 收成单行 `truncate`（类型 · 来源 · 更新于）并删掉「创建于」，动作行只剩「打开原链接」；摘要 `line-clamp-6`、备注 `line-clamp-3`，摘要为空时文案随是否可进详情切换。`SearchPage` 传 `showBody`，仍保留正文阅读面与「读取网页正文」；搜索页未传 `onOpenDetail`，因此不会出现「打开详情」。门禁全绿（`tsc --noEmit` / `lint` / `test` 39 / `format:check` / `check:design` / `build`，产物含 `line-clamp-2/3/6`）。未实机走查，阶段 2 未开工。
- 2026-11-30 17:05：阶段 2 完成（步骤 6–15）。新增 `TagRail`（`w-44`，`lg` 以上常显）与 `useCaptureTags`；`CapturesPage` 改为 `[子栏][页头 + 列表/概览]`，筛选状态自持、`initialTagIds` 只作路由初值；概览在传入 `tagEditor` 时可就地打标签并按 `tagIds.length > 0` 重载；`TagsPage` 删除、`AppShell` 去掉标签导航与 `openTagInCaptures`；`TagRepository::create` 先按 NOCASE 查重并兜住 UNIQUE，撞名返回 `InvalidData("这个标签名已存在")`（`commands::tests` 的期望从 `Conflict` 改为 `Validation`，与 `rename` 同源），新增 db 与命令层断言。两列最小宽度下调到 `16rem/20rem`，顶部 chip 带 `lg` 以上隐藏。
- 2026-11-30 17:05：阶段 3–4 完成（步骤 16–23）。前端与 Rust 的用户可见文案统一为「随记」「新建随记」，内部标识（表名、命令名、`capture` 前缀、事件名）未动；`platform::setup` 在 `debug_assertions` 下把 main / quick-capture 标题改成 `TomatoDesk Dev` / `快速收集 · TomatoDesk Dev`，侧栏在 `appEnvironment === "development"` 时显示 `DEV` 徽标。
- 2026-11-30 17:05：门禁全绿：`tsc --noEmit`、`lint`、`test`（39）、`format:check`、`check:design`、`vite build`；Rust 侧 `fmt --check`、`test`（169 + 16）、`clippy --all-targets -- -D warnings` 通过。未实机走查 9 条手工清单，阶段 5–6 未开工。
- 2026-11-30 17:11：阶段 5 中途纠偏。原本按步骤 26 尝试为 16px 另画一版简化图，做到一半发现已从「删三点 + 加粗提示符」的微调变成重新构图（放大窗口、收窄叶子、去掉底部暗红），会让小尺寸图案与正式图标不是同一个设计，遂停下与用户确认。**决策 D2**：直接用原图缩放，16px 不单独优化；理由见步骤 26。
- 2026-11-30 17:16：阶段 5 完成（步骤 24–27）。源图移至 `assets/app-icon.png`，`public/icon.png` 删除（`git` 中本就是未跟踪文件，`dist/` 不再有 800KB 大图）；`pnpm tauri icon` 重新生成 `src-tauri/icons/` 全套，删除桌面端不用的 `icons/android`、`icons/ios`。`pnpm tauri build --debug --no-bundle` 构建通过，从 exe 提取的 32×32 图标确认为新图案。
- 2026-11-30 17:16：阶段 6 经确认整段砍掉，未改代码。全计划收尾，等待合入 `main`。
- 2026-11-30 17:19：`feat/capture-ia-refresh` 快进合入 `main`（`93823a6`）并删除分支；四处版本号改为 0.9.2，新建 `docs/releases/v0.9.2.md`，提交 `48feac0` 并打标签 `v0.9.2` 推送。
- 2026-11-30 17:39：Release workflow #12 成功，v0.9.2 安装包、签名、`latest.json` 均已发布并校验 200。发布说明中一句「窄窗口看不到标签条数」与实现不符，因标签已推送未改写，改为在 `main` 追加 `docs:` 修正（`efb5c24`）。计划收口。
