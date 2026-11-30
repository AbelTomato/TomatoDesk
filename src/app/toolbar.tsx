import { useMemo, useState, type ReactNode } from "react";

import {
  ToolbarRegistryContext,
  ToolbarViewContext,
  type Crumb,
  type ToolbarRegistration,
  type ToolbarRegistry,
} from "./useToolbar";

/**
 * 顶栏数据的来源：页面把「标题 + 计数 + 主操作」注册进来，`TopBar` 从里面读。
 *
 * 结构按层级取最深的一条，而不是简单的「最后注册的一条」：随记详情是压在两栏
 * 之上的覆盖层，底下列表页会继续注册（计数刷新时会重新提交），用单槽会被顶掉。
 *
 * 放在 `section` 外层、`children` 的元素引用不变，页面不会因为顶栏更新而重渲染。
 */
export function ToolbarProvider({ children }: { children: ReactNode }) {
  const [entries, setEntries] = useState<ToolbarRegistration[]>([]);

  const registry = useMemo<ToolbarRegistry>(
    () => ({
      register: (registration) =>
        setEntries((current) => {
          const index = current.findIndex((entry) => entry.id === registration.id);
          if (index === -1) return [...current, registration];
          // 同一条重复注册只更新内容；位置不动，同层排序才是稳定的。
          const next = current.slice();
          next[index] = registration;
          return next;
        }),
      unregister: (id) =>
        setEntries((current) =>
          current.some((entry) => entry.id === id)
            ? current.filter((entry) => entry.id !== id)
            : current,
        ),
    }),
    [],
  );

  const crumb = useMemo(() => topCrumb(entries), [entries]);

  return (
    <ToolbarRegistryContext.Provider value={registry}>
      <ToolbarViewContext.Provider value={crumb}>{children}</ToolbarViewContext.Provider>
    </ToolbarRegistryContext.Provider>
  );
}

/** 层级最高的那条；同层时取后注册的，与「后挂载的覆盖层在上」一致。 */
function topCrumb(entries: ToolbarRegistration[]): Crumb | null {
  let top: ToolbarRegistration | null = null;
  for (const entry of entries) {
    if (!top || entry.layer >= top.layer) top = entry;
  }
  return top ? top.crumb : null;
}
