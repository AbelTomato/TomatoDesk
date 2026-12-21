/**
 * 下拉选项模型与键盘导航纯函数。
 *
 * 组件只负责渲染与事件绑定，索引计算放在这里，方便在没有 DOM 测试环境的情况下
 * 覆盖「跳过禁用项、首尾循环、当前值缺失」这些容易写错的边界。
 */

export interface DropdownOption {
  value: string;
  label: string;
  /** 选项右侧的次要说明；当前项的 hint 也会显示在触发器里。 */
  hint?: string;
  disabled?: boolean;
}

export type DropdownMoveKey = "ArrowDown" | "ArrowUp" | "Home" | "End";

/** 当前值对应的选项；值不在列表里（如占位态）时返回 undefined。 */
export function selectedOption(
  options: DropdownOption[],
  value: string,
): DropdownOption | undefined {
  return options.find((option) => option.value === value);
}

/**
 * 打开菜单时默认高亮哪一项：优先当前值（且可用），否则第一个可用项。
 * 所有选项都禁用或列表为空时返回 -1。
 */
export function initialActiveIndex(options: DropdownOption[], value: string): number {
  const selected = options.findIndex((option) => option.value === value && !option.disabled);
  if (selected >= 0) return selected;
  return options.findIndex((option) => !option.disabled);
}

/**
 * 键盘移动高亮：只在可用项之间移动，首尾循环。
 * `current` 失效（例如列表刷新后越界）时按方向落到首项/末项。
 */
export function moveActiveIndex(
  options: DropdownOption[],
  current: number,
  key: DropdownMoveKey,
): number {
  const enabled = options
    .map((option, index) => (option.disabled ? -1 : index))
    .filter((index) => index >= 0);
  if (enabled.length === 0) return -1;
  if (key === "Home") return enabled[0];
  if (key === "End") return enabled[enabled.length - 1];

  const position = enabled.indexOf(current);
  if (position < 0) return key === "ArrowDown" ? enabled[0] : enabled[enabled.length - 1];
  const step = key === "ArrowDown" ? 1 : -1;
  return enabled[(position + step + enabled.length) % enabled.length];
}
