# 实施计划：对话页侧栏折叠体验与设置页信息密度

- 状态：已完成（P1–P4）
- 创建日期：2026-12-13
- 最后更新：2026-12-14
- 负责人：—

## 目标

把「展开会话列表」和「收起会话列表」收到同一处视野内并补上展开/收起动画；把设置页里会无限拉长的同步记录和边界模糊的 Router 区块整理成可预期的结构。

## 背景与现状

- 对话页会话侧栏（`features/agent/ChatPage.tsx`）：
  - 收起时展开按钮在顶栏 actions 里，排在 Agent / 模型两个下拉之后（`ChatPage.tsx:267`），等于在窗口最右；
  - 展开时收起按钮在侧栏头部右上角（`ChatPage.tsx:379`）；
  - 两者一个在最左、一个在最右，同一个动作要换手找两次。
  - 侧栏是 `sidebarOpen ? <aside> : null` 条件挂载，宽度没有任何过渡，展开/收起是硬切。
  - 抽屉形态只有 `animate-content-in`（纯淡入），没有位移。
- 设置页（`features/settings/`）：
  - 同步记录渲染后端返回的全部记录，后端上限 20 条（`src-tauri/src/commands/github.rs:166` 的 `list_latest("github", 20)`），每条 40–60px，带 error 行时整块可到 1000px 以上，把下面的区块全推下去。
  - `AgentSection` 一个 section 里依次是：状态行 → provider 卡片 → `RouteChainEditor`（自带 h4）→ orphan 提示 → 保存按钮。两个子块只靠一个 `h4` 分隔，保存又是全局的，看不出「哪些东西属于哪一栏」；orphan 提示还写着「去上面的 Route Chain」。

## 范围

### 包含

- 对话页：收起状态下在内容区左上角（后退/前进按钮下方）新增一个浮动小栏，承载「展开会话列表」与「新对话」；顶栏 actions 里的对应两个按钮撤掉。
- 对话页：侧栏常驻挂载 + 宽度过渡；抽屉补位移进入动画；消息区在收起时给浮动栏让出左边距。
- 设置页：同步记录改为「摘要行 + 默认 3 条 + 可展开全部」，展开后列表自身限高滚动。
- 设置页：Router 拆成「Provider」与「Router Chain」两个带框面板，各自有标题、说明、计数与追加动作；orphan 提示挪进 Router Chain 面板。
- 同步更新 `docs/design/design-language.md` 的组件配方与当天开发日志。

### 不包含

- 不改后端：`list_github_sync_runs` 的 20 条上限与查询保持原样，不加分页参数。
- 不动 Router 的保存/凭据/网关重载逻辑，只重排布局与文案。
- 不把设置页改成左侧子导航。
- 不改 `README.md`，不动 `docs/design/agent-*.md`。

## 实施步骤

### P1 对话页侧栏（提交 `fix(chat)`）

1. [x] 侧栏改为常驻挂载：外层容器宽度 `0 ↔ 14rem` 过渡（`transition-[width] duration-200 ease-layer`），`overflow-hidden`；内层内容固定 `w-56 shrink-0`，只裁切不挤压，动画期间消息标题不会重新换行。收起时容器 `inert` + `aria-hidden`，`border-r` 一并隐藏，避免留一条竖线。
   - 内层固定宽度是关键：宽度过渡时若内层跟着收缩，列表行文字会逐帧重排。
2. [x] 新增 `features/agent/SidebarRail.tsx`：浮动栏 `absolute top-[3px] left-2 z-10 flex flex-col gap-1 rounded-lg border border-border bg-background p-1`，内含两个 28px 图标按钮——「展开会话列表」（`PanelLeft`）、「新对话」（`AddButton`）。顺序与侧栏头部一致（新对话在前、折叠在后，镜像过来即折叠在上）。
   - 顶部位置按步骤 6 的对齐要求定：3px + 1px 上边框 + 4px 内边距 = 8px，与侧栏头部 `py-2` 的 28px 按钮同高；原计划的 `top-2` 会低 5px。
   - 不写投影、不用 `backdrop-blur`：设计语言只允许浮层用模糊，这里靠描边与不透明底立起来。
   - 常驻挂载，收起时 `opacity-100`，展开时 `opacity-0 pointer-events-none` + `inert`，`transition-opacity duration-150`。不条件挂载，避免宽度过渡中途元素闪现。
   - 挂在「banner + 错误条 + 消息列表」的 `relative` 包装层里，不挂页面根节点：无可用 provider 时 banner 会把浮动栏顶下去，而不是被它盖住。
3. [x] 顶栏 actions 删掉 `PanelLeft` 与收起态的 `AddButton`，只留网关状态、两个下拉。保持「任何宽度下『新建对话』入口恰好一个」：展开时在侧栏头部，收起时在浮动栏。
4. [x] `MessageList` 加 `railInset?: boolean`：为真时左内边距用 `pl-12`（原 `pl-5 sm:pl-7` 的左侧部分），并加 `transition-[padding]` 与侧栏同速。窄屏内容区放不下居中列时，消息文字不会从浮动栏底下穿过去。
5. [x] 窄屏抽屉：`index.css` 增加 `--animate-drawer-in`（`translateX(-100%) → 0`，200ms，`--motion-ease-layer`）与对应 `@keyframes`，遮罩沿用 `animate-content-in` 淡入。退出仍瞬时卸载——沿用文件里「只做进入，不做退出」的约定，避免延迟卸载与连点冲突。
6. [x] 收起态下浮动栏与侧栏头部的折叠按钮纵向对齐（同一行高度），让「点这里收起、点那里展开」落在同一视野的相邻位置。

