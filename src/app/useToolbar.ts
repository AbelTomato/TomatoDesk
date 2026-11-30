import { createContext, useContext, useLayoutEffect } from "react";

export interface Crumb {
  /** 当前页标题，顶栏里显示为常规字重的前景色。 */
  title: string;
  /** 标题后的次要信息：计数、同步状态、版本号等，等宽小字。 */
  meta?: string | null;
}

export interface ToolbarState {
  crumb: Crumb | null;
  setCrumb: (crumb: Crumb | null) => void;
}

/**
 * 顶栏数据的上下文。放在单独文件里是为了让 `toolbar.tsx` 只导出组件，
 * 否则 react-refresh 会退化成整页刷新。
 */
export const ToolbarContext = createContext<ToolbarState | null>(null);

function useToolbarState(): ToolbarState {
  const state = useContext(ToolbarContext);
  if (!state) throw new Error("顶栏相关的 hook 只能用在 ToolbarProvider 内");
  return state;
}

/** `TopBar` 用：当前页面注册的面包屑，未注册时为 `null`。 */
export function useToolbarCrumb(): Crumb | null {
  return useToolbarState().crumb;
}

/**
 * 页面用：把标题与计数注册到顶栏，卸载时清空。
 * 依赖只取 `title` / `meta` 两个原始值，调用处每次 render 新建对象不会造成重复提交。
 * 用 layout effect 注册，切页时不会先闪一帧上一页的标题。
 */
export function useToolbarSlot(crumb: Crumb | null) {
  const { setCrumb } = useToolbarState();
  const title = crumb?.title ?? null;
  const meta = crumb?.meta ?? null;

  useLayoutEffect(() => {
    setCrumb(title === null ? null : { title, meta });
    return () => setCrumb(null);
  }, [setCrumb, title, meta]);
}
