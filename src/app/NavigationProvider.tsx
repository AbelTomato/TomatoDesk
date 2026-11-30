import { useCallback, useMemo, useReducer, useRef, type ReactNode } from "react";

import { navigationReducer, type NavigationState } from "./navigation";
import { NavigationContext, type NavigationApi } from "./useNavigation";

/**
 * 导航栈的宿主：持有 reducer 状态与守卫登记表，向前后移动时先过守卫。
 * 守卫按注册顺序依次调用，任一返回 false 即中止，栈与画面都不动。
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
  const guards = useRef(new Set<() => boolean>());

  const registerGuard = useCallback((guard: () => boolean) => {
    guards.current.add(guard);
    return () => {
      guards.current.delete(guard);
    };
  }, []);

  // 守卫里可能弹确认框，必须在 dispatch 之前同步跑完。
  const passesGuards = useCallback(() => {
    for (const guard of guards.current) {
      if (!guard()) return false;
    }
    return true;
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
        if (canBack && passesGuards()) dispatch({ type: "back" });
      },
      forward: () => {
        if (canForward && passesGuards()) dispatch({ type: "forward" });
      },
      jumpTo: (index) => {
        if (index < 0 || index >= state.index) return;
        if (passesGuards()) dispatch({ type: "jump", index });
      },
      reset: (route) => dispatch({ type: "reset", route }),
      registerGuard,
    };
  }, [passesGuards, registerGuard, state]);

  return <NavigationContext.Provider value={value}>{children}</NavigationContext.Provider>;
}
