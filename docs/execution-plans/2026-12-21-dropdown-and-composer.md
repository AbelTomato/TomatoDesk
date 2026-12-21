# 实施计划：通用下拉组件与对话输入框改版

- 状态：全部步骤完成并通过自动验证，含下拉展开/收起动画；待人工走查
- 创建日期：2026-12-21
- 最后更新：2026-12-21
- 负责人：AbelTomato

## 目标

用自绘的下拉组件替换对话输入框里的原生 `<select>`，让模型选择器以「无边框文字触发器 + 向上弹层」的形式落在输入框内部底部工具条，并把对话输入框整理成完整的特性组件；通用下拉沉淀到 `src/components/ui`，供后续其他下拉位置逐步迁移。

## 背景与现状

- `Composer` 目前是「带边框的 Textarea + 右侧文字发送按钮」和下方单独一行「模型」原生 `<select>`，模型选择实际上仍在输入框外部。
- 参考设计（Claude 风格输入框）：一个圆角外壳包住无边框 textarea 和底部工具条，工具条右侧是文字式模型触发器 + 圆形发送按钮，菜单向上弹出。
- 原生 `<select>` 的展开列表由操作系统绘制，无法控制圆角、暗色、勾选、向上展开，因此需要自绘 listbox。
- 项目目前没有 jsdom / Testing Library，交互组件通过纯函数单测 + 人工走查验证。

## 范围

### 包含

- 新增通用 `Dropdown`（`src/components/ui`）：触发器 + 向上/向下弹层、键盘导航、外部点击关闭、禁用项跳过、`listbox` 无障碍语义。
- 新增对话页特性组件 `ModelPicker`（`src/features/agent`）：模型选项兜底、占位文案、流式/禁用控制。
- 改版 `Composer`：单层圆角输入框外壳、底部工具条、圆形发送/停止按钮、模型选择器内嵌。
- `Button` 增加圆形图标尺寸，更新设计文档与开发日志。
- 把全项目剩余 13 处原生 `<select>` 迁移到 `Dropdown`，移除原生 `Select` 组件。

### 不包含

- 不改模型切换的后端逻辑、不引入第三方下拉/浮层依赖。
- 不做附件、权限模式等参考图里本项目尚未具备的功能。
- 原生 `<select>` 全部替换后移除 `components/ui/Select.tsx` 与导出。

## 实施步骤

1. [x] 更新 `docs/design/design-language.md`，补充 `Dropdown`、`ModelPicker`、输入框外壳与圆形发送按钮的组件配方。
2. [x] 新增 `Dropdown` 纯函数与组件、单测、导出；补充 `Button` 圆形尺寸。
3. [x] 新增 `ModelPicker` 特性组件与选项兜底单测。
4. [x] 改版 `Composer`：输入框外壳、底部工具条、模型选择器、圆形发送/停止按钮。
5. [x] 盘点其余原生 `<select>` 位置并在计划/日志中记录迁移建议。
6. [x] 运行前端检查、测试与构建；更新计划状态和开发日志。

## 涉及文件与模块

- `src/components/ui/dropdownModel.ts`：选项类型、当前项查找、初始高亮与键盘移动纯函数。
- `src/components/ui/dropdownModel.test.ts`：纯函数单测。
- `src/components/ui/Dropdown.tsx`：通用下拉组件。
- `src/components/ui/Button.tsx`：新增 `icon-round` 尺寸。
- `src/components/ui/index.ts`：导出 `Dropdown` 及类型。
- `src/features/agent/modelChoices.ts`、`modelPicker.test.ts`：模型选项兜底逻辑与测试。
- `src/features/agent/ModelPicker.tsx`：对话页模型选择器特性组件。
- `src/features/agent/Composer.tsx`：输入框外壳与工具条改版。
- `src/features/captures/CapturesFilterBar.tsx`、`TagRail.tsx`：筛选与合并目标下拉迁移。
- `src/features/inbox/InboxToolbar.tsx`：类型与来源筛选迁移。
- `src/features/settings/ProviderCard.tsx`、`RouteChainEditor.tsx`、`InboxRulesSection.tsx`、`Field.tsx`：协议、加链、规则表单迁移与标签关联调整。
- `src/features/settings/sections/DigestSettingsSection.tsx`、`EmailAccountsSection.tsx`：模型、分类、加密方式迁移。
- `src/components/ui/Select.tsx`：删除（已无引用）。
- `docs/design/design-language.md`：组件配方更新。

## 验证方式

- `pnpm lint`、`pnpm test`、`pnpm check:design`、`pnpm format:check`、`pnpm build` 全部通过。
- 单测覆盖：当前模型不在列表时补到最前、初始高亮、键盘上下循环/首尾/跳过禁用项。
- 人工走查：鼠标与键盘开关菜单、↑↓/Home/End/Enter/Esc/Tab、点击外部关闭、流式生成中禁用、离线保留当前模型、长列表滚动、浅色/暗色主题。

