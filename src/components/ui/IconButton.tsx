import type { ButtonHTMLAttributes } from "react";

import { cn } from "./cn";

interface IconButtonProps extends Omit<ButtonHTMLAttributes<HTMLButtonElement>, "aria-label"> {
  /** 必填：同时作为 `aria-label` 与 `title`，图标按钮没有可见文字。 */
  label: string;
}

/**
 * 28px 见方的图标按钮，用于顶栏这类高度受限的横条。
 * 禁用态只降透明度，不隐藏：后退 / 前进无路可走时仍要能看见按钮在那儿。
 */
export function IconButton({
  label,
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
        "inline-flex size-7 shrink-0 select-none items-center justify-center rounded-md text-muted-foreground transition-colors outline-none",
        "hover:bg-accent hover:text-foreground",
        "focus-visible:ring-3 focus-visible:ring-ring/50",
        "disabled:pointer-events-none disabled:opacity-50",
        className,
      )}
      {...props}
    >
      {children}
    </button>
  );
}
