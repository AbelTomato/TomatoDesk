/**
 * 对话页：左会话列表（窄屏折叠）+ 右消息流 + 输入框。
 *
 * 这一屏是第七个导航视图，不占右侧常驻面板——后者要改 `main` 的 flex 契约，
 * 留到 v1.1。
 */

import { useCallback, useEffect, useMemo, useState } from "react";

import { useToolbarSlot } from "../../app/useToolbar";
import { Badge, Button, Row } from "../../components/ui";
import { ensureAgentGateway, getAgentRouterStatus, type AgentGatewayReport } from "../../lib/api";
import { formatRelative } from "../../lib/format";
import { agentStore, hasUsableProvider, MESSAGE_WINDOW } from "./agentStore";
import Composer from "./Composer";
import MessageList from "./MessageList";
import ProviderBanner from "./ProviderBanner";
import { describeProviders, describeRouter } from "./routerStatus";
import { useAgentState } from "./useAgentStore";
import { useAgentStream } from "./useAgentStream";

/** 只在本次应用运行中探测一次：每次切回对话页都起进程探测没有必要。 */
let bootstrapped = false;

function ChatPage() {
  useAgentStream();
  const state = useAgentState();
  const [probing, setProbing] = useState(false);
  const [gateway, setGateway] = useState<AgentGatewayReport | null>(null);
  const [startingGateway, setStartingGateway] = useState(false);

  useEffect(() => {
    if (bootstrapped) return;
    bootstrapped = true;
    void agentStore.bootstrap();
  }, []);

  // 网关探测与 harness 探测分开：一个是「能不能出网」，一个是「有没有 agent 跑」。
  // 两者都不阻塞页面渲染，失败就停在「探测中」的文案上，不弹错。
  useEffect(() => {
    let alive = true;
    void getAgentRouterStatus()
      .then((report) => {
        if (alive) setGateway(report);
      })
      .catch(() => undefined);
    return () => {
      alive = false;
    };
  }, []);

  /**
   * 用户点「启动网关」：托管模式下由 Desk 拉起 Router。
   * 失败不弹错——后端已经把原因写进 `detail`，再只读探测一次就能拿到最新结论。
   */
  const startGateway = useCallback(async () => {
    setStartingGateway(true);
    try {
      setGateway(await ensureAgentGateway());
    } catch {
      setGateway(await getAgentRouterStatus().catch(() => null));
    } finally {
      setStartingGateway(false);
    }
  }, []);

  const usable = hasUsableProvider(state.providers);
  const streaming = state.streamingId !== null;
  const activeConversation = state.conversations.find(
    (conversation) => conversation.id === state.activeId,
  );

  const providerLabel = useMemo(() => {
    const provider = state.providers.find((item) => item.probeStatus === "ok");
    if (provider) return provider.label;
    return "无可用后端";
  }, [state.providers]);

  const actions = useMemo(() => {
    const badge = gateway ? describeRouter(gateway) : null;
    const providers = gateway ? describeProviders(gateway) : null;
    return (
      <div className="flex items-center gap-2">
        {badge ? (
          <Badge tone={badge.tone} title={badge.hint}>
            {badge.label}
          </Badge>
        ) : null}
        {badge?.action === "start" ? (
          <Button
            size="sm"
            variant="outline"
            disabled={startingGateway}
            onClick={() => void startGateway()}
          >
            {startingGateway ? "启动中" : "启动网关"}
          </Button>
        ) : null}
        {providers ? (
          <Badge tone={providers.tone} title={providers.hint}>
            {providers.label}
          </Badge>
        ) : null}
        <Badge tone="outline">{providerLabel}</Badge>
        <Button size="sm" variant="ghost" onClick={() => void agentStore.createConversation()}>
          新对话
        </Button>
      </div>
    );
  }, [gateway, startingGateway, providerLabel, startGateway]);

  useToolbarSlot({
    title: "对话",
    meta: activeConversation?.title ?? null,
    actions,
  });

  async function reprobe() {
    setProbing(true);
    try {
      await agentStore.bootstrap();
    } finally {
      setProbing(false);
    }
  }

  return (
    <div className="flex min-h-0 flex-1">
      <aside className="hidden w-56 shrink-0 flex-col border-r border-border lg:flex">
        <div className="flex items-center justify-between px-3 py-2">
          <span className="text-xs font-medium text-muted-foreground">会话</span>
          <Button size="sm" variant="ghost" onClick={() => void agentStore.createConversation()}>
            新建
          </Button>
        </div>
        <div className="min-h-0 flex-1 overflow-y-auto px-2 pb-2">
          {state.conversations.map((conversation) => (
            <Row
              key={conversation.id}
              active={conversation.id === state.activeId}
              onClick={() => void agentStore.selectConversation(conversation.id)}
              trailing={
                <span className="font-mono text-xs text-muted-foreground">
                  {formatRelative(conversation.lastMessageAt ?? conversation.createdAt)}
                </span>
              }
            >
              {conversation.title}
            </Row>
          ))}
          {state.conversations.length === 0 && !state.loading ? (
            <p className="px-3 py-2 text-xs text-muted-foreground">还没有会话。</p>
          ) : null}
        </div>
      </aside>

      <section className="flex min-h-0 min-w-0 flex-1 flex-col">
        {!state.loading && !usable ? (
          <ProviderBanner
            providers={state.providers}
            probing={probing}
            onProbe={() => void reprobe()}
          />
        ) : null}

        {state.error ? (
          <div className="callout callout-error mx-5 mt-4 rounded-md px-4 py-2 text-sm sm:mx-7">
            {state.error}
          </div>
        ) : null}

        <MessageList
          messages={state.messages}
          canLoadOlder={state.messages.length >= MESSAGE_WINDOW}
          onLoadOlder={() => void agentStore.loadOlder()}
        />

        <Composer
          disabled={!usable || !state.activeId}
          streaming={streaming}
          onSend={(text) => void agentStore.send(text)}
          onCancel={() => void agentStore.cancel()}
        />
      </section>
    </div>
  );
}

export default ChatPage;