### P2 同步记录（提交 `fix(settings)`）

7. [x] 新增 `features/settings/syncRuns.ts`：`summarizeRuns(runs, limit = 3)` 返回 `{ latest, total, visible, hidden, hiddenCount, failed }`。
   - `visible` = 最近 `limit` 条非成功记录（`failed` / `running`）先占名额，剩余名额用最近的成功记录补齐，总数不超过 `limit`；`hidden` 为其余记录。`latest` 是最近一条（不论状态），`failed` 表示存在非成功记录。实现口径优先于最初草案的「各取 limit 条再合并」。
   - 纯函数 + 单测：空数组、全成功、含较旧失败、全部失败、20 条、自定义 limit、同时间戳稳定性、脏时间戳共 8 条。仓库没有 jsdom，沿用 `routerDraft.test.ts` / `inboxActions.test.ts` 的路子。
8. [x] `GithubTokenSection` 的同步记录改为：
   - 头部摘要行：`最近一次：成功 · 12-13 18:02` + 右侧 `共 20 条`，状态词沿用现有成功/失败/进行中配色；
   - 默认渲染 `visible`；其余收进 `<details>`，summary 写「查看全部 N 条」；
   - 展开后的列表自身 `max-h-56 overflow-y-auto`，无论多少条都不再拉长页面。
9. [x] 保留原有 `runs.length === 0` 的空态文案。

### P3 Router 分栏（提交 `refactor(settings)`）

10. [x] `Section` 增加可选 `bordered` / `count` / `action` 组合：`bordered` 时渲染 `rounded-xl border border-border p-4`，`count` 渲染成标题右侧的 `font-mono text-xs`。默认值保持现状，其余 section 零改动。
11. [x] `AgentSection` 拆成两块面板：
    - 顶部共享区不变：`Router` 标题、启动/停止、状态（模式/端口/detail/路径）、消息与解析错误；
    - 面板 A「Provider」：说明「上游地址与密钥，一个 provider 暴露一组模型」、计数「N 个」、动作「添加 provider」；
    - 面板 B「Router Chain」：说明「模型名 → provider 链，按顺序尝试」、计数「N 条路由」、动作「加一条路由」；
    - 底部共享区不变：保存 / 打开配置文件 / 放弃修改 + 原始 TOML。
12. [x] orphan 提示从两栏之间挪进面板 B 底部（问题就是「没被任何链引用」，修法就在 B），文案由「去上面的 Route Chain」改为「把这些 id 加进某条链」。
13. [x] 保存按钮旁补一句「一次保存同时写入两个面板」，避免分栏让人以为能分开存。
14. [x] 不做左右两栏：`ProviderCard` 内部的 `xl:grid-cols-12` 在窄列里会挤坏，要放宽 `max-w-3xl` 并重排栅格，收益只是少滚一屏。

### P4 文档与日志

15. [x] `docs/design/design-language.md`：组件表补浮动栏与带框面板的配方；「页面结构」补一句「对话页侧栏收起后由浮动栏承担入口」。
16. [x] 当天的 `docs/development-logs/2026-12-13.md` 追加记录，本计划状态行与步骤勾选同步更新。

## 涉及文件与模块

- `src/features/agent/ChatPage.tsx`：侧栏常驻挂载、宽度过渡、顶栏 actions 精简、消息区包装层。
- `src/features/agent/SidebarRail.tsx`（新增）：收起态的浮动入口栏。
- `src/features/agent/MessageList.tsx`：`railInset` 左边距。
- `src/styles/index.css`：`--animate-drawer-in` 与关键帧。
- `src/features/settings/syncRuns.ts`（新增）、`syncRuns.test.ts`（新增）。
- `src/features/settings/sections/GithubTokenSection.tsx`：摘要行、3 条 + 展开。
- `src/features/settings/Section.tsx`：`bordered` / `count` 可选 props。
- `src/features/settings/AgentSection.tsx`：两块面板、orphan 位置与文案、保存说明。
- `docs/design/design-language.md`、`docs/development-logs/2026-12-13.md`。

## 验证方式

- 每个提交前：`pnpm lint`、`pnpm test`、`pnpm build`、`pnpm check:design`、`pnpm format:check`、`git diff --check` 全绿。
- 对话页人工验收（`pnpm dev`，宽屏 1280 / 窄屏 900）：
  - 收起：浮动栏出现在消息区左上角，与侧栏头部折叠按钮同一行高；展开后浮动栏淡出且不可 Tab 聚焦。
  - 动画：宽度 200ms 内连续变化，期间消息文字不重排换行；收起后 Tab 键不会进入隐藏的会话列表。
  - 窄屏：抽屉从左滑入，Esc 与遮罩可关，关闭后浮动栏出现。
  - 「新对话」在两种状态下都恰好一个入口。
