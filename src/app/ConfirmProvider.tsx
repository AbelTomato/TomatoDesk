import { useCallback, useRef, useState, type ReactNode } from "react";

import { ConfirmDialog } from "../components/ui/ConfirmDialog";
import { ConfirmContext, type ConfirmFn, type ConfirmOptions } from "./confirm";

/**
 * 确认弹层的宿主：只渲染一个实例，页面通过 `useConfirm()` 拿 Promise。
 *
 * 同一时刻只允许一个弹层。第二请求直接当「取消」返回——否则要么两个弹层叠在一起，
 * 要么前一个 Promise 永远没人 resolve，调用方的 `await` 就挂在那儿不动了。
 */
export function ConfirmProvider({ children }: { children: ReactNode }) {
  const [options, setOptions] = useState<ConfirmOptions | null>(null);
  const pending = useRef<((result: boolean) => void) | null>(null);

  const confirm = useCallback<ConfirmFn>((next) => {
    if (pending.current) return Promise.resolve(false);
    return new Promise<boolean>((resolve) => {
      pending.current = resolve;
      setOptions(next);
    });
  }, []);

  const settle = useCallback((result: boolean) => {
    const resolve = pending.current;
    pending.current = null;
    setOptions(null);
    resolve?.(result);
  }, []);

  return (
    <ConfirmContext.Provider value={confirm}>
      {children}
      {options ? (
        <ConfirmDialog
          title={options.title}
          description={options.description}
          details={options.details}
          confirmLabel={options.confirmLabel ?? "确定"}
          cancelLabel={options.cancelLabel}
          tone={options.tone}
          onConfirm={() => settle(true)}
          onCancel={() => settle(false)}
        >
          {options.children}
        </ConfirmDialog>
      ) : null}
    </ConfirmContext.Provider>
  );
}