## 风险与回滚

- 风险：输入框外壳若加 `overflow-hidden` 会裁掉向上弹层；弹层需保持 `z-30` 且祖先不裁切。
- 风险：自绘 listbox 的键盘/焦点细节需人工确认，纯函数测试覆盖索引逻辑但不能覆盖 DOM 行为。
- 回滚：本次只改前端展示层，不改数据结构与后端接口；回退相关前端文件即可恢复原生 `<select>`。

## 完成标准

- [x] `Dropdown` 位于 `src/components/ui` 并从组件入口导出。
- [x] `ModelPicker` 位于 `src/features/agent`，`Composer` 使用它且模型选择器在输入框外壳内部。
- [x] 输入框视觉对齐参考图：圆角外壳、无边框 textarea、底部右侧模型触发器 + 圆形发送按钮。
- [x] 全项目不再有原生 `<select>`，设置、筛选、标签与对话页统一使用 `Dropdown`。
- [x] 下拉展开与收起有平滑过渡动画，快速连点可正确取消退场，减少动态效果时自动降级。
- [x] 所有前端检查与测试通过，设计文档和开发日志已补齐。

## 进度记录

- 2026-12-21：确认方案——通用 `Dropdown` 放 `src/components/ui`，模型选择器作为 `features/agent` 特性组件，`Composer` 改版；建立本计划。
- 2026-12-21：完成步骤 1-6。新增 `Dropdown`（`field` / `ghost` / `text` 变体、向上/向下弹层、键盘导航、外部点击关闭、禁用项跳过）与 `dropdownModel.ts` 纯函数及 11 条单测；新增 `ModelPicker` 特性组件与 `modelChoices.ts`（5 条单测）；`Button` 增加 `icon-round`；`Composer` 改为单层圆角外壳 + 无边框 textarea + 底部右侧模型触发器与圆形发送/停止按钮；`Select` 保留给设置表单。前端 `lint`、`test`（190）、`check:design`、`format:check`、`build` 通过。其余原生 `<select>` 共 13 处（筛选栏 4、标签合并 1、设置表单 8）尚未迁移，建议筛选栏用 `ghost` 变体先行迁移，设置表单按需再定。
- 2026-12-21：发现 Windows 大小写不敏感导致 `Dropdown.tsx` / `dropdown.ts`、`ModelPicker.tsx` / `modelPicker.ts` 冲突，已将纯函数文件改名为 `dropdownModel.ts` / `modelChoices.ts`。见 `docs/development-logs/2026-12-21.md` 10:31 记录。
- 2026-12-21：按用户要求把剩余 13 处原生 `<select>` 全部迁移到 `Dropdown`：`CapturesFilterBar`（2，`ghost`）、`InboxToolbar`（2，`ghost`，来源用 `rootClassName="lg:hidden"`）、`TagRail` 合并目标（1，`field` 小号）、`ProviderCard` 协议（1）、`RouteChainEditor` 加链（1，动作型，`rootClassName="w-32"`）、`InboxRulesSection`（3）、`DigestSettingsSection`（2）、`EmailAccountsSection`（1）。表单标签改为 `div + label htmlFor` 或 `Field as="div"`，避免菜单嵌在 `<label>` 内；`Dropdown` 增加 `rootClassName`，弹层改为 Portal 到 `body` + `fixed` 定位（自动翻转、滚动/缩放收起），避免被设置页滚动容器与标签栏 `overflow` 裁切，并用 `data-dropdown-menu` 让 `TagRail` 的外部点击判断放行。删除 `components/ui/Select.tsx` 与导出。前端 `lint`、`test`（190）、`check:design`、`format:check`、`build` 通过。见开发日志 10:40 记录。
- 2026-12-21：整理并提交第一部分到分支 `feat/custom-dropdown`（`e3e39f3 feat: add custom dropdown and rebuild composer`）。随后为 `Dropdown` 增加展开/收起动画：`index.css` 新增 `dropdown-in` / `dropdown-out` 关键帧与 `animate-dropdown-in/out` token（`--motion-duration-view` 160ms + `--motion-ease-view`，淡入缩放 0.98 + 4px 位移，方向与原点跟随实际展开方向）；组件用 `rendered` / `closing` 状态保留退场挂载，`onAnimationEnd` + 260ms 兜底定时器卸载，快速重新展开会取消退场；`prefers-reduced-motion` 由全局规则降级。前端 `lint`、`test`（190）、`check:design`、`format:check`、`build` 通过。见开发日志 10:52 记录。