- 设置页人工验收（`?preview&view=settings`）：
  - 同步记录默认 3 条，`<details>` 展开后整块高度不超过 `max-h-56`；失败记录始终可见。
  - Router 两块面板边界清晰，orphan 提示出现在 Router Chain 面板内。
- P3 是纯结构重排：原计划是改动前后各导一次 `?preview&view=settings` 的 DOM 做比对，但该预览下 Router 区没有 agent fixtures（直接显示 `IPC request failed`，面板渲染不出来），实际改为用无头 Edge 注入 `__TAURI_INTERNALS__.invoke` mock（3 provider / 2 route 的配置）后检查真实 DOM：两栏计数、orphan 位置、保存提示与 900px 下无横向溢出。
- 系统开启「减少动态效果」时：宽度、抽屉、浮动栏均无过渡（`index.css` 末尾已全局压到 0.01ms）。

## 风险与回滚

- 风险：宽度过渡每帧都会让消息列表重排，几百条的长会话在 WebView2 上可能掉帧。先按 200ms 落地，实测掉帧降到 120ms；仍不行改用 `grid-template-columns` 过渡（布局成本相同，但只动一列）。
- 风险：浮动栏盖住消息内容。用 `railInset` 让出左边距兜底；无可用 provider 时 banner 会把浮动栏顶下去，属可接受的位移。
- 风险：`inert` 在旧 WebView2 上不生效。Tauri 2 依赖 evergreen WebView2（Chromium ≥ 102），可接受；兜底再加 `tabIndex={-1}` 与 `aria-hidden`。
- 风险：`Section` 加 props 影响其余 section。新 props 全部可选且默认关闭，`SettingsPage` 其余调用点不改。
- 回滚：三个提交彼此独立，逐个 `git revert` 即可；不涉及数据迁移与后端契约。

## 完成标准

- [x] 对话页展开/收起按钮位于同一视野的相邻位置，宽度过渡与抽屉滑入动画可见。
- [x] 同步记录区块高度不再随记录条数增长。
- [x] Router 区两个面板边界清晰，orphan 提示位置与文案与新结构一致。
- [x] 全量检查命令通过，设计文档与开发日志已补齐。

## 进度记录

- 2026-12-13：计划创建，待执行。
- 2026-12-13：P1 完成。侧栏改常驻挂载 + 200ms 宽度过渡，新增 `SidebarRail` 浮动栏（`top-[3px]` 与侧栏头部折叠按钮实测同高，中心均在 62px），顶栏撤掉侧栏与新对话入口，`MessageList` 加 `railInset`，`index.css` 补 `--animate-drawer-in`。`pnpm lint` / `test` / `build` / `check:design` / `format:check` 与 `git diff --check` 全绿；无后端时用 `?view=agent` + 无头 Edge 走查了展开、收起、过渡中间帧、窄屏抽屉四种状态。`design-language.md` 已补浮动栏配方与页面结构一句；带框面板配方留到 P3 一起写。
- 2026-12-13：P2 完成。新增 `syncRuns.ts`（`summarizeRuns` / `sortRuns`）与 8 条单测；同步记录改为摘要行 + 默认 3 条（非成功优先）+ `<details>` 展开，展开列表 `max-h-56` 内部滚动。为走查「超过 3 条」的形态，`fixtures.ts` 的 `syncRuns` 从 3 条扩到 12 条（含 2 条失败）。`?preview&view=settings` 实测：默认 3 条且两条失败都在、`查看全部 12 条` 折叠、展开后列表 224px 高、内部可滚。
- 2026-12-13：P3 完成。`Section` 增加可选 `bordered` / `count`（默认关闭，其余 section 零改动）；`AgentSection` 的 Provider 与 Router Chain 拆成两块描边面板，各自带说明、计数与追加动作，orphan 提示移进 Router Chain 并改为「把这些 id 加进某条链」，保存按钮旁注明「一次保存同时写入两个面板」。`RouteChainEditor` 去掉自带的 h4 与加号，改由面板提供。用注入 IPC mock 的无头 Edge 实测：两栏计数为「3 个 / 2 条路由」、orphan 提示落在 Router Chain 面板内、900px 下 `scrollWidth == clientWidth` 无横向溢出。
- 2026-12-13：P4 完成。`design-language.md` 的组件表已补 `SidebarRail` 与 `Section bordered` 两条配方，「页面结构」补了侧栏浮动栏与 section 内分栏两句；开发日志按 P1/P2/P3/P4 四段记录；计划状态与全部步骤勾选已同步。
- 2026-12-14：收尾对账。步骤 7 的 `summarizeRuns` 规则与验证方式里的 P3 走查手段按实现改写（原描述是最初草案，与落地代码不一致）；未实测项仍是长会话下的宽度过渡帧率（需真实 Tauri 窗口）。提交记录：`c00d39a` 计划、`379158e` P1、`e685660` P2、`bb62ae1` P3、`4260dd7` P4，随 v1.1.1 发布。
