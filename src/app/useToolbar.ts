import { createContext, useContext, useLayoutEffect, useRef, type ReactNode } from "react";

export interface Crumb {
  /** 当前页标题，顶栏里显示为常规字重的前景色。 */
  title: string;
  /** 标题后的次要信息：计数、同步状态、版本号等，等宽小字。 */
  meta?: string | null;
  /** 顶栏右侧主操作；随记详情用它放「放弃 / 保存」。 */
  actions?: ReactNode;
  /**
   * 层级。覆盖层用 `1` 压住底下的宿主页：宿主页因为计数刷新重新注册时
   * 只更新自己的那条，不会把覆盖层的标题和按钮顶掉。
   */
  layer?: number;
}

export interface ToolbarRegistration {
  id: number;
  layer: number;
  crumb: Crumb;
}

export interface ToolbarRegistry {
  register: (registration: ToolbarRegistration) => void;
  unregister: (id: number) => void;
}

/**
 * 两个上下文分开是为了不动页面：注册接口是稳定引用，页面订阅它不会因为
 * 顶栏内容变化而重渲染，也就没有「注册 → 重渲染 → 再注册」的循环。
 */
export const ToolbarRegistryContext = createContext<ToolbarRegistry | null>(null);
/** `TopBar` 用：当前最深一层注册的面包屑，未注册时为 `null`。 */
export const ToolbarViewContext = createContext<Crumb | null>(null);

/** 注册顺序即挂载顺序，同层时后挂载的（覆盖层）胜出。 */
let nextSlotId = 0;

/** `TopBar` 用：当前最深一层注册的面包屑。 */
export function useToolbarCrumb(): Crumb | null {
  return useContext(ToolbarViewContext);
}

/**
 * 页面用：把标题、计数与主操作注册到顶栏，卸载时自动注销。
 *
 * 依赖只取 `title` / `meta` / `actions` / `layer` 这几个原始值，调用处每次 render
 * 新建对象不会造成重复提交；`actions` 每次 render 都是新元素，所以调用处要用
 * `useMemo` 固定引用，否则每次重渲染都会往顶栏提交一次。
 * 用 layout effect 注册，切页时不会先闪一帧上一页的标题。
 */
export function useToolbarSlot(crumb: Crumb | null) {
  const registry = useContext(ToolbarRegistryContext);
  if (!registry) throw new Error("顶栏相关的 hook 只能用在 ToolbarProvider 内");

  const idRef = useRef(0);
  if (idRef.current === 0) idRef.current = ++nextSlotId;

  const title = crumb?.title ?? null;
  const meta = crumb?.meta ?? null;
  const actions = crumb?.actions ?? null;
  const layer = crumb?.layer ?? 0;

  useLayoutEffect(() => {
    // 传 null 表示「这一层暂时不提供标题」，把位置让给下面一层。
    if (title === null) return;
    registry.register({ id: idRef.current, layer, crumb: { title, meta, actions } });
    return () => registry.unregister(idRef.current);
  }, [actions, layer, meta, registry, title]);
}
