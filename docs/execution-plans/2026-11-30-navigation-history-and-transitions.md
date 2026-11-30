# 实施计划：导航历史、固定顶栏与页面转场

- 状态：已完成（阶段 1–5 全部实施）
- 创建日期：2026-11-30
- 最后更新：2026-11-30
- 负责人：AbelTomato

## 目标

给主内容区加一条固定的 40px 顶栏，承载浏览器式的后退 / 前进 / 面包屑与当前页主操作；把散在三处的导航状态收敛成一条内存历史栈；把随记详情从「整页替换」改成「覆盖层」，让列表不再被卸载；并给层级切换、视图切换与内容替换补上克制的转场动画。

## 背景与现状

### 用户反馈的两个现象

1. 随记详情页滚到中部后，页内的「返回列表」按钮已经滚出视口，必须手动滚回顶部才能返回。
2. 页面切换几乎没有任何过渡，视觉上生硬。

### 代码层面的根因

- **按钮在滚动区内**：`CaptureDetailPage` 的返回按钮位于 `overflow-y-auto` 容器内部的 `article > header`（`src/features/captures/CaptureDetailPage.tsx:182`、`:184`），滚动即消失。同处滚动区的还有「保存 / 放弃」（`:191-200`），改长文时同样够不着。
- **列表被卸载**：`detailOpen` 为真时 `CapturesPage` 直接整体 `return` 掉两栏布局（`src/features/captures/CapturesPage.tsx:565`），列表 DOM 随之销毁。返回时列表重新挂载，`scrollTop` 归零、`IntersectionObserver` 重建（`:262`），用户看到的就是「回到最上面」。**这是第二个现象之外、用户尚未明确指出但同属一类的问题。**
- **导航状态三处分散**：`AppShell` 持有 `view / repoId / threadId / inboxMessageId`（`src/app/AppShell.tsx:76-80`），`CapturesPage` 持有 `detailOpen`（`:73`），`RepoDetail` 持有 `openThreadId`（`src/features/repos/RepoDetail.tsx:803`）。三者各管一段，没有任何结构知道「上一页是什么」，因此前进后退无从实现。
- **没有历史概念**：`AppShell.navigate`（`:140`）是纯赋值；「待办 → 查看原消息」`openInboxMessage`（`:157`）单向跳转，无回程路径。
- **已有一处正确范本**：`RepoDetail` 打开线程详情时用覆盖层 + `inert`，底层不卸载（`RepoDetail.tsx:886-888`）。随记应照此模式改造。
- **动画近乎为零**：全项目仅有 `transition-colors` 与骨架屏的 `animate-pulse`，无任何层级或视图切换过渡。

### 已确认的设计取向

经过两轮讨论确认：自建内存栈（不用 `window.history`，也不引 react-router）；侧边栏切换 `replace` 栈顶；详情覆盖层；保存上移顶栏且**删除所有页内返回入口**；顶栏 40px；引入 `lucide-react`；不做键盘快捷键与鼠标侧键；转场明确但克制，只做进入、不做退出；不实现滚动记忆。

## 设计定稿

### D1 自建内存栈，不接管 `window.history`

`pushState` 产生的回退无法拦截。用户按 Alt+← 时页面已经切走，只能在事后回退再前进，会闪一下，而详情页的未保存草稿此时已经丢了。自建栈可以在 `pop` 之前同步执行守卫（`window.confirm` 或自定义弹层），这是本方案唯一的硬性理由。

代价与取舍：URL 不随导航变化，刷新后回到初始路由；`?view=` 仍只作为走查入口保留。

### D2 侧边栏 `replace` 栈顶，进入详情才加深栈

- `push`：开新的一层，后退可回到原处。用于「列表 → 详情」「仓库 → 线程」「待办 → 查看原消息」。
- `replace`：改写当前栈顶，不产生新节点，也不改变栈深度。用于侧边栏切换与两栏内的选中变化。

推演：初始 `[随记]`，点详情 push 成 `[随记, 详情A]`；此时点侧边栏「待办」replace 栈顶成 `[随记, 待办]`，后退直接回随记列表。连续点五次侧边栏栈深仍为 2，不会累积。

采用 `replace` 而非「重置整个栈」的理由：从搜索页命中一条随记（`[搜索, 详情A]`）后切到侧边栏「随记」，`replace` 会得到 `[搜索, 随记]`，后退可回搜索页，这比直接清空历史更符合用户预期。

