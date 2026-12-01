/**
 * 未探测到 harness 时的引导态。
 *
 * M1 没有真实 harness，所以这里直接把「怎么把假 agent 跑起来」写清楚；
 * M2 接入真实描述符后，文案改为安装引导，结构不变。
 */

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
  return (
    <div className="callout callout-warning mx-5 mt-4 rounded-md px-4 py-3 text-sm sm:mx-7">
      <div className="flex flex-wrap items-start justify-between gap-3">
        <div className="min-w-0 space-y-1">
          <p className="font-medium">还没有可用的后端</p>
          <p className="text-muted-foreground leading-6">
            M1 用假 agent 验证链路：先在 `src-tauri` 下执行 `cargo build --features fixtures --bin
            fake-acp-agent`，再点「重新探测」。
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
        <Button variant="outline" size="sm" disabled={probing} onClick={onProbe}>
          {probing ? "探测中…" : "重新探测"}
        </Button>
      </div>
    </div>
  );
}

export default ProviderBanner;
