# 实施计划：随手记详情页、删除、标签体系与收件箱已读修正

- 状态：阶段 0–5 已完成并随 v0.9.1 发布（未实机验收）
- 创建日期：2026-11-30
- 最后更新：2026-11-30
- 负责人：AbelTomato

## 目标

把随手记从「一个列表 + 一个什么都能塞的右栏」补成列表 / 概览 / 详情三层，补上硬删除与多选批量操作，让标签从「能打」变成「能筛、能管」，并修掉收件箱忽略后仍计为未读的问题。

## 背景与现状

- `CaptureRepository::delete` 已存在，但 `commands/captures.rs` 没有对应命令、`lib.rs` 未注册，前端无入口；误采集只能归档。
- `update_capture` 后端与 `api.ts` 都有实现，但 UI 从未调用，标题与备注实际不可改；且仓储注释明确「body 只由同步或回源写入」，正文编辑需要放开这条约束。
- `CaptureSummary` 不带标签，`listTags` 不返回计数，列表无法显示标签也无法按标签筛选。
- 收件箱 `Dismiss` 只写 `triaged_at`，不写 `read_at`；而 `counts.unread` 按 `read_at IS NULL` 统计且包含已处理行，导致忽略后未读数不减。前端「自动切下一条」实为 `selectedId` 失效后回落到 `messages[0]`，并非真正相邻推进。

## 范围

### 包含

- 收件箱：忽略即已读（本地 + 远端回写 + 前端乐观更新），选中推进按原索引取下一条。
- 随手记：硬删除（单条两步确认 + 多选批量）、批量归档、选择态。
- 随手记：整页详情（可编辑、显式保存）与右栏概览分离；搜索结果复用同一套正文加载。
- 标签：`CaptureSummary.tags`、多选 AND 筛选、带计数列表、重命名 / 合并 / 删除。
- 标签：独立「标签」导航页，卡片墙形态，点标签跳转随手记并带筛选。

### 不包含

- 回收站 / 删除撤销（已确认不做）。
- 标签颜色、树形层级、自动按域名打标签。
- 标签页右列就地筛选（已选 B 形态：索引 + 跳转）。
- 批量打标签、批量改类型。

## 实施步骤

### 阶段 0：收件箱忽略即已读（独立提交，最小改动）

1. [x] `inbox_message.rs` 的 `Dismiss` 分支同时写 `read_at = COALESCE(read_at, '<now>')`。
2. [x] `application/inbox/mod.rs` 的 `sync_read_back` 把 `Dismiss` 并入 `Read` 分支，远端也标已读。
   必须与第 1 步同批：`remove_unread()` 按 `read_at IS NULL` 清队列，只写入队不改 `read_at` 会被自己清掉。
3. [x] `InboxPage.tsx` 的 `applyLocally` 在 dismiss 分支补 `readAt`，避免 reload 前计数闪回。
4. [x] 选中推进记住原索引，列表更新后取 `min(index, len - 1)`；`nextAfterRemoval` helper 抽取留到阶段 4 步骤 29，与删除一起复用。
5. [x] 补 db 测试：忽略后 `counts.unread` 减一、`read_back` 有对应行、`remove_unread` 不清掉它。

### 阶段 1：标签数据层

6. [x] 新增迁移 `0011_capture_tags_index.sql`：`CREATE INDEX IF NOT EXISTS capture_tags_tag ON capture_tags(tag_id)`。
7. [x] 领域层新增 `TagRef { id, name }`、`TagWithCount { id, name, count }`，`CaptureSummary` 增加 `tags: Vec<TagRef>`（默认空）。
8. [x] 仓储新增：
   - `tags_for(ids: &[String])`：一条 `IN (...)` 批量回填，chunk 500，禁止逐行查询；
   - `list_with_counts()`：`tags LEFT JOIN capture_tags GROUP BY`；
   - `rename(id, name)`：撞名返回 `InvalidData`，命令层提示「已存在，可合并」；
   - `merge(from, into)`：事务内 `INSERT OR IGNORE` 关联到目标标签后删旧标签；
   - `delete(id)`：`capture_tags` 由 CASCADE 清理。