### D3 随记详情改覆盖层，列表不卸载

照 `RepoDetail.tsx:886-888` 的结构：外层 `relative`，底层两栏加 `inert`，详情作为覆盖层盖在上面。

收益：返回时滚动位置、分页进度、筛选与选中状态天然保留，整个方案不需要任何 `scrollTop` 记忆与恢复逻辑。

必须同时处理：`inert` + `aria-hidden`；`Ctrl+A` 全选逻辑要排除被盖住的列表（`CapturesPage.tsx:321` 的 `selectAllLoaded`）。

### D4 顶栏承载导航与主操作，删除页内返回入口

顶栏左侧 `← →` 与可点面包屑，右侧为页面主操作插槽。已确认：详情页内「返回列表」与「保存 / 放弃」全部移除，仅保留顶栏入口。

风险已接受：顶栏渲染异常时用户会被困在详情页。缓解方式是 `Esc` 仍然触发 `pop`（沿用 `CaptureDetailPage.tsx:159` 的既有逻辑）。

### D5 顶栏规格

40px 高、`border-b`、不透明 `bg-background`（不引入 `backdrop-blur`，设计检查脚本限定模糊只用于浮层）。窄屏 `sticky top-0 z-20`，`lg` 以上作为 `flex` 固定行。

图标用 `lucide-react` 的 `ArrowLeft` / `ArrowRight`，16px、`strokeWidth={1.75}`（默认 2 在 16px 下发粗，与项目 1px 描边风格不符），按钮 28px 见方。

### D6 动画参数

| 场景 | 参数 |
| --- | --- |
| 进入详情（覆盖层） | `translateX(24px) + opacity 0` → `0 / 1`，200ms，`cubic-bezier(0.32,0.72,0,1)` |
| 视图切换 | `opacity 0 + translateY(6px)` → `1 / 0`，160ms，`ease-out` |
| 内容替换（换 Pane 条目、换 Tab 分组） | 120ms 纯淡入 |

底层不做 `scale`，避免文字发虚与「像手机 App」的观感。

### D7 只做进入动画，不做退出

退出动画必须延迟卸载，而这 200ms 内可能发生连点、守卫拦截、后台事件改数据，全是竞态。先用一版观察，确实突兀再补。

### D8 不实现滚动位置记忆

列表因不卸载而天然保留；详情每次 `forward` 都会重新挂载并重新拉取正文，恢复到旧位置意义不大。

### D9 标题与计数上移到面包屑

看到 40px 顶栏的实际占用后确认：六个视图页内的 `h2` 标题与旁边的计数全部移除，改为 `title` + `meta` 注册到顶栏（标题常规字重、计数等宽小字），页头只留控件与说明文字。机制是 `ToolbarProvider` + `useToolbarSlot`：页面用 layout effect 注册，卸载时清空，依赖只取 `title` / `meta` 两个原始值，避免每次 render 新建对象造成重复提交。

配套调整：待办的「刷新」从独占一行改到 `Tabs` 的 `trailing`；仓库页与设置页的说明文字与按钮并成一行；搜索框在随记与搜索页改为左对齐。详情页标题不在本步处理——随记详情在阶段 3 的插槽里做，仓库 / 线程详情要等阶段 2 的栈能表达层级，嵌套注册（父页与覆盖层同时挂载）需要栈化后再接。

## 范围

### 包含

- 新增 40px 固定顶栏（后退 / 前进 / 可点面包屑 / 主操作插槽）。
- 导航状态收敛为单一 reducer 与内存栈，覆盖 view / 随记详情 / 仓库详情 / 线程详情 / 收件箱定位五种条目。
- 侧边栏 `replace`、进入详情 `push`、程序跨视图跳转 `push`。
- 随记详情改覆盖层，加 `inert`。
- 保存 / 放弃上移顶栏，删除页内返回入口。
- 进入详情、视图切换、内容替换三类转场。
- 页面标题与计数上移到面包屑（D9，阶段 1 已实施）。
- `prefers-reduced-motion` 兜底。
- 用自定义确认弹层替换 `window.confirm`（`CaptureDetailPage.tsx:108`、`:125` 两处）。

### 不包含

