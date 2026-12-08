/**
 * 总开关关着时的对话页提示。
 *
 * 与 `ProviderBanner` 分开：那个回答「为什么没有可用的 Agent」，这个回答
 * 「功能被我关掉了」——两者的下一步动作完全不同（去启用 harness vs 去打开开关）。
 * 文案必须点明「历史还在」，否则用户第一反应是记录丢了。
 */

import { useNavigation } from "../../app/useNavigation";
import { Button } from "../../components/ui";

function AgentDisabledBanner() {
  const { replace } = useNavigation();

  return (
    <div className="callout callout-warning mx-5 mt-4 rounded-md px-4 py-3 text-sm sm:mx-7">
      <div className="flex flex-wrap items-start justify-between gap-3">
        <div className="min-w-0 space-y-1">
          <p className="font-medium">对话 Agent 已关闭</p>
          <p className="text-muted-foreground leading-6">
            历史会话仍可查看，但新建会话与发送消息都已停止；应用启动时也不再探测 Agent。
            这是设置里的总开关，不是数据被删除。
          </p>
        </div>
        <div className="flex shrink-0 gap-2">
          <Button
            variant="outline"
            size="sm"
            onClick={() => replace({ kind: "view", view: "settings" })}
          >
            去设置页打开
          </Button>
        </div>
      </div>
    </div>
  );
}

export default AgentDisabledBanner;