9. [x] `CapturePageQuery` 增加 `tag_ids: Vec<String>`，SQL 在 cursor 条件之前逐条追加
   `AND EXISTS (SELECT 1 FROM capture_tags ct WHERE ct.capture_id = captures.id AND ct.tag_id = ?)`。
   不用 `GROUP BY HAVING COUNT(DISTINCT)`：会破坏键集分页的单行比较，计数与分页还要各写一遍条件。
10. [x] `page()` 在同一个 `with_connection` 闭包内回填标签（不能嵌套调用 `with_connection`，会等锁）。
11. [x] 新增命令并注册：`list_tags_with_counts` / `rename_tag` / `merge_tags` / `delete_tag`；`ListCapturesPageInput` 增加 `tagIds`。
12. [x] `api.ts` 补类型与调用；`src/lib/api.ts` 的 preview 数据与 `dev/fixtures.ts` 同步补 `tags`，否则 dev 预览会因缺字段报错。

### 阶段 2：列表、筛选带与选择态

13. [x] `CapturesPage` 页头下方加标签筛选带：按 count 降序取前 10，可展开；多选，选中集合 `Set<string>`，再次点击取消。
14. [x] 列表行渲染标签 chip：最多 3 个，超出显示 `+n`。
15. [x] 选择态：`Set<string>`，行首复选框、`Shift` 连选、`Cmd/Ctrl+A` 全选已加载项；顶部批量条提供「归档 / 取消归档 / 取消选择」。删除按钮与命令、确认流程一并放到阶段 4。
16. [x] 新增 `archive_captures(ids, archived)` 命令与事务仓储批量方法，单条路径复用。
17. [x] 全选只覆盖已加载分页（键集分页没有总数，本次不做「全选所有匹配」），操作栏显示「已选 N 条」。

### 阶段 3：详情页与全字段编辑

18. [x] 拆分组件：`CapturePane`（右栏概览：来源、时间、标签、摘要，只读）/ `CaptureDetailPage`（整页，可编辑）；`CapturesPage` 内部用 `selectedId` 切换，不改 `AppShell` 路由。
19. [x] 抽取 `useCaptureBody(id)`，删除 `CapturesPage` 与 `SearchPage` 各写一遍的正文加载与事件监听；`SearchPage` 右栏改用只读 `CapturePane`。
20. [x] 正文渲染分两路：`kind = note` 走 `Markdown`；`kind = link` 保持 `whitespace-pre-wrap`（抓取结果是纯文本，硬渲染会吃掉缩进）。
21. [x] 编辑：显式保存。维护 `draft` 与 `dirty`，顶部显示「保存 / 放弃」，`Cmd+S` 保存；切走或按 Esc 时若有脏状态，拦截一次确认。
22. [x] `update_capture` 放开 `body`：DTO、application、仓储 UPDATE 增加 body，并改写「body 只由同步写入」的注释。
    **决策点 D1**：链接类正文是否可编辑。回源补全会覆盖手写正文，默认方案是 `note` 可编辑、`link` 正文只读；若要求都放开，需增加 `body_source` 字段并在回源时跳过。
23. [x] `kind` / `url` 只读：改 kind 会切换渲染路径，改 url 语义上等于换了一条记录且要重抓。
24. [x] 摘要与正文的关系：保存正文后 `summary` 不自动重算。**决策点 D2**：保留旧摘要并在 UI 标注，或清空摘要触发重新补全。默认取前者（不引入隐式网络请求）。

### 阶段 4：删除

25. [x] 仓储 `delete_many(ids)`：事务内按 200 一批 `DELETE`，返回实际删除数。
26. [x] 命令 `delete_captures(ids) -> { deleted }`，单条即 `len == 1`，注册到 `lib.rs`。
27. [x] 详情页底部危险区：点击后按钮变「确认删除」并出现「取消」，再点才执行；不用定时器，切页 / Esc / 换选中即复位。
28. [x] 批量删除：批量条把按钮文案就地换成「删除 N 条？」，再点确认，不弹 modal。
29. [x] 删除后选中迁移：复用 `nextAfterRemoval`，取原位置的下一条，越界取最后一条。

### 阶段 5：标签导航页

30. [x] `AppShell` 的 view 增加 `tags`，左侧导航加「标签」项。
31. [x] `TagsPage`：卡片墙（标签名 + 计数），顶部过滤框，空态引导去随手记打标签。
32. [x] 点卡片 → 切到 `captures` 并带上 `tagIds`（`AppShell` 持有该状态，与 `repoId` 同级），页头筛选带显示已选标签。
33. [x] 卡片 `⋯` 菜单：重命名 / 合并到… / 删除；重命名撞名时就地提示「已存在，合并到它？」。
34. [x] 删除标签后停留原页，卡片消失，计数与筛选带同步刷新。

