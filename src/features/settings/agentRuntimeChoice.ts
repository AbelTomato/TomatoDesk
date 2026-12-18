import type { AgentHarness, AgentProbeStatus, AgentProvider } from "../../lib/api";

/**
 * 与后端 `pick_default_provider` 同一条规则：先排除本机跑不起来的，
 * 再按「探测通过优先 → harness 优先级 → id」排序。
 *
 * 前端算一遍只为了高亮「自动」选中的那一项；真源在后端，规则变化时两处都要改。
 */
export const HARNESS_PRIORITY: Record<AgentHarness, number> = {
  tomato_agent: 0,
  codex: 1,
  opencode: 2,
  custom: 3,
};

function isUnavailable(status: AgentProbeStatus): boolean {
  return status === "missing" || status === "not_installed";
}

export function pickDefaultProvider(list: AgentProvider[]): AgentProvider | null {
  const candidates = list.filter((provider) => provider.enabled);
  if (candidates.length === 0) return null;
  return [...candidates].sort(
    (left, right) =>
      Number(isUnavailable(left.probeStatus)) - Number(isUnavailable(right.probeStatus)) ||
      Number(left.probeStatus !== "ok") - Number(right.probeStatus !== "ok") ||
      HARNESS_PRIORITY[left.harness] - HARNESS_PRIORITY[right.harness] ||
      left.id.localeCompare(right.id),
  )[0];
}

/**
 * 当前生效的 Agent：
 * - 已保存过选择且该 harness 仍存在并启用 → 选中的那个（`auto: false`）；
 * - 从未选择，或选择已失效（被删 / 被禁用）→ 自动挑出的那个（`auto: true`），
 *   与后端 `create_conversation` 的回退一致。
 */
export function resolveCurrentProvider(
  providers: AgentProvider[],
  selectedProviderId: string | null,
): { current: AgentProvider | null; auto: boolean } {
  const selected = selectedProviderId?.trim();
  if (selected) {
    const explicit = providers.find((provider) => provider.id === selected && provider.enabled);
    if (explicit) return { current: explicit, auto: false };
  }
  return { current: pickDefaultProvider(providers), auto: true };
}
