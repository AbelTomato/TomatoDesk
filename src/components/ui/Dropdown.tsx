import { useEffect, useId, useRef, useState, type CSSProperties, type KeyboardEvent } from "react";
import { createPortal } from "react-dom";
import { Check, ChevronDown } from "lucide-react";

import { cn } from "./cn";
import {
  initialActiveIndex,
  moveActiveIndex,
  selectedOption,
  type DropdownMoveKey,
  type DropdownOption,
} from "./dropdownModel";

export type DropdownVariant = "field" | "ghost" | "text";

export interface DropdownProps {
  value: string;
  options: DropdownOption[];
  onChange: (value: string) => void;
  placeholder?: string;
  disabled?: boolean;
  /**
   * `field`：表单描边；`ghost`：筛选栏等紧凑文字；
   * `text`：输入框工具条里的无边框文字触发器。
   */
  variant?: DropdownVariant;
  /** 弹层优先展开方向；空间不足时会自动翻到另一侧。输入框位于页面底部时用 `top`。 */
  placement?: "top" | "bottom";
  align?: "start" | "end";
  /** 是否显示箭头；参考图里的模型触发器不带箭头。 */
  showChevron?: boolean;
  /** 触发器样式；宽度、高度等覆盖写在这里。 */
  className?: string;
  /** 外层定位容器样式；需要隐藏整个组件或限定宽度时用（如 `lg:hidden`、`w-32`）。 */
  rootClassName?: string;
  menuClassName?: string;
  id?: string;
  title?: string;
  "aria-label"?: string;
}

interface MenuPosition {
  top?: number;
  bottom?: number;
  left?: number;
  right?: number;
  width?: number;
  maxHeight: number;
  /** 实际展开方向与对齐：空间不足翻转后可能和 props 不同，动画原点要跟着走。 */
  placement: "top" | "bottom";
  align: "start" | "end";
}

const MENU_GAP = 4;
const MENU_MAX_HEIGHT = 256;
const MENU_ROW_HEIGHT = 32;
const MENU_PADDING = 8;
const VIEWPORT_MARGIN = 8;

const triggerBase =
  "min-w-0 select-none outline-none transition-colors focus-visible:ring-3 focus-visible:ring-ring/50 disabled:pointer-events-none disabled:cursor-not-allowed disabled:opacity-50";

const triggerVariants: Record<DropdownVariant, string> = {
  field:
    "flex h-8 w-full items-center justify-between gap-2 rounded-lg border border-input bg-transparent px-2 text-sm text-foreground focus-visible:border-ring",
  ghost:
    "inline-flex h-7 items-center gap-1 rounded-md px-1.5 font-mono text-xs text-muted-foreground hover:bg-accent hover:text-foreground",
  text: "inline-flex h-8 items-center gap-1 rounded-md px-2 text-xs text-foreground hover:bg-accent",
};

const openVariants: Record<DropdownVariant, string> = {
  field: "border-ring",
  ghost: "bg-accent text-foreground",
  text: "bg-accent",
};

/**
 * 自绘下拉：触发器 + `listbox` 弹层。
 *
 * 与原生 `<select>` 的区别是弹层由我们渲染，因此能控制圆角、暗色、勾选与展开方向；
 * 代价是键盘与焦点要自己维护。这里让焦点始终留在触发器上，用 `aria-activedescendant`
 * 指向高亮项，关闭时不需要来回搬焦点。
 *
 * 弹层通过 Portal 挂到 `body` 并用 `fixed` 定位：设置页与标签栏都有滚动 / 裁切容器，
 * 留在原地会被 `overflow` 截断。滚动或缩放视口时直接收起，避免浮层和触发器错位。
 */
