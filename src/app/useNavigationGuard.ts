import { useEffect, useRef } from "react";

import type { NavigationGuard } from "./navigation";
import { useNavigation } from "./useNavigation";

/**
 * 页面注册一个「现在能不能离开」的守卫：返回 false 就拦下这次后退 / 前进。
 * 可以直接返回 `confirm(...)` 的 Promise——自绘弹层要等用户点完才知道答案。
 *
 * 回调每次 render 都可能换新（它要读 dirty、saving 这些实时状态），所以只把最新值
 * 放进 ref，向导航栈注册的包装函数只登记一次；卸载时自动注销。
 */
export function useNavigationGuard(guard: NavigationGuard) {
  const { registerGuard } = useNavigation();
  const latest = useRef(guard);

  useEffect(() => {
    latest.current = guard;
  }, [guard]);

  useEffect(() => registerGuard(() => latest.current()), [registerGuard]);
}
