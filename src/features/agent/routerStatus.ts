/**
 * 网关状态 → 界面文案。
 *
 * 一条原则：**正常态不占位置**。对话页顶栏只回答「现在能不能出网」，模型选择器
 * 已经移进输入框。网关的版本、端口、模型数、实例归属都是运维信息，只在出问题时
 * 才值得占用那一行；平时它们应该待在设置页。
 *
 * 异常态必须分开说，不能合并成「不可用」：用户要据此决定是去启动网关、
 * 升级网关、填令牌，还是去查端口被谁占了。这四种动作完全不同。
 */

import type { AgentGatewayReport, RouterConfig } from "../../lib/api";

export interface GatewayBadge {
  label: string;
  tone: "outline" | "success" | "warning" | "destructive";
  /** 悬停提示：优先用后端给的 `detail`，它包含原始报错。 */
  hint: string;
  /** 需要用户点一下才能继续时给出动作，否则为 `null`。 */
  action: "start" | null;
}

/**
 * 只有需要用户动手时才返回徽标；网关正常运行时返回 `null`。
 *
 * 退到随机端口（`desktopNeedsConfig`）也归到「不需要在对话页提示」：Desk 自己的
 * 请求照样能通，受影响的只是 Codex Desktop 共用——那条提示归设置页。
 */
export function describeRouter(report: AgentGatewayReport): GatewayBadge | null {
  const { status, source } = report;
  const address = `127.0.0.1:${status.port}`;
  const hint = status.detail ?? address;

  switch (status.mode) {
    case "ready":
      return null;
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

/**
 * 状态枚举 → 中文短标签。
 *
 * 设置页只显示徽章、不显示动作，所以单独给一份；对话页需要的是完整判断
 * （含 `action`），走 `describeRouter`。两处共用同一套措辞，避免同一种状态
 * 在一个页面叫「网关未启动」、在另一个页面露成 `ABSENT`。
 */
export function routerModeLabel(mode: AgentGatewayReport["status"]["mode"]): string {
  switch (mode) {
    case "ready":
      return "就绪";
    case "absent":
      return "网关未启动";
    case "too_old":
      return "网关需升级";
    case "token_required":
      return "网关需令牌";
    case "foreign":
      return "端口被占用";
  }
}

/**
 * 静默回退的判据：仅当网关 `ready` 且 `/v1/models` 非空时返回这份列表。
 *
 * 网关没就绪或列表为空时返回 `null`——调用方必须保持原值不动，不能拿
 * `router.toml` 的配置模型去猜网关认不认，否则会在离线时误改会话模型。
 */
export function liveModelsFrom(gateway: AgentGatewayReport | null): string[] | null {
  if (!gateway || gateway.status.mode !== "ready") return null;
  const models = gateway.status.models.map((model) => model.trim()).filter(Boolean);
  return models.length > 0 ? models : null;
}

/**
 * 选择器的可选模型：网关就绪时用 `/v1/models`（与静默回退同一来源），
 * 否则回落到 `router.toml` 的配置模型——离线时下拉不该是空的。
 */
export function modelOptionsFrom(
  gateway: AgentGatewayReport | null,
  configModels: string[],
): string[] {
  return liveModelsFrom(gateway) ?? configModels;
}

/**
 * 从 `router.toml` 收集模型名，作为网关离线时的兜底。
 *
 * 与 Router 的 `/v1/models` 同一套来源：显式路由的 `model` 加上每个 provider
 * 的 `models` 键。网关没起来时下拉不该是空的——配置里明明有模型可选。
 */
export function modelsFromConfig(config: RouterConfig): string[] {
  const models = new Set<string>();
  for (const route of config.routes ?? []) {
    const model = route.model?.trim();
    if (model && model !== "*") models.add(model);
  }
  for (const provider of config.providers ?? []) {
    for (const model of Object.keys(provider.models ?? {})) {
      const name = model.trim();
      if (name) models.add(name);
    }
  }
  return [...models].sort((left, right) => left.localeCompare(right));
}
