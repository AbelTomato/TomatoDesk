import { useEffect, useId, useRef, type KeyboardEvent, type ReactNode } from "react";

import { Button } from "./Button";
import { Panel } from "./Panel";

export type ConfirmTone = "default" | "destructive";

interface ConfirmDialogProps {
  title: string;
  description: ReactNode;
  /** 需要逐条列出时给前几条，长清单只列开头。 */
  details?: string[];
  confirmLabel: string;
  cancelLabel?: string;
  /** `destructive` 只给「会丢东西」的确认用，取消永远是普通按钮。 */
  tone?: ConfirmTone;
  busy?: boolean;
  children?: ReactNode;
  onConfirm: () => void;
  onCancel: () => void;
}

const FOCUSABLE =
  'button:not([disabled]), [href], input:not([disabled]), select:not([disabled]), textarea:not([disabled]), [tabindex]:not([tabindex="-1"])';

/**
 * 通用确认弹层：标题 + 正文 + 确认 / 取消。
 *
 * 三个必须自己处理的行为，原生 `confirm` 免费给、自绘就得手动补：
 * 1. `Esc` 关闭——用 document 捕获阶段拦，因为详情页自己也挂了 window 的 `Esc`（后退），
 *    不先手停下的话一次 `Esc` 会既关弹层又触发一次后退。
 * 2. 焦点回收——打开时把焦点放到「取消」上（不可逆操作的默认安全项），
 *    关闭时还给触发它的那颗按钮；那颗按钮可能已经随页面卸载，所以先看 `isConnected`。
 * 3. `Tab` 收口——只在弹层内部循环，键盘用户不会 Tab 进被遮住的页面。
 */
export function ConfirmDialog({
  title,
  description,
  details,
  confirmLabel,
  cancelLabel = "取消",
  tone = "default",
  busy = false,
  children,
  onConfirm,
  onCancel,
}: ConfirmDialogProps) {
  const overlayRef = useRef<HTMLDivElement>(null);
  const titleId = useId();
  const descriptionId = useId();
  /** 取消回调每次 render 都可能换新，`Esc` 的监听只登记一次，值走 ref。 */
  const latestCancel = useRef(onCancel);

  useEffect(() => {
    latestCancel.current = onCancel;
  }, [onCancel]);

  useEffect(() => {
    function handleKeyDown(event: globalThis.KeyboardEvent) {
      if (event.key !== "Escape") return;
      event.preventDefault();
      event.stopPropagation();
      latestCancel.current();
    }
    document.addEventListener("keydown", handleKeyDown, true);
    return () => document.removeEventListener("keydown", handleKeyDown, true);
  }, []);

  useEffect(() => {
    const previous = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    overlayRef.current
      ?.querySelector<HTMLElement>("[data-autofocus]")
      ?.focus({ preventScroll: true });
    return () => {
      if (previous?.isConnected) previous.focus({ preventScroll: true });
    };
  }, []);

  function handleTab(event: KeyboardEvent<HTMLDivElement>) {
    if (event.key !== "Tab") return;
    const overlay = overlayRef.current;
    if (!overlay) return;
    const items = Array.from(overlay.querySelectorAll<HTMLElement>(FOCUSABLE));
    if (items.length === 0) return;
    const first = items[0];
    const last = items[items.length - 1];
    const active = document.activeElement;
    const inside = active instanceof HTMLElement && overlay.contains(active);
    if (event.shiftKey) {
      if (!inside || active === first) {
        event.preventDefault();
        last.focus();
      }
      return;
    }
    if (!inside || active === last) {
      event.preventDefault();
      first.focus();
    }
  }

  return (
    <div
      ref={overlayRef}
      className="fixed inset-0 z-50 flex items-center justify-center bg-background/80 px-6 animate-content-in"
      onKeyDown={handleTab}
    >
      <Panel
        blur
        inset="lg"
        className="w-full max-w-md"
        role="dialog"
        aria-modal="true"
        aria-labelledby={titleId}
        aria-describedby={descriptionId}
      >
        <h2 id={titleId} className="text-base font-bold tracking-tight">
          {title}
        </h2>
        <p id={descriptionId} className="mt-2 text-sm leading-6 text-muted-foreground">
          {description}
        </p>
        {details && details.length > 0 ? (
          <ul className="mt-3 space-y-1 border-l-2 border-border pl-3">
            {details.map((detail) => (
              <li key={detail} className="text-sm break-words">
                {detail}
              </li>
            ))}
          </ul>
        ) : null}
        {children}
        <div className="mt-5 flex justify-end gap-2">
          <Button data-autofocus variant="ghost" size="sm" disabled={busy} onClick={onCancel}>
            {cancelLabel}
          </Button>
          <Button
            size="sm"
            variant={tone === "destructive" ? "destructive" : "default"}
            disabled={busy}
            onClick={onConfirm}
          >
            {confirmLabel}
          </Button>
        </div>
      </Panel>
    </div>
  );
}
