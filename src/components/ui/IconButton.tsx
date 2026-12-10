import type { ButtonHTMLAttributes } from "react";

import { cn } from "./cn";

export type IconButtonSize = "sm" | "xs";
export type IconButtonTone = "default" | "danger";

const sizes: Record<IconButtonSize, string> = {
  sm: "size-7",
  xs: "size-5",
};

/**
 * 语义只影响 hover：图标按钮平时保持中性，鼠标上去才透出颜色。
 * 删除/移除用 `danger`，别用红色常驻——一屏里几个叉全红就吵了。
 */
const tones: Record<IconButtonTone, string> = {
  default: "text-muted-foreground hover:bg-accent hover:text-foreground",
  danger: "text-muted-foreground hover:bg-destructive/10 hover:text-destructive",
};

interface IconButtonProps extends Omit<ButtonHTMLAttributes<HTMLButtonElement>, "aria-label"> {
  /** 必填：同时作为 `aria-label` 与 `title`，图标按钮没有可见文字。 */
  label: string;
  /** `sm` 是 28px 的横条按钮，`xs` 是 20px，塞进标签或输入行里用。 */
  size?: IconButtonSize;
  tone?: IconButtonTone;
}

/**
 * 图标按钮：默认 28px 见方，用于顶栏、列表行这类高度受限的位置。
 * 禁用态只降透明度，不隐藏：后退 / 前进无路可走时仍要能看见按钮在那儿。
 */
export function IconButton({
  label,
  size = "sm",
  tone = "default",
  className,
  type = "button",
  children,
  ...props
}: IconButtonProps) {
  return (
    <button
      type={type}
      aria-label={label}
      title={label}
      className={cn(
        "inline-flex shrink-0 select-none items-center justify-center rounded-md transition-colors outline-none",
        "focus-visible:ring-3 focus-visible:ring-ring/50",
        "disabled:pointer-events-none disabled:opacity-50",
        sizes[size],
        tones[tone],
        className,
      )}
      {...props}
    >
      {children}
    </button>
  );
}