- Alt+←/→ 与鼠标侧键。（鼠标侧键在自建栈下默认失效，需窗口级监听，成本高。）
- 退出动画、共享元素转场、View Transitions API。
- 详情页滚动位置恢复、正文响应缓存。
- 收件箱 / 待办的同屏右侧详情层级化（同屏可见，不计入历史）。
- 视图保活。**跨视图切换仍会丢失页面内部状态**：点侧边栏去仓库再回随记，筛选与滚动会重置。这与现状一致，改善需要另立「页面保活」计划，不在本次范围。
- `?view=` 路由与导航栈的双向同步（外部链接仍只作为初始入口）。

## 实施步骤

### 阶段 1：顶栏空壳

1. [x] `pnpm add lucide-react`，确认仅按需引入、构建产物无整包图标体积。
2. [x] 新增 `src/components/ui/IconButton.tsx`：28px 见方、`variant="ghost"` 风格、必填 `label` 转 `aria-label` 与 `title`、`disabled` 态可见但不刺眼。从 `src/components/ui/index.ts` 导出。
3. [x] 新增 `src/app/TopBar.tsx`：40px 高、`border-b`、不透明底；左侧两个箭头（本阶段固定 `disabled`）、分隔线、面包屑文本；右侧留出插槽容器。窄屏 `sticky top-0 z-20`。
4. [x] `AppShell` 在 `section` 内、页面内容之上插入 `TopBar`，内容区保持原有 `flex min-h-0 flex-1` 结构。
5. [x] 逐个走查六个视图与三个详情页，确认：无页面高度塌陷、无双滚动条、窄屏下顶栏吸顶正常、既有 `overflow-y-auto` 容器仍各滚各的。
6. [x] （D9 追加）六个视图的标题与计数上移到面包屑：新增 `ToolbarProvider` / `useToolbarSlot`，页头只留控件与说明文字；待办「刷新」并入 `Tabs.trailing`，仓库页说明与按钮并成一行，搜索框改左对齐。

### 阶段 2：导航栈

6. [x] 新增 `src/app/navigation.ts`：定义 `Route` 联合类型（`view` / `capture` / `repo` / `thread` / `inbox`）与 `NavigationState { entries, index }`，实现 `push` / `replace` / `pop` / `forward`，`push` 时截断 `index` 之后的条目。
7. [x] 新增 `src/app/useNavigation.ts`：包一层 `useReducer`，导出 `route` / `canBack` / `canForward` / `navigate` / `back` / `forward` / `reset`。
8. [x] 新增 `src/app/useNavigationGuard.ts`：页面注册同步守卫 `() => boolean`，`back` / `forward` 执行前依次调用，任一返回 `false` 即中止且不改变栈。
9. [x] `AppShell` 移除 `view / repoId / threadId / inboxMessageId` 四个 `useState`，改由 `useNavigation` 提供；`navigate`（`:140`）映射为 `replace`，`openThread` / `openInboxMessage` 映射为 `push`，`openRepo` / `closeRepo` 映射为 `push` / `pop`。
10. [x] `CapturesPage` 的 `detailOpen` 上提为 `route.kind === "capture"`；`RepoDetail` 的 `openThreadId` 上提为 `route.kind === "thread"`。两处内部 `setDetailOpen` / `setOpenThreadId` 全部改为对栈的操作。
11. [x] 顶栏箭头接上 `canBack` / `canForward` 与 `back` / `forward`；面包屑可点回退到对应层级（点「随记」等价于 `pop` 一层）。
12. [x] `CaptureDetailPage` 用 `useNavigationGuard` 注册 dirty 守卫，复用现有 `requestBack`（`:105`）的判断；删除成功后（`:433`、`:464`）由页面主动 `pop`，避免用户后退到已删除的记录。
13. [x] 全路径等价验证：侧边栏互切、列表进详情、详情内切条目、仓库进线程、待办跳消息、搜索命中、删除后回列表，行为与改造前一致。

### 阶段 3：随记详情覆盖层与保存上移

