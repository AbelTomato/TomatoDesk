import type { ReactNode } from "react";
import { ChevronDown, ChevronUp, X } from "lucide-react";

import { cn } from "./cn";
import { IconButton } from "./IconButton";

interface ChipProps {
  children: ReactNode;
  /** 有顺序的列表才给排序按钮；第一个 / 最后一个由调用方决定是否传。 */
  onMoveUp?: () => void;
  onMoveDown?: () => void;
  onRemove?: () => void;
  className?: string;
}

/**
 * 描边等宽小标签，用来表示一条「可排序、可移除」的引用（路由链里的 provider、
 * 标签组里的词）。
 *
 * 和 `Badge` 的区别：Badge 只读、等宽大写；Chip 带操作，所以是等宽小写原文，
 * 操作按钮走 20px 的 `IconButton`，鼠标上去才出现底色。
 */
export function Chip({ children, onMoveUp, onMoveDown, onRemove, className }: ChipProps) {
  const interactive = onMoveUp || onMoveDown || onRemove;
  return (
    <span
      className={cn(
        "inline-flex items-center gap-0.5 rounded border border-border py-0.5 pl-1.5 text-xs",
        interactive ? "pr-0.5" : "pr-1.5",
        className,
      )}
    >
      <span className="font-mono">{children}</span>
      {onMoveUp ? (
        <IconButton size="xs" label="上移" onClick={onMoveUp}>
          <ChevronUp size={12} strokeWidth={2} aria-hidden />
        </IconButton>
      ) : null}
      {onMoveDown ? (
        <IconButton size="xs" label="下移" onClick={onMoveDown}>
          <ChevronDown size={12} strokeWidth={2} aria-hidden />
        </IconButton>
      ) : null}
      {onRemove ? (
        <IconButton size="xs" label="移除" onClick={onRemove}>
          <X size={12} strokeWidth={2} aria-hidden />
        </IconButton>
      ) : null}
    </span>
  );
}
