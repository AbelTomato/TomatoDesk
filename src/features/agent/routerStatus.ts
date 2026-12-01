/**
 * 网关状态 → 界面文案。
 *
 * 五种结论必须分开说，不能合并成「不可用」：用户要据此决定是去启动网关、
 * 升级网关、填令牌，还是去查端口被谁占了。这四种动作完全不同。
 *
 * 另外两个维度不能漏：
 * - **实例归属**：附着在别人的实例上时要说清「外部」，否则用户会以为 Desk 管着它。
 * - **端口是否退化**：退到随机端口意味着 Codex Desktop 连不上，得单独提示。
 */

import type { AgentGatewayReport } from "../../lib/api";

export interface GatewayBadge {
  label: string;
  tone: "outline" | "success" | "warning" | "destructive";
  /** 悬停提示：优先用后端给的 `detail`，它包含原始报错。 */
  hint: string;
  /** 需要用户点一下才能继续时给出动作，否则为 `null`。 */
  action: "start" | null;
}

export function describeRouter(report: AgentGatewayReport): GatewayBadge {
  const { status, source, desktopNeedsConfig } = report;
  const address = `127.0.0.1:${status.port}`;
  const base = status.detail ?? address;
  const hint = desktopNeedsConfig
    ? `${base}（非 8787 端口，Codex Desktop 需改配置才能共用）`
    : base;
  const external = source === "attached" ? "外部 · " : "";

  switch (status.mode) {
    case "ready": {
      const version = status.version ? ` ${status.version}` : "";
      const models = status.models.length > 0 ? ` · ${status.models.length} 模型` : "";
      // 退到随机端口是「能用但别人连不上」，只写在悬停里没人会看到，所以摆进标签。
      const port = desktopNeedsConfig ? ` · 端口 ${status.port}` : "";
      return {
        label: `${external}网关${version}${models}${port}`,
        tone: "outline",
        hint,
        action: null,
      };
    }
    case "absent":
      return {
        label: "网关未启动",
        tone: "warning",
        hint,
        // 只有「没有实例」时才提供启动：配置缺失时启动也起不来，
        // 后端会把原因写进 detail，用户据此去设置页。
        action: source === "none" ? "start" : null,
      };
    case "too_old":
      return { label: "网关需升级", tone: "warning", hint, action: null };
    case "token_required":
      return { label: "网关需令牌", tone: "warning", hint, action: null };
    case "foreign":
      return { label: "端口被占用", tone: "destructive", hint, action: null };
  }
}

export interface ProviderBadge {
  label: string;
  tone: "outline" | "success" | "warning" | "destructive";
  hint: string;
}

/**
 * 上游后端健康度：网关活着不等于后端活着。
 *
 * 全部 `closed` 时返回 `null`——正常状态不该占位置。有熔断就用危险色，
 * 只有半开（正在试探恢复）用警告色，两者的处置不同：前者要去查 key 或额度，
 * 后者等着就行。
 */
export function describeProviders(report: AgentGatewayReport): ProviderBadge | null {
  const broken = report.providers.filter((provider) => provider.breaker !== "closed");
  if (broken.length === 0) return null;

  const open = broken.filter((provider) => provider.breaker === "open").length;
  const hint = broken
    .map((provider) => {
      const state = provider.breaker === "open" ? "熔断" : "半开";
      const error = provider.lastError ? `：${provider.lastError}` : "";
      const queue = provider.queueDepth > 0 ? `，排队 ${provider.queueDepth}` : "";
      return `${provider.id} ${state}${queue}${error}`;
    })
    .join("；");

  return {
    label: open > 0 ? `${open} 后端熔断` : `${broken.length} 后端恢复中`,
    tone: open > 0 ? "destructive" : "warning",
    hint,
  };
}