14. [x] `CapturesPage` 布局改为 `relative` 外层 + 底层两栏（`inert={route.kind === "capture"}`）+ 条件渲染的覆盖层，参照 `RepoDetail.tsx:886-993`。
15. [x] `selectAllLoaded`（`:321`）增加判断：覆盖层打开时不响应全选。
16. [x] 新增 `src/app/toolbar.tsx`：`ToolbarProvider` + `useToolbarSlot({ crumb, actions })`。**注意**：`actions` 每次 render 都是新数组，必须用 ref 存最新值、仅在稳定标识变化时提交给顶栏，否则会无限重渲染。（阶段 1 已建好 `ToolbarProvider` 与 `useToolbarSlot(crumb)` 的面包屑部分，本步只需补 `actions`。）
17. [x] `CaptureDetailPage` 删除 `article > header` 内的「返回列表」（`:185-187`）与「放弃 / 保存」（`:191-200`），改为 `useToolbarSlot` 注册到顶栏；页内 header 保留类型与更新时间等元信息（已确认保留）。
18. [x] 确认 `useCaptureBody` 不会因覆盖层的挂载时机变化而重复请求；`key={selectedCapture.id}`（`:569`）保持不变，保证切换条目时正文状态重置。
19. [x] `Esc` 快捷键（`:159`）改为触发栈 `pop`，与顶栏后退保持同一路径。

### 阶段 4：转场

20. [x] 在 `src/styles/index.css` 增加动画时长与曲线 token，供 Tailwind 与手写 class 共用。
21. [x] 覆盖层进入动画按 D6 参数实现；底层保持静止。
22. [x] 视图切换：内容区以 `key={route kind + view}` 挂载并播放 160ms 淡入上移。
23. [x] 内容替换：`CapturePane` 换条目、`Tabs` 换分组时加 120ms 淡入。
24. [x] 全局补 `@media (prefers-reduced-motion: reduce)`，把动画与过渡时长压到 0。
25. [x] 动画 commit 独立提交，便于单独回滚。

### 阶段 5：确认弹层

26. [x] 新增 `ConfirmDialog`，基于 `src/components/ui/Panel.tsx`，支持标题、正文、确认 / 取消、`Esc` 关闭、焦点回收。
27. [x] 替换 `CaptureDetailPage.tsx:108`（放弃修改）与 `:125`（覆盖后台更新）两处 `window.confirm`；守卫回调需要改为可返回 Promise。
28. [x] （阶段 4 遗留）删除 `RepoDetail` 的「← 仓库列表」与 `ThreadDetailPage` 的「← 仓库名」两处页内返回，清理随之失效的 `onBack` / `repoLabel` 属性。

## 涉及文件与模块

- `package.json`：新增 `lucide-react`。
- `src/app/AppShell.tsx`：接入 `TopBar` 与导航栈，移除四处 `useState`。
- `src/app/TopBar.tsx`（新增）：顶栏结构与插槽容器。
- `src/app/navigation.ts`（新增）：`Route` 类型与 reducer。
- `src/app/useNavigation.ts`（新增）：栈的操作接口。
- `src/app/useNavigationGuard.ts`（新增）：同步 / 异步守卫注册。
- `src/app/toolbar.tsx`（新增）：`ToolbarProvider`，顶栏数据（面包屑）的来源。
- `src/app/useToolbar.ts`（新增）：上下文、`useToolbarCrumb` 与 `useToolbarSlot`。
- `src/app/confirm.ts`（新增）：确认请求的上下文与 `useConfirm`。
- `src/app/ConfirmProvider.tsx`（新增）：单实例确认弹层的宿主，把回调式确认包成 Promise。
- `src/components/ui/IconButton.tsx`（新增）、`src/components/ui/index.ts`：按钮与导出。
- `src/components/ui/ConfirmDialog.tsx`（新增）：确认弹层。
- `src/features/captures/CapturesPage.tsx`：覆盖层结构、全选排除、详情开关改走栈。
- `src/features/captures/CaptureDetailPage.tsx`：删除页内返回与保存区、注册插槽与守卫、`Esc` 走 `pop`。
- `src/features/repos/RepoDetail.tsx`：`openThreadId` 改走栈。
- `src/features/repos/ThreadDetailPage.tsx`：删除页内「← 仓库」返回（`:129-135`），改由顶栏承担。
- `src/features/repos/ReposPage.tsx`：删除页内「← 仓库列表」返回（`:889-896`）。
- `src/features/captures/CapturePane.tsx`：内容替换淡入。
- `src/styles/index.css`：动画 token 与 `prefers-reduced-motion`。

## 验证方式

