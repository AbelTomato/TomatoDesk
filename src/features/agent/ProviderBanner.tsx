/**
 * 未探测到可用 harness 时的引导态。
 *
 * 只在「一个能用的都没有」时出现，所以文案必须回答「下一步去哪」：
 * 用户要么去设置页启用/指路径，要么点重新探测。这里不解释内部结构
 * （fake agent、fixtures、描述符），那些是开发文档的事。
 */

import { useNavigation } from "../../app/useNavigation";
import { Button } from "../../components/ui";
import type { AgentProvider } from "../../lib/api";

const statusLabels: Record<AgentProvider["probeStatus"], string> = {
  unknown: "未探测",
  ok: "可用",
  missing: "未安装",
  failed: "启动失败",
};

interface ProviderBannerProps {
  providers: AgentProvider[];
  probing: boolean;
  onProbe: () => void;
}

function ProviderBanner({ providers, probing, onProbe }: ProviderBannerProps) {
  const { replace } = useNavigation();

  return (
    <div className="callout callout-warning mx-5 mt-4 rounded-md px-4 py-3 text-sm sm:mx-7">
      <div className="flex flex-wrap items-start justify-between gap-3">
        <div className="min-w-0 space-y-1">
          <p className="font-medium">还没有可用的 Agent</p>
          <p className="text-muted-foreground leading-6">
            去设置页启用一个 Agent 并确认网关已启动。TomatoAgent 随安装包提供；Codex 需要本机装有
            Node.js。
          </p>
          <ul className="space-y-0.5 text-xs text-muted-foreground">
            {providers.map((provider) => (
              <li key={provider.id} className="font-mono">
                {provider.label} · {statusLabels[provider.probeStatus]}
                {provider.lastError ? ` · ${provider.lastError}` : ""}
              </li>
            ))}
          </ul>
        </div>
        <div className="flex shrink-0 gap-2">
          <Button variant="outline" size="sm" disabled={probing} onClick={onProbe}>
            {probing ? "探测中…" : "重新探测"}
          </Button>
          <Button
            variant="ghost"
            size="sm"
            onClick={() => replace({ kind: "view", view: "settings" })}
          >
            去设置
          </Button>
        </div>
      </div>
    </div>
  );
}

export default ProviderBanner;
