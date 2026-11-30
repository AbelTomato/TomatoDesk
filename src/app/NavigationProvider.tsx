import { useCallback, useMemo, useReducer, useRef, type ReactNode } from "react";

import {
  navigationReducer,
  runNavGuards,
  type NavigationAction,
  type NavigationGuard,
  type NavigationState,
} from "./navigation";
import { NavigationContext, type NavigationApi } from "./useNavigation";

/**
 * 导航栈的宿主：持有 reducer 状态与守卫登记表，向前后移动时先过守卫。
 * 守卫按注册顺序依次调用，任一返回 false 即中止，栈与画面都不动。
 *
 * 守卫可能是异步的（自绘确认弹层要等用户点完），所以移动本身也是一条 Promise 链：
 * 等待期间用 `pending` 挡住重复请求，否则连点两下会跑两遍守卫、叠出两个弹层。
 */
export function NavigationProvider({
  initial,
  children,
}: {
  /** 初始历史，由 `parseInitialNavigation` 从 URL 展开。 */
  initial: NavigationState;
  children: ReactNode;
}) {
  const [state, dispatch] = useReducer(navigationReducer, initial);
  const guards = useRef(new Set<NavigationGuard>());
  const pending = useRef(false);

  const registerGuard = useCallback((guard: NavigationGuard) => {
    guards.current.add(guard);
    return () => {
      guards.current.delete(guard);
    };
  }, []);

  /**
   * 守卫里可能弹确认框，必须在 dispatch 之前跑完；异步守卫 resolve 之后
   * 那一屏可能已经不该走了（比如记录被删掉），但栈没动，守卫看到的仍是当前页，
   * 所以这里不再复核，按守卫的答案执行。
   */
  const move = useCallback(async (action: NavigationAction) => {
    if (pending.current) return;
    pending.current = true;
    try {
      if (await runNavGuards(guards.current)) dispatch(action);
    } catch {
      // 守卫自己抛错时按「拦下」处理：宁可不跳，也不要把栈和画面对齐成两半。
    } finally {
      pending.current = false;
    }
  }, []);

  const value = useMemo<NavigationApi>(() => {
    const canBack = state.index > 0;
    const canForward = state.index + 1 < state.entries.length;
    return {
      state,
      route: state.entries[state.index],
      canBack,
      canForward,
      replace: (route) => dispatch({ type: "replace", route }),
      push: (route) => dispatch({ type: "push", route }),
      back: () => {
        if (canBack) void move({ type: "back" });
      },
      forward: () => {
        if (canForward) void move({ type: "forward" });
      },
      jumpTo: (index) => {
        if (index < 0 || index >= state.index) return;
        void move({ type: "jump", index });
      },
      reset: (route) => dispatch({ type: "reset", route }),
      registerGuard,
    };
  }, [move, registerGuard, state]);

  return <NavigationContext.Provider value={value}>{children}</NavigationContext.Provider>;
}