门禁命令（任一阶段结束都应全绿）：

- `pnpm build`（含 `tsc`）、`pnpm lint`、`pnpm test`、`pnpm format:check`、`pnpm check:design`

手工清单：

1. 随记详情滚到底部，顶栏仍在原位，点后退回列表，且列表停在原来的滚动位置。
2. 详情页改标题后点后退，弹出放弃确认；取消后仍停在详情，数据未变。
3. 详情页删除当前记录后，后退不会回到已删除的记录。
4. 搜索页命中随记进入详情，后退回到搜索页且关键词仍在。
5. 待办点「查看原消息」，后退回到待办原位置。
6. 仓库 → 线程详情，切换 tab 后返回再进入，仓库 tab 状态未被重置。
7. 连续点五次侧边栏，后退一次即可回到进入详情前的列表页，而非退五次。
8. 覆盖层打开时在被遮住的列表上按 `Ctrl+A`，不产生批量选中。
9. 窄屏（<1024）下顶栏吸顶，页面其他内容滚动正常。
10. 系统开启「减少动态效果」后，切换无动画。

## 风险与回滚

- 风险：`RepoDetail` 是改动面最大的位置。它内部有 `tab` / `reviewScope` 等状态，自身还带一个覆盖层。栈化后必须保证 push / pop 期间组件不被卸载，否则切过 tab 再返回会回到 overview。
- 风险：顶栏插槽的 `actions` 闭包每次 render 变化，处理不当会无限重渲染，表现为界面卡死。
- 风险：覆盖层下焦点与 `inert` 配合不当时，键盘用户可能 Tab 进被遮住的列表。
- 风险：删除页内返回入口后只剩顶栏一条路径。若插槽渲染异常会困住用户；`Esc` 是唯一兜底。
- 风险：`useCaptureBody` 在覆盖层改造中可能重复请求正文，表现为详情页首次打开时多一次网络调用。
- 回滚：阶段 1–5 独立提交；阶段 4（动画）与阶段 5（弹层）可单独 `revert` 而不影响导航能力。若导航栈整体不达预期，`AppShell` 的四处 `useState` 可从 git 恢复，四个新增 `app/` 文件删除即可回到改造前，无数据库与 Rust 侧改动。

## 完成标准

- [x] 顶栏在任何滚动位置都可见，后退 / 前进按钮状态正确。
- [x] 侧边栏切换不累积历史，进入详情才加深栈。
- [x] 从详情返回列表，滚动位置、筛选与分页进度均保留。
- [x] 详情页内无任何返回或保存按钮，全部由顶栏承载。
- [x] 未保存修改在后退时被拦截，取消后停留原地。
- [x] 三类转场按 D6 参数生效，`prefers-reduced-motion` 下可关闭。
- [x] `window.confirm` 在 `src/` 中不再出现。
- [x] 门禁命令全绿，手工清单 10 条通过。
- [x] 开发日志与本文档进度记录同步。

## 进度记录

