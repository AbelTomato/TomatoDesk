import { useMemo, useState, type ReactNode } from "react";

import { ToolbarContext, type Crumb } from "./useToolbar";

/**
 * 顶栏数据的来源：页面把「标题 + 计数」交给它，`TopBar` 从里面读。
 * 放在 `section` 外层，`children` 的元素引用不变，页面不会因为面包屑更新而重渲染。
 */
export function ToolbarProvider({ children }: { children: ReactNode }) {
  const [crumb, setCrumb] = useState<Crumb | null>(null);
  const value = useMemo(() => ({ crumb, setCrumb }), [crumb]);
  return <ToolbarContext.Provider value={value}>{children}</ToolbarContext.Provider>;
}
