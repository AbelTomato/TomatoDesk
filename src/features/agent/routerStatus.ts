/**
 * 网关状态 → 界面文案。
 *
 * 五种结论必须分开说，不能合并成「不可用」：用户要据此决定是去启动网关、
 * 升级网关、填令牌，还是去查端口被谁占了。这四种动作完全不同。
 */

import type { AgentRouterStatus } from "../../lib/api";

export interface GatewayBadge {
  label: string;
  tone: "outline" | "success" | "warning" | "destructive";
  /** 悬停提示：优先用后端给的 `detail`，它包含原始报错。 */
  hint: string;
}

export function describeRouter(status: AgentRouterStatus): GatewayBadge {
  const address = `127.0.0.1:${status.port}`;
  const hint = status.detail ?? address;
  switch (status.mode) {
    case "ready": {
      const version = status.version ? ` ${status.version}` : "";
      const models = status.models.length > 0 ? ` · ${status.models.length} 模型` : "";
      return { label: `网关${version}${models}`, tone: "outline", hint };
    }
    case "absent":
      return { label: "网关未启动", tone: "warning", hint: status.detail ?? `${address} 无服务` };
    case "too_old":
      return { label: "网关需升级", tone: "warning", hint };
    case "token_required":
      return { label: "网关需令牌", tone: "warning", hint };
    case "foreign":
      return { label: "端口被占用", tone: "destructive", hint };
  }
}