- 2026-11-30 21:05：两轮讨论定稿，形成本计划，代码未改动。已定决策：自建内存栈（D1）；侧边栏 `replace` 栈顶（D2）；随记详情覆盖层（D3）；保存上移并删除所有页内返回入口（D4）；顶栏 40px + `lucide-react`（D5）；转场参数（D6）；只做进入动画（D7）；不做滚动记忆（D8）。待定 D9：页面标题与计数是否上移到面包屑，开工前确认，默认不动。
- 2026-11-30 21:20：阶段 1（顶栏空壳）完成。新增 `IconButton`（28px、`label` 同时作 `aria-label` / `title`、禁用态 `opacity-50`）与 `TopBar`（`h-10`、`border-b`、`bg-background`、窄屏 `sticky top-0 z-20`、`lg` 起 `static`），`AppShell` 把它插在 `section` 内、数据迁移提示与页面内容之上；面包屑暂为当前视图名（D9 未定，页面内 `h2` 与计数未动）。`lucide-react` 装为 1.84.0，产物里只出现 `arrow-left` / `arrow-right`，无整包图标。
- 2026-11-30 21:20：阶段 1 验证——`tsc`、`eslint`、`vitest`（39）、`prettier`、`check:design`、`vite build` 全绿，产物 CSS 含 `.h-10` / `size-7`；用无头 Chrome 截图走查了六个视图（1440×900）与设置页窄屏（820×700），顶栏 40px、无高度塌陷、无双滚动条、箭头与页面标题左缘对齐。**未做**：三个详情页与带真实数据的渲染未走查（浏览器无 Tauri IPC，列表空）；阶段 2 未开工。
- 2026-11-30 21:35：D9 确认，标题与计数上移面包屑并并入阶段 1。新增 `src/app/useToolbar.ts`（`Crumb` / 上下文 / `useToolbarCrumb` / `useToolbarSlot`，layout effect 注册、卸载清空）与 `src/app/toolbar.tsx`（只放 `ToolbarProvider`，避免 react-refresh 因同文件导出 hook 而警告）；`AppShell` 用 `ToolbarProvider` 包住 `section` 内内容，`TopBar` 从上下文读面包屑。六个视图页删除 `h2` 与计数，`InboxPage` 的同步时间也移到 `meta`；`TasksPage` 的「刷新」并入 `Tabs.trailing`，`ReposPage` / `SettingsPage` 说明与按钮并成一行。详情页标题未动（随记属阶段 3，仓库 / 线程要等阶段 2 解决嵌套注册）。
- 2026-11-30 21:35：D9 验证——`tsc` / `eslint`（0 warning）/ `vitest`（39）/ `prettier` / `check:design` / `build` 全绿；无头 Chrome 复截六个视图（1440×900）与随记窄屏（820×700），面包屑「随记 未归档 0 / 共 0」不截断，页头无重复标题。
- 2026-11-30 22:00：阶段 2（导航栈）完成。`navigation.ts` 放 `Route` / reducer / `sameRoute` / `viewOf` / `routeLabel` / `parseInitialNavigation`（纯函数，无 React）；`useNavigation.ts` 只放上下文与 hook，`NavigationProvider.tsx` 只放组件——分开是为了让 react-refresh 不退化成整页刷新（同工具栏那两个文件的处理）。reducer 的 `push` 对相同路由直接返回原 state，连点不叠层；历史中间 `push` 截断后面的前进条目，与浏览器一致。`jumpTo(index)` 只允许往上退，供面包屑使用，同样过守卫；`reset` 预留。`AppShell` 删掉四个 `useState`，`navigate` → `replace`，`openRepo` / `openThread` / `openRepoThread` / `openInboxMessage` → `push`，`RepoDetail` 的 `onBack` 直接接 `back`。`CapturesPage` 的 `detailOpen` / `selectedId` 拆成「路由里的 `captureId`」与「最近一次选中的 `selectedId`」：路由是 `capture` 且能查到就用它，查不到退回 `selectedId`，删除或归档后由页面主动 `back`。`RepoDetail` 的 `openThreadId` 改为外部传入的 `openThreadId` 属性，`setOpenThreadId` 全部换 `onOpenThread` / `onBack`。`CaptureDetailPage` 用 `useNavigationGuard` 注册「保存中拦下 / 脏草稿弹确认」，`requestBack` 简化为 `back()`。新增 `navigation.test.ts` 覆盖 push 截断、replace 不加深栈、边界 back/forward、相同路由去重、深链接层级展开。
- 2026-11-30 22:00：阶段 2 验证——`tsc` / `eslint` / `vitest`（57，8 个文件）/ `prettier` / `check:design` / `vite build` 全绿。用 DevTools 协议驱动无头 Chrome 跑 27 项导航走查，全通过：首屏箭头双禁用、进详情后可后退、URL 不随导航改变、后退回列表后前进回到详情、脏状态后退弹确认且取消后原地不动、详情页直接切侧边栏只压一层（`[随记, 搜索]`）、后退一次即回随记列表、仓库 → 仓库详情 → 线程两级面包屑且线程为覆盖层、后退回仓库 tab 仍停在 Pull Requests、收件箱深链接展开成两层且可逐层退回、深链接进入时栈深为 1。另截 820×700 窄屏确认侧边栏折成宫格后顶栏面包屑不裁切。**说明**：走查跑在 `?preview` 假数据上，真实 Tauri 数据未过；`window.confirm` 仍是原生弹层（阶段 5 换）。
- 2026-11-30 22:20：阶段 3（覆盖层 + 保存上移）完成。`useToolbar.ts` 从单槽改成注册表，拆成两个上下文：页面订阅的注册接口（稳定引用）与 `TopBar` 订阅的内容，避免「页面重渲染 → 重新注册 → 内容变化 → 页面再渲染」这个环；`Crumb` 新增 `actions` 与 `layer`，六个既有视图页的调用点一行未改。覆盖层用 `layer: 1`，宿主列表页在计数刷新时重新注册也顶不掉它——这是单槽方案做不到的（单槽下详情关闭时清空会把父页的标题一起抹掉）。`TopBar` 去掉没人传的 `actions` 属性，改从面包屑读。`CapturesPage` 外层 `relative`，底层两栏加一层 `inert` + `aria-hidden` 包住，详情作为 `absolute inset-0 z-10 bg-background` 覆盖；`key` 仍是 `openCapture.id`，`selectAllLoaded` 在覆盖层打开时直接返回。`CaptureDetailPage` 删掉「返回列表」「放弃 / 保存」与正文里的 `h2`（标题交给顶栏），页内 header 只留类型、更新时间与「打开原链接」；`discard` 改 `useCallback`、`save` 经 ref 转发，`toolbarActions` 用 `useMemo` 只随 `dirty / saving / bodyLoading` 重建。`Esc` 仍走 `requestBack` → `back()`，与顶栏后退同一条路径。
- 2026-11-30 22:30：阶段 4（转场）完成。`index.css` 在 `:root` 加三档时长与两条曲线（`--motion-duration-layer|view|content`、`--motion-ease-layer|view`），`@theme inline` 映射成 `--animate-layer-in|view-in|content-in`，关键帧 `layer-in` / `view-in` / `content-in` 定义在 `@theme` 之外以免被裁剪；`@layer base` 末尾补 `prefers-reduced-motion: reduce`，动画与过渡统一压到 `0.01ms`（保留结束态与 `animationend`，不使用 `animation: none`）。覆盖层（随记详情、仓库线程）加 `animate-layer-in`，底层不动。视图切换的 key 只取 `view`（`viewOf(route)`）而未按计划写成 `route kind + view`：进详情时 `kind` 会变，若一起进 key 会把刚保住的列表卸载掉，与 D3 冲突。内容替换用 120ms 纯淡入：`CapturePane` 的 `article` 以 `capture.id` 为 key，随记 / 待办 / 收件箱的列表行容器以筛选条件为 key（不含搜索词与分页游标，输入与翻页不重播），`RepoDetail` 的 tab 面板包一层 `key={tab}` 的 `flex min-h-0 flex-1 flex-col` 容器。
- 2026-11-30 22:30：阶段 4 验证——`tsc` / `eslint`（0 warning）/ `vitest`（57）/ `prettier` / `check:design` / `vite build` 全绿，产物 CSS 含三个 `animate-*` 类与三个 `@keyframes`、`prefers-reduced-motion` 块。无头 Chrome（DevTools 协议，`?preview` 假数据，1440×900）跑 8 项转场走查全通过：首屏视图容器 `view-in` 160ms `ease-out`；侧边栏切换后视图节点重建且动画在播；待办换 tab 行容器重建并 120ms 淡入；随记换条目 `article` 重建并 120ms 淡入；随记详情覆盖层 200ms `cubic-bezier(0.32,0.72,0,1)` 位移淡入且底层列表仍是原节点、仍带 `inert`；仓库线程覆盖层同参数；`prefers-reduced-motion: reduce` 下时长降为 `1e-05s`。另截六张图走查布局：仓库概览 / Pull Requests / 线程覆盖层、随记覆盖层、待办「已完成」、收件箱，均无塌陷与错位。**发现但未处理**：`RepoDetail.tsx` 的「← 仓库列表」与 `ThreadDetailPage` 的「← 仓库名」两处页内返回仍在（D4 要求删除），归入阶段 5 一起收口。
- 2026-11-30 22:20：阶段 3 验证——`tsc` / `eslint`（0 warning）/ `vitest`（57）/ `prettier` / `check:design` / `vite build` 全绿。无头 Chrome 走查 18 项全通过：进详情后列表是**同一个 DOM 节点**且 `scrollTop` 保持、底层带 `inert` + `aria-hidden`、页内已无「返回列表」、顶栏面包屑为「随记 / 标题」、改标题后顶栏出现「放弃 / 保存」、覆盖层下 `Ctrl+A` 不产生批量选中、脏状态 `Esc` 弹确认且取消后留在原地、确认后回列表且滚动位置与节点不变、返回后 `inert` 解除、顶栏恢复「随记 未归档 1214 / 共 1284」、前进按钮可用、顶栏后退在干净状态下直接回列表、820×700 下覆盖层正好铺满内容区（顶栏仍可见）、窄屏长标题不撑破 40px 单行。另验证列表行点击仍切换概览、覆盖层里只有详情自己的 `article`。**未验证**：详情内删除后回列表（`?preview` 没 mock `delete_captures`，点击后只报错，无法在浏览器里走完）；真实 Tauri 数据与阶段 4 的转场未开始。
- 2026-11-30 22:50：阶段 5（确认弹层）完成。新增 `src/components/ui/ConfirmDialog.tsx`：`Panel`（`blur` + `inset="lg"`）加 `role="dialog"` / `aria-modal` / `aria-labelledby`，遮罩 `fixed inset-0 z-50 bg-background/80` 走 120ms `animate-content-in`。三个原生 `confirm` 免费给、自绘必须自己补的行为都按计划处理：`Esc` 用 document 捕获阶段监听并 `stopPropagation`（详情页的 `Esc` 挂在 window 冒泡上，不先手停会一次 `Esc` 既关弹层又触发后退）；打开时默认焦点落在「取消」（`data-autofocus` 查询，不去改 `Button` 的 ref 转发），关闭时还给触发元素并用 `isConnected` 兜底；`Tab` 在弹层内循环。新增 `src/app/confirm.ts`（上下文 + `useConfirm`）与 `src/app/ConfirmProvider.tsx`（单实例、`confirm()` 返回 `Promise<boolean>`，重复请求直接 resolve `false`，避免前一个 Promise 悬空）。守卫改异步：`NavigationGuard = () => boolean | Promise<boolean>`，`runNavGuards` 作为纯函数放进 `navigation.ts` 并补 3 条单测（串行、短路、异步不并发）；`NavigationProvider` 的 `move` 串成 Promise 链并用 `pending` 挡连点。`CaptureDetailPage` 两处 `window.confirm` 换成 `confirm(...)`，`save` 的依赖补上 `confirm`。收件箱 `BulkActionBar` 里那份私有 `ConfirmDialog` 删除，`InboxPage` 改从 `components/ui` 导入共享组件（props 完全兼容）。阶段 4 遗留一并收口：删掉 `RepoDetail` 的「← 仓库列表」与 `ThreadDetailPage` 的「← 仓库名」，`onBack` / `repoLabel` 属性随之清掉，`RepoDetail` 头部去掉为返回按钮留的 `mt-2` / `mt-3`，`AppShell` 不再给 `RepoDetail` 传 `onBack`。
- 2026-11-30 22:50：阶段 5 验证——`tsc` / `eslint`（0 warning）/ `vitest`（60，8 文件）/ `prettier` / `check:design` / `vite build` 全绿。无头 Chrome（DevTools 协议，`?preview` 假数据，1440×900）12 项走查全通过：改标题后点顶栏后退弹出「放弃未保存的修改？」，默认焦点在「继续编辑」，`Tab` / `Shift+Tab` 都在弹层内首尾循环；`Esc` 关闭且挂在 window 上的监听收到 0 次（确认没被页面后退截走），关闭后焦点回到「后退」；点「继续编辑」留在详情、草稿还在；点「放弃并离开」回列表，列表标题仍是原值（说明草稿没被写回）；无弹层时按真实 `Esc` 会走后退并弹出同一弹层；`prefers-reduced-motion: reduce` 下弹层动画时长 1e-05s；仓库详情与线程覆盖层页内均无「←」，线程返回后 Pull Requests tab 仍在。另截仓库详情、线程覆盖层两张图走查布局，移除返回链接后标题直接顶到内容区，无多余留白。**未验证**：详情内删除后回列表（`?preview` 没 mock `delete_captures`）；收件箱的共享确认框没在浏览器里点到（只有 `scope` 模式或条数变化才弹，预览数据没有「选择全部」入口），仅靠类型与结构等价确认；仓库 / 线程详情仍未注册顶栏标题，面包屑显示「仓库 / 仓库详情」，属 D9 剩余项。
