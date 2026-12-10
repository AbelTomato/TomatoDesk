import { Plus } from "lucide-react";

import { Button } from "./Button";

interface AddButtonProps {
  /** 可见文字。默认不写——一个加号就够了，说不说清交给 `title`。 */
  label?: string;
  /** 悬停说明，同时作为无文字时的 `aria-label`。 */
  title?: string;
  /** 行内追加用 `ghost`，块级「再加一块」用 `outline`。 */
  variant?: "ghost" | "outline";
  disabled?: boolean;
  onClick?: () => void;
  className?: string;
}

/**
 * 加号按钮。
 *
 * 「再加一行」「再加一条」这类动作在表单里反复出现，文字按钮读起来比加号重，
 * 而且每处的间距都要重写一遍——统一收到这里，图标尺寸与间距只有一处定义。
 *
 * 默认只有一个加号：位置已经说明了加的是什么（模型映射旁边、路由链旁边），
 * 再写一遍「加一行」是重复。需要文字时再传 `label`，按钮自动退回带文字的尺寸。
 */
export function AddButton({
  label = "",
  title = "添加",
  variant = "ghost",
  disabled,
  onClick,
  className,
}: AddButtonProps) {
  return (
    <Button
      size={label ? "sm" : "icon-sm"}
      variant={variant}
      className={className}
      title={title}
      aria-label={label || title}
      disabled={disabled}
      onClick={onClick}
    >
      <Plus size={14} strokeWidth={1.75} aria-hidden />
      {label || null}
    </Button>
  );
}
