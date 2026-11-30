import { createContext, useContext } from "react";

import type { NavigationGuard, NavigationState, Route } from "./navigation";

export interface NavigationApi {
  state: NavigationState;
  /** 当前栈顶条目。 */
  route: Route;
  canBack: boolean;
  canForward: boolean;
  /** 侧边栏切换、同层切条目：改写栈顶，不加深栈。 */
  replace: (route: Route) => void;
  /** 进入下一层（列表 → 详情）：加一条历史，后退能回到原处。 */
  push: (route: Route) => void;
  /** 后退一层。执行前先跑完所有守卫，任一拦下就原地不动。 */
  back: () => void;
  forward: () => void;
  /** 面包屑跳转：只用来往上退，同样过守卫。 */
  jumpTo: (index: number) => void;
  reset: (route: Route) => void;
  /** 页面注册「能不能离开」的守卫（可异步），返回取消注册的函数。 */
  registerGuard: (guard: NavigationGuard) => () => void;
}

/**
 * 导航上下文。放在单独文件里，`NavigationProvider.tsx` 只负责组件本身，
 * 否则 react-refresh 会因为同文件既导出组件又导出 hook 而退化成整页刷新。
 */
export const NavigationContext = createContext<NavigationApi | null>(null);

export function useNavigation(): NavigationApi {
  const api = useContext(NavigationContext);
  if (!api) throw new Error("导航相关的 hook 只能用在 NavigationProvider 内");
  return api;
}
