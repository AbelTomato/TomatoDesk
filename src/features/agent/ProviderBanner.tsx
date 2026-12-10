/**
 * 未探测到可用 harness 时的引导态。
 *
 * 只在「一个能用的都没有」时出现，所以文案必须回答「下一步去哪」：
 * 用户要么去设置页启用/指路径，要么点重新探测。这里不解释内部结构
 * （fake agent、fixtures、描述符），那些是开发文档的事。
 */

import { useNavigation } from "../../app/useNavigation";
import { Button, StatusIcon, type StatusTone } from "../../components/ui";
import type { AgentProvider } from "../../lib/api";

/** 每种探测状态对应一个动作，别让用户对着「启动失败」猜是缺文件还是版本不对。 */
const marks: Record<
  AgentProvider["probeStatus"],
  { tone: StatusTone; text: string; hint: string }
> = {
  unknown: { tone: "neutral", text: "未探测", hint: "点「重新探测」" },
  ok: { tone: "success", text: "可用", hint: "已握手成功" },
  missing: {
    tone: "warning",
    text: "未安装",
    hint: "去设置页确认安装位置，或改用 TomatoAgent",
  },
  not_installed: {
    tone: "warning",
    text: "未下载",
    hint: "首次使用要联网下载适配器（约 170MB），装好后重新探测",
  },
  failed: { tone: "danger", text: "启动失败", hint: "常见是版本不兼容，看后面的错误详情" },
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
          <p className="text-muted-foreground leading-6">去设置页启用一个，并确认网关已启动。</p>
          <ul className="space-y-0.5">
            {providers.map((provider) => {
              const mark = marks[provider.probeStatus];
              return (
                <li key={provider.id} className="flex flex-wrap items-center gap-x-2 gap-y-0.5">
                  <span className="font-mono text-xs text-muted-foreground">{provider.label}</span>
                  <StatusIcon tone={mark.tone} label={mark.text} title={mark.hint} />
                  {provider.lastError ? (
                    <span className="text-xs leading-5 break-words text-warning">
                      {provider.lastError}
                    </span>
                  ) : null}
                </li>
              );
            })}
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