## 涉及文件与模块

- `src-tauri/migrations/0011_capture_tags_index.sql`：新增 `tag_id` 索引。
- `src-tauri/src/domain/tag.rs`、`domain/capture.rs`：`TagRef` / `TagWithCount` / `CaptureSummary.tags`。
- `src-tauri/src/infrastructure/db/repositories/tag.rs`：计数列表、重命名、合并、删除。
- `src-tauri/src/infrastructure/db/repositories/capture.rs`：`tag_ids` 筛选、标签回填、`delete_many`、`archive_many`、update 增加 body。
- `src-tauri/src/infrastructure/db/repositories/inbox_message.rs`、`application/inbox/mod.rs`：忽略即已读与回写入队。
- `src-tauri/src/commands/{tags,captures}.rs`、`commands/dto.rs`、`lib.rs`：新命令、DTO 字段、注册。
- `src/lib/api.ts`、`src/features/dev/fixtures.ts`：前端类型、调用与预览数据。
- `src/lib/selection.ts`：`nextAfterRemoval`，收件箱与随手记删除后的选中落点共用。
- `src/features/captures/{CapturesPage,CapturePane,CaptureDetailPage,shared,useCaptureBody}.tsx|ts`：三层结构与编辑。
- `src/features/inbox/InboxPage.tsx`：乐观更新与选中推进。
- `src/features/search/SearchPage.tsx`：改用 `CapturePane` 与公共 hook。
- `src/features/tags/TagsPage.tsx`、`src/features/tags/shared.ts`、`src/app/AppShell.tsx`：标签导航页（卡片墙、就地管理）、过滤与撞名工具、导航入口与标签筛选状态。

## 验证方式

- `cargo test`（重点：忽略后计数、标签 AND 筛选与分页、合并标签的唯一名冲突、批量删除的级联清理）。
- `cargo clippy --all-targets`、`pnpm tsc --noEmit`、`pnpm build`。
- 用 v0.9.0 的真实库跑一次迁移，确认 `tags` / `capture_tags` 数据完好、索引生效（`EXPLAIN QUERY PLAN` 走 `capture_tags_tag`）。
- 手工路径：忽略一条邮件 → 未读数立即减一、选中的是原位置下一条；给一条随手记打三个标签 → 列表行显示、多选其中两个 → 结果取交集；删除当前详情 → 落到下一条。

## 风险与回滚

- 风险：`CaptureSummary` 新增必填字段会让 preview mock 与旧 JSON 反序列化失败，必须同批更新 `fixtures.ts`。
- 风险：`update_capture` 是整行覆盖语义，两个入口同时打开同一条会互相覆盖；显式保存 + 保存前重读可降低概率，本次不做版本号乐观锁。
- 风险：多标签 `EXISTS` 在无索引时全表扫，靠阶段 1 的索引兜底。
- 风险：硬删不可逆，靠两步确认控制；批量删除必须显示条数。
- 回滚：阶段 0 独立提交，可单独 revert；迁移只加索引，可安全删掉；前端按阶段提交，任一阶段可单独回退。

## 完成标准

- [ ] 忽略一条后未读数立即减少，且远端（GitHub / 邮件）同步后不复活。
- [x] 随手记可删除、可多选批量归档与删除，删除后选中落到相邻项。
- [x] 详情页可改标题、备注、摘要（及笔记类正文），显式保存，脏状态有拦截。
- [x] 标签可按多选 AND 筛选，列表行可见标签，标签页可重命名 / 合并 / 删除（未实机验收）。
- [x] 开发日志与 `docs/releases` 记录本次变更（`docs/releases/v0.9.1.md`，随标签 `v0.9.1` 发布）。

## 进度记录

