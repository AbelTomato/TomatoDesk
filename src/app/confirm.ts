import { createContext, useContext, type ReactNode } from "react";

import type { ConfirmTone } from "../components/ui/ConfirmDialog";

export interface ConfirmOptions {
  title: string;
  description: ReactNode;
  /** 需要逐条列出时给前几条。 */
  details?: string[];
  confirmLabel?: string;
  cancelLabel?: string;
  tone?: ConfirmTone;
  children?: ReactNode;
}

/**
 * 弹一个确认框，`resolve` 成用户的选择。
 *
 * 返回 Promise 而不是回调，是为了让导航守卫能直接 `return confirm(...)`：
 * 守卫本来就要回答「能不能离开」，异步弹层只是把这个回答推迟到用户点完为止。
 */
export type ConfirmFn = (options: ConfirmOptions) => Promise<boolean>;

export const ConfirmContext = createContext<ConfirmFn | null>(null);

export function useConfirm(): ConfirmFn {
  const confirm = useContext(ConfirmContext);
  if (!confirm) throw new Error("确认弹层的 hook 只能用在 ConfirmProvider 内");
  return confirm;
}
