import type { ComponentPropsWithRef } from "react";

import { cn } from "./cn";

/**
 * 原生 `<select>`。不自己实现下拉：这一层要的是「能选、能用键盘、在 Windows 上
 * 跟系统一致」，自绘下拉换来的只是外观，代价是焦点、无障碍与滚动行为全要自己写。
 */
const field =
  "min-w-0 rounded-lg border border-input bg-transparent px-2 text-sm text-foreground outline-none transition-colors focus-visible:border-ring focus-visible:ring-3 focus-visible:ring-ring/50 disabled:cursor-not-allowed disabled:opacity-50";

export function Select({ className, ...props }: ComponentPropsWithRef<"select">) {
  return <select className={cn(field, "h-8", className)} {...props} />;
}