- 2026-11-30：形成计划，等待确认后开工。
- 2026-11-30 10:23：阶段 1（步骤 6–12）完成并勾选。核对结论：迁移 0011 与注册、领域类型、TagRepository 五个方法、AND 筛选与 `page` 回填、四个命令与 `api.ts`/`fixtures` 此前已落地但未提交；本轮只补未完成部分：
  - `search()` 复用同一连接批量回填标签（此前搜索结果的 `tags` 恒为空，与 `decode_summary` 注释不符）；
  - 撞名 `InvalidData` 改为可直接展示的中文合并提示「这个标签名已存在，可合并到它」，命令层透传；
  - 迁移 11 同步两处测试断言（`migration_count`、`migrated_to` 从 10 改 11）；
  - 修回 `db/tests.rs` 里 `repo_workspace_upserts_threads_releases_and_counts_by_relation` 被误删的 `db` / `repos` 定义（此前 `cargo test` 无法编译）；
  - `fixtures.pageFor` 按 `tagIds` 做 AND 筛选，与后端一致；
  - 新增 5 个测试（db 3 / commands 2）：AND 筛选与键集分页、列表与搜索的标签回填、计数/改名/合并/级联、索引 `EXPLAIN QUERY PLAN`、四个命令与 DTO 校验。
  - 实现偏离：`load_for_captures(connection, ids)` 需复用调用方连接，故不是独立的 `tags_for(ids)`；写命令 `renameTag` / `mergeTags` / `deleteTag` 与既有 `createTag` / `setCaptureTags` 一样不接 preview mock，读接口 `listTagsWithCounts` 已接。
  - 验证：`cargo fmt` / `cargo test`（161 + 16 通过）/ `clippy --all-targets -D warnings` 干净；`tsc --noEmit` / `pnpm lint` / `format:check` / `vitest 24` / `build` 全绿。
- 2026-11-30 11:13：阶段 2（步骤 13–17）完成并勾选。新增按标签计数排序的前 10 项筛选带与展开、多标签 AND 筛选、列表标签 chip（最多 3 个及 `+n`）、行选择 / Shift 连选 / `Cmd/Ctrl+A` 已加载结果全选，以及事务式批量归档 / 取消归档命令；单条归档复用批量仓储路径。全选只覆盖当前已加载且匹配筛选的记录。用户确认删除入口、命令和确认流程留到阶段 4。
  - 验证：Windows Cargo `fmt --check`、`test`（163 + 16 通过，1 个手工邮箱用例忽略）、`check --all-targets`、`clippy --all-targets -- -D warnings` 均通过；`pnpm lint`、`test`（27 项）、`build`、`format:check`、`check:design` 均通过。
  - 注意：构建仍提示单个 JS chunk 超过 500 kB；Cargo 提示 `imap-proto v0.10.2` 有未来 Rust 兼容性告警。自动检查未替代真实桌面预览与客户端验收。
- 2026-11-30 11:20：阶段 2 功能与对应计划/日志已提交为 `9fd596b`（`feat(capture): add tag filtering and bulk archive`），尚未推送。
- 2026-11-30 11:51：阶段 3（步骤 18–24）完成。新增只读 `CapturePane` 与整页 `CaptureDetailPage`，详情通过 `CapturesPage` 内部状态进入，不改 `AppShell`；抽取 `useCaptureBody(id)` 并由搜索和概览共用；笔记正文按 Markdown 渲染，链接正文保留纯文本换行。详情支持标题、摘要、备注和笔记正文编辑、显式保存 / 放弃、`Cmd/Ctrl+S`，以及返回 / Esc 的脏状态确认；`kind` / `url` 只读。D1 采用笔记正文可编辑、链接正文只读，并在后端限制最终类型不是 `note` 时不写正文；D2 保留旧摘要并在编辑页标注。
  - 新增仓储正文更新断言、完整草稿 dirty 测试、链接正文只读命令测试；独立审查发现并修复 Note→Link 同次更新覆盖正文的边界。
  - 验证：Windows Cargo `fmt --check`、`test`（164 + 16 通过，1 个手工邮箱用例忽略）、`check --all-targets`、`clippy --all-targets`；前端 `tsc --noEmit`、`lint`、`test`（28 项）、`build`、`format:check`、`check:design` 均通过。
  - 注意：`pnpm build` 仍提示 JS chunk 超过 500 kB；Cargo 提示 `imap-proto v0.10.2` future-incompat。开发版已启动，但保存和脏状态交互尚未手工验证，也无客户端验收。