export function Dropdown({
  value,
  options,
  onChange,
  placeholder,
  disabled = false,
  variant = "field",
  placement = "bottom",
  align = "start",
  showChevron = true,
  className,
  rootClassName,
  menuClassName,
  id,
  title,
  "aria-label": ariaLabel,
}: DropdownProps) {
  const [open, setOpen] = useState(false);
  // 关闭时先保留挂载播完退场动画，再卸载；`open` 始终表示逻辑展开态。
  const [rendered, setRendered] = useState(false);
  const [closing, setClosing] = useState(false);
  const [activeIndex, setActiveIndex] = useState(-1);
  const [menuPosition, setMenuPosition] = useState<MenuPosition | null>(null);
  const rootRef = useRef<HTMLDivElement>(null);
  const triggerRef = useRef<HTMLButtonElement>(null);
  const listRef = useRef<HTMLUListElement>(null);
  const listId = useId();

  const hasEnabled = options.some((option) => !option.disabled);
  const isDisabled = disabled || !hasEnabled;
  const current = selectedOption(options, value);

  function optionId(index: number) {
    return `${listId}-option-${index}`;
  }

  function computeMenuPosition(): MenuPosition | null {
    const trigger = triggerRef.current;
    if (!trigger) return null;
    const rect = trigger.getBoundingClientRect();
    const estimatedHeight = Math.min(
      options.length * MENU_ROW_HEIGHT + MENU_PADDING,
      MENU_MAX_HEIGHT,
    );
    const spaceBelow = window.innerHeight - rect.bottom - MENU_GAP;
    const spaceAbove = rect.top - MENU_GAP;

    let actualPlacement = placement;
    if (placement === "bottom" && spaceBelow < estimatedHeight && spaceAbove > spaceBelow) {
      actualPlacement = "top";
    } else if (placement === "top" && spaceAbove < estimatedHeight && spaceBelow > spaceAbove) {
      actualPlacement = "bottom";
    }

    const available = actualPlacement === "top" ? spaceAbove : spaceBelow;
    const maxHeight = Math.max(96, Math.min(MENU_MAX_HEIGHT, available));
    const width = variant === "field" ? Math.min(rect.width, window.innerWidth - 16) : undefined;
    const minimumWidth = width ?? 160;
    const useEnd =
      align === "end" || rect.left + minimumWidth > window.innerWidth - VIEWPORT_MARGIN;
    const position: MenuPosition = {
      maxHeight,
      placement: actualPlacement,
      align: useEnd ? "end" : "start",
    };

    if (actualPlacement === "top") {
      position.bottom = window.innerHeight - rect.top + MENU_GAP;
    } else {
      position.top = rect.bottom + MENU_GAP;
    }

    if (useEnd) {
      position.right = Math.max(VIEWPORT_MARGIN, window.innerWidth - rect.right);
    } else {
      position.left = Math.max(VIEWPORT_MARGIN, rect.left);
    }
    if (width !== undefined) position.width = width;
    return position;
  }

  function openMenu() {
    if (isDisabled) return;
    const position = computeMenuPosition();
    if (!position) return;
    setActiveIndex(initialActiveIndex(options, value));
    setMenuPosition(position);
    setClosing(false);
    setRendered(true);
    setOpen(true);
  }

  function closeMenu() {
    setOpen(false);
    setClosing(true);
  }

  function toggle() {
    if (open) {
      closeMenu();
      return;
    }
    openMenu();
  }

  function select(next: string) {
    closeMenu();
    if (next !== value) onChange(next);
    triggerRef.current?.focus();
  }

  function handleKeyDown(event: KeyboardEvent<HTMLButtonElement>) {
    if (isDisabled) return;

    if (event.key === "ArrowDown" || event.key === "ArrowUp") {
      event.preventDefault();
      if (!open) {
        openMenu();
        return;
      }
      setActiveIndex((currentIndex) =>
        moveActiveIndex(options, currentIndex, event.key as DropdownMoveKey),
      );
      return;
    }

    if (event.key === "Home" || event.key === "End") {
      if (!open) return;
      event.preventDefault();
      setActiveIndex((currentIndex) =>
        moveActiveIndex(options, currentIndex, event.key as DropdownMoveKey),
      );
      return;
    }

    if (event.key === "Enter" || event.key === " ") {
      // 关闭态交给原生 button 的 click 打开；展开态接管为「确认当前高亮项」。
      if (!open) return;
      event.preventDefault();
      const option = options[activeIndex];
      if (option && !option.disabled) select(option.value);
      return;
    }

    if (event.key === "Escape") {
      if (!open) return;
      event.preventDefault();
      event.stopPropagation();
      closeMenu();
      return;
    }

    if (event.key === "Tab" && open) {
      // 不拦截，让焦点正常离开；菜单跟着收起。
      closeMenu();
    }
  }

  // 点击触发器与菜单之外的区域关闭。用 pointerdown 而不是 click：
  // 点输入框时先收起菜单，再让输入框拿到焦点。
  useEffect(() => {
    if (!open) return;
    const onPointerDown = (event: PointerEvent) => {
      const target = event.target;
      if (!(target instanceof Node)) return;
      if (rootRef.current?.contains(target) || listRef.current?.contains(target)) return;
      setOpen(false);
      setClosing(true);
    };
    document.addEventListener("pointerdown", onPointerDown);
    return () => document.removeEventListener("pointerdown", onPointerDown);
  }, [open]);

  // 弹层用 fixed 定位：页面滚动或窗口缩放时收起，避免浮层停在旧位置。
  useEffect(() => {
    if (!open) return;
    const onViewportChange = (event: Event) => {
      if (event.type === "scroll") {
        const target = event.target;
        if (target instanceof Node && listRef.current?.contains(target)) return;
      }
      setOpen(false);
      setClosing(true);
    };
    window.addEventListener("resize", onViewportChange);
    window.addEventListener("scroll", onViewportChange, true);
    return () => {
      window.removeEventListener("resize", onViewportChange);
      window.removeEventListener("scroll", onViewportChange, true);
    };
  }, [open]);

  // 被禁用或选项被清空时强制收起。
  useEffect(() => {
    if (!isDisabled || !open) return;
    setOpen(false);
    setClosing(true);
  }, [isDisabled, open]);

  // 选项列表变化（网关刷新、静默回退）时把高亮夹回有效范围。
  useEffect(() => {
    if (!open) return;
    if (options.length === 0) {
      setOpen(false);
      setClosing(true);
      return;
    }
    setActiveIndex((currentIndex) => Math.min(Math.max(currentIndex, 0), options.length - 1));
  }, [open, options.length]);

  // 退场动画结束后卸载弹层；快速重新展开会取消 closing 并清掉兜底定时器。
  // 定时器同时兜底动画事件未触发的情况（例如元素被隐藏）。
  useEffect(() => {
    if (!closing) return;
    const timer = window.setTimeout(() => {
      setRendered(false);
      setClosing(false);
    }, 260);
    return () => window.clearTimeout(timer);
  }, [closing]);

  // 键盘移动高亮时保证当前项在滚动容器内可见。
  useEffect(() => {
    if (!open || activeIndex < 0) return;
    listRef.current
      ?.querySelector<HTMLElement>(`[data-index="${activeIndex}"]`)
      ?.scrollIntoView({ block: "nearest" });
  }, [open, activeIndex]);

  const menuStyle = menuPosition
    ? ({
        position: "fixed",
        top: menuPosition.top,
        bottom: menuPosition.bottom,
        left: menuPosition.left,
        right: menuPosition.right,
        width: menuPosition.width,
        maxHeight: menuPosition.maxHeight,
        maxWidth: "calc(100vw - 1rem)",
        "--dropdown-shift": menuPosition.placement === "top" ? "4px" : "-4px",
        transformOrigin: `${menuPosition.placement === "top" ? "bottom" : "top"} ${
          menuPosition.align === "end" ? "right" : "left"
        }`,
      } as CSSProperties)
    : null;

  return (
    <div
      ref={rootRef}
      className={cn(
        "relative",
        variant === "field" ? "w-full" : "inline-block max-w-full",
        rootClassName,
      )}
    >
      <button
        ref={triggerRef}
        id={id}
        type="button"
        aria-haspopup="listbox"
        aria-expanded={open}
        aria-controls={open ? listId : undefined}
        aria-activedescendant={open && activeIndex >= 0 ? optionId(activeIndex) : undefined}
        aria-label={ariaLabel}
        title={title}
        disabled={isDisabled}
        onClick={toggle}
        onKeyDown={handleKeyDown}
        className={cn(
          triggerBase,
          triggerVariants[variant],
          open && openVariants[variant],
          className,
        )}
      >
        <span
          className={cn(
            "min-w-0 truncate",
            variant === "field" && "flex-1 text-left",
            !current && "text-muted-foreground",
          )}
        >
          {current ? current.label : placeholder}
        </span>
        {current?.hint ? (
          <span className="shrink-0 text-xs text-muted-foreground">{current.hint}</span>
        ) : null}
        {showChevron ? (
          <ChevronDown
            size={14}
            strokeWidth={1.75}
            aria-hidden
            className={cn(
              "shrink-0 text-muted-foreground transition-transform",
              open && "rotate-180",
            )}
          />
        ) : null}
      </button>

      {rendered && menuStyle
        ? createPortal(
            <ul
              ref={listRef}
              id={listId}
              role="listbox"
              // 供页面里的「点击外部关闭」浮层识别：弹层挂在 body 下，不在原浮层 DOM 内。
              data-dropdown-menu
              data-state={closing ? "closing" : "open"}
              aria-label={ariaLabel ?? "选项"}
              aria-hidden={closing || undefined}
              style={menuStyle}
              onAnimationEnd={(event) => {
                if (event.target !== event.currentTarget || !closing) return;
                setRendered(false);
                setClosing(false);
              }}
              // 菜单可能被嵌在 `<label>` 里（如设置页 Field）：阻止默认行为，避免点选项后
              // label 的激活行为再转发一次 click 到触发器，把刚关掉的菜单重新打开。
              onClick={(event) => {
                event.preventDefault();
                event.stopPropagation();
              }}
              className={cn(
                "z-50 overflow-y-auto rounded-xl border border-border bg-card p-1 text-foreground shadow-lg",
                closing ? "pointer-events-none animate-dropdown-out" : "animate-dropdown-in",
                variant === "field" ? "" : "min-w-40",
                menuClassName,
              )}
            >
              {options.map((option, index) => {
                const selected = option.value === value;
                const active = index === activeIndex;
                return (
                  <li
                    key={option.value}
                    id={optionId(index)}
                    role="option"
                    aria-selected={selected}
                    aria-disabled={option.disabled || undefined}
                    data-index={index}
                    // 阻止默认的失焦行为，点选项时焦点仍留在触发器上。
                    onMouseDown={(event) => event.preventDefault()}
                    onMouseEnter={() => {
                      if (!option.disabled) setActiveIndex(index);
                    }}
                    onClick={() => {
                      if (!option.disabled) select(option.value);
                    }}
                    className={cn(
                      "flex cursor-pointer items-center gap-2 rounded-md px-2 py-1.5 text-sm",
                      active && "bg-accent text-accent-foreground",
                      option.disabled && "pointer-events-none opacity-50",
                    )}
                  >
                    <span className="min-w-0 flex-1 truncate" title={option.label}>
                      {option.label}
                    </span>
                    {option.hint ? (
                      <span className="shrink-0 text-xs text-muted-foreground">{option.hint}</span>
                    ) : null}
                    {selected ? (
                      <Check size={14} strokeWidth={1.75} className="shrink-0" aria-hidden />
                    ) : null}
                  </li>
                );
              })}
            </ul>,
            document.body,
          )
        : null}
    </div>
  );
}
