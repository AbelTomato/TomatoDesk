import { useEffect, useRef } from "react";

import { useNavigation } from "./useNavigation";

/**
 * 页面注册一个「现在能不能离开」的守卫：返回 false 就拦下这次后退 / 前进。
 *
 * 回调每次 render 都可能换新（它要读 dirty、saving 这些实时状态），所以只把最新值
 * 放进 ref，向导航栈注册的包装函数只登记一次；卸载时自动注销。
 */
export function useNavigationGuard(guard: () => boolean) {
  const { registerGuard } = useNavigation();
  const latest = useRef(guard);

  useEffect(() => {
    latest.current = guard;
  }, [guard]);

  useEffect(() => registerGuard(() => latest.current()), [registerGuard]);
}