- 2026-11-30 12:34：阶段 3 实机反馈与复审收尾（非新增步骤）。修复列表行 `pl-10` 未被 Tailwind 生成导致复选框压住标题（改 `cn(...)` + `check:design` 防回归规则）、后端标题/摘要归一化与正文长度校验、`?preview` 保存链路 mock、正文事件超时兜底、详情页脏状态基准/保存冲突确认/effect deps/summary 字段收敛/Markdown baseUrl、Shift 连选类型。全量门禁通过（Cargo 166 + 16、前端 28），代码仍未提交、未实机验收。阶段 4–5 与 `nextAfterRemoval` 仍未开工。详见当天开发日志 `##12:34:45-stage3-review-fixes`。
- 2026-11-30 14:40：阶段 4（步骤 25–29）完成并勾选。仓储 `delete_many` 与归档共用 200 一批的事务写法和 id 去重（`ARCHIVE_ID_CHUNK` 改名 `BATCH_ID_CHUNK`）；`delete_captures` 命令回 `{ deleted }` 并注册；`DeleteCapturesInput` 与归档抽出同一套 id 规范化。前端 `nextAfterRemoval` 放在 `src/lib/selection.ts`，收件箱与随手记共用；列表批量条「删除 → 删除 N 条？」两步确认，详情页底部危险区「删除这条 → 确认删除 / 取消」，Esc 先撤确认再退出、改草稿即复位确认态。**决策点 D3**：详情页删除成功后回列表并选中原来的下一条，不在详情内直接换到下一条。
  - 验证：Windows Cargo `fmt --check`、`test`（168 + 16 通过，1 个手工邮箱用例忽略）、`check --all-targets`、`clippy --all-targets`；前端 `tsc --noEmit`、`lint`、`test`（31 项）、`build`、`format:check`、`check:design` 均通过。
  - 注意：批量删除未接 preview mock（与归档等写命令一致），`?preview` 下点删除仍会报错；删除没有上限校验（与归档一致），跨页全选后一次提交的 ids 数量不受 200 限制，仅在仓储层分块。未实机走查、无客户端验收，代码未提交。
- 未完成：阶段 5 标签导航页；阶段 4 删除尚未实机走查与客户端验收。阶段 3 开发版的保存 / 脏状态交互同样仍待手工验证。
- 2026-11-30 14:50：阶段 5（步骤 30–34）完成并勾选。新增 `src/features/tags/TagsPage.tsx` 与 `shared.ts`：卡片墙按次数降序、顶部过滤框、空态引导；卡片 `⋯` 就地展开「重命名 / 合并到… / 删除」，同一时间只展开一张，重命名先在本地按名字（不区分大小写）判重，撞名直接给出「合并到它」的引导（不打一次必然失败的往返，后端仍兜并发改名），删除是就地两步确认。`AppShell` 的 view 与左导航增加 `tags`，并把已选标签上提为 `captureTagIds`（与 `repoId` 同级）：点卡片切到随手记并带上该标签，普通导航进入随手记时清空。`CapturesPage` 改为受控接收 `tagIds` / `onTagIdsChange`，空结果按「标签且」给出清除入口；`?view=captures&tag=<id>` 可作为走查入口。
  - 实现偏离：`renameTag` / `mergeTags` / `deleteTag` 在 preview 模式接了一份就地 mock（`fixtures.tagCountsFor` 等），与阶段 4「写命令不接 mock」不同——标签页的主交互就是这三个操作，不接就走查不了；改名后 `captures[].tags` 与 `captureTags` 一并更新，计数现算。
  - 验证：`tsc --noEmit`、`lint`、`check:design`、`format:check`、`test`（39 项，新增 8 项标签工具用例）、`build` 均通过。构建仍有 chunk > 500 kB 的既有提示。
  - 注意：未实机走查卡片展开、改名撞名合并、删除后计数；无客户端验收，代码未提交。
- 2026-11-30 15:58：v0.9.1 已发布。发布说明 `docs/releases/v0.9.1.md` 按 v0.9.0 结构写好并逐条对照代码校对；版本号四个文件（`package.json` / `tauri.conf.json` / `Cargo.toml` / `Cargo.lock`）对齐 0.9.1，标签 `v0.9.1` 指向 `d590522`，Release workflow 成功（18m 44s），产物与 `latest.json` 已校验。分支 `feat/capture-tags-detail` 合并后删除。完成标准里「开发日志与 `docs/releases` 记录」已勾选；「忽略后未读数立即减少」仍需实机验收。
