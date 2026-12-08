/**
 * 对话页：左会话列表（窄屏折叠）+ 右消息流 + 输入框。
 *
 * 顶栏只回答两个问题：**用哪个 Agent、用哪个模型**。网关的版本、端口、模型数
 * 是运维信息，正常时不占位置——只在需要用户动手时（未启动、需升级、需令牌、
 * 端口被占、上游熔断）才出一条提示。
 *
 * 两个选择器都只影响「下一次新建」：会话归属在创建时就写进库，改这里不该偷偷
 * 改已有会话。ACP 会话是长进程，换 Agent 或模型必须重建 session，那是 v1.1 的事。
 */

import { useCallback, useEffect, useMemo, useState } from "react";
import { Trash2 } from "lucide-react";

import { useConfirm } from "../../app/confirm";
import { useToolbarSlot } from "../../app/useToolbar";
import { Badge, Button, Row, Select } from "../../components/ui";
import {
  ensureAgentGateway,
  getAgentEnabled,
  getAgentRouterConfig,
  getAgentRouterStatus,
  type AgentGatewayReport,
} from "../../lib/api";
import { formatRelative } from "../../lib/format";
import {
  agentStore,
  hasUsableProvider,
  MESSAGE_WINDOW,
  type NewConversationChoice,
} from "./agentStore";
import AgentDisabledBanner from "./AgentDisabledBanner";
import Composer from "./Composer";
import MessageList from "./MessageList";
import ProviderBanner from "./ProviderBanner";
import { describeProviders, describeRouter, modelsFromConfig } from "./routerStatus";
import { useAgentState } from "./useAgentStore";
import { useAgentStream } from "./useAgentStream";

/** 只在本次应用运行中探测一次：每次切回对话页都起进程探测没有必要。 */
let bootstrapped = false;

function ChatPage() {
  useAgentStream();
  const state = useAgentState();
  const confirm = useConfirm();
  const [probing, setProbing] = useState(false);
  const [gateway, setGateway] = useState<AgentGatewayReport | null>(null);
  const [startingGateway, setStartingGateway] = useState(false);
  /** 总开关。`null` = 还没读出来：这时不拦发送，避免把「读取中」当成关闭。 */
  const [agentEnabled, setAgentEnabled] = useState<boolean | null>(null);
  // 网关离线时的模型兜底：配置里明明有模型，下拉不该是空的。
  const [configModels, setConfigModels] = useState<string[]>([]);
  // 只影响「下一次新建」：已有会话的归属在创建时就定了，改这里不该偷偷改它们。
  const [choice, setChoice] = useState<NewConversationChoice>({ providerId: null, model: null });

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
    // 总开关只读一次：它只在设置页被改，而改完回到对话页会重新挂载。
    void getAgentEnabled()
      .then((enabled) => {
        if (alive) setAgentEnabled(enabled);
      })
      .catch(() => undefined);
    return () => {
      alive = false;
    };
  }, []);

  /**
   * 直接读 `router.toml` 的模型键。网关没起来时 `/v1/models` 拿不到，
   * 但配置里的模型名一直都在——这是「离线也能选模型」的唯一来源。
   */
  useEffect(() => {
    let alive = true;
    void getAgentRouterConfig()
      .then((view) => {
        if (alive) setConfigModels(modelsFromConfig(view.config));
      })
      .catch(() => undefined);
    return () => {
      alive = false;
    };
  }, [gateway]);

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
  /** 总开关关着：历史照常渲染，但新建与发送都停。 */
  const disabled = agentEnabled === false;
  const streaming = state.streamingId !== null;
  const activeConversation = state.conversations.find(
    (conversation) => conversation.id === state.activeId,
  );

  /** 可选 Agent：只列启用的。禁用项选了也建不出会话。 */
  const providerOptions = useMemo(
    () => state.providers.filter((provider) => provider.enabled),
    [state.providers],
  );

  /**
   * 可选模型：网关在线时用 `/v1/models`（Router 自己的结论，含路由别名），
   * 离线时回落到配置里的模型键。两者都空才是真的没配。
   */
  const modelOptions = useMemo(() => {
    const live = gateway?.status.mode === "ready" ? gateway.status.models : [];
    return live.length > 0 ? live : configModels;
  }, [gateway, configModels]);

  const createConversation = useCallback(() => {
    void agentStore.createConversation(choice);
  }, [choice]);

  /**
   * 删除会话。消息与沙箱目录一起收掉，不可撤销，所以先问一句。
   * 正在生成的会话也能删：后端会先杀进程再删库。
   */
  const removeConversation = useCallback(
    async (id: string, title: string) => {
      const confirmed = await confirm({
        title: "删除这个会话？",
        description: `「${title}」的消息记录会被一起删除，无法恢复。`,
        confirmLabel: "删除",
        cancelLabel: "保留",
        tone: "destructive",
      });
      if (confirmed) await agentStore.deleteConversation(id);
    },
    [confirm],
  );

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
        {/* Agent 始终可选：只有一项时也显示，用户要能看见「我现在用的是哪个」。 */}
        <Select
          aria-label="新会话使用的 Agent"
          title="新会话使用的 Agent（只影响新建会话）"
          className="max-w-36"
          value={choice.providerId ?? ""}
          disabled={disabled || providerOptions.length === 0}
          onChange={(event) =>
            setChoice((prev) => ({ ...prev, providerId: event.target.value || null }))
          }
        >
          <option value="">
            {providerOptions.length === 0 ? "无可用 Agent" : "自动选择 Agent"}
          </option>
          {providerOptions.map((provider) => (
            <option key={provider.id} value={provider.id}>
              {provider.label}
            </option>
          ))}
        </Select>
        <Select
          aria-label="新会话使用的模型"
          title="新会话使用的模型（只影响新建会话）"
          className="max-w-40"
          value={choice.model ?? ""}
          disabled={disabled || modelOptions.length === 0}
          onChange={(event) =>
            setChoice((prev) => ({ ...prev, model: event.target.value || null }))
          }
        >
          <option value="">{modelOptions.length === 0 ? "未配置模型" : "默认模型"}</option>
          {modelOptions.map((model) => (
            <option key={model} value={model}>
              {model}
            </option>
          ))}
        </Select>
        <Button size="sm" variant="ghost" disabled={disabled} onClick={createConversation}>
          新对话
        </Button>
      </div>
    );
  }, [
    gateway,
    startingGateway,
    providerOptions,
    modelOptions,
    choice,
    startGateway,
    createConversation,
    disabled,
  ]);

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
          <Button size="sm" variant="ghost" disabled={disabled} onClick={createConversation}>
            新建
          </Button>
        </div>
        <div className="min-h-0 flex-1 overflow-y-auto px-2 pb-2">
          {state.conversations.map((conversation) => (
            <div key={conversation.id} className="group/item relative">
              <Row
                active={conversation.id === state.activeId}
                onClick={() => void agentStore.selectConversation(conversation.id)}
                trailing={
                  // 悬停时让位给删除按钮：时间挪走比压在按钮下面干净。
                  <span className="font-mono text-xs text-muted-foreground transition-opacity group-hover/item:opacity-0">
                    {formatRelative(conversation.lastMessageAt ?? conversation.createdAt)}
                  </span>
                }
              >
                {conversation.title}
              </Row>
              <button
                type="button"
                aria-label={`删除会话：${conversation.title}`}
                title="删除会话"
                className="absolute top-1/2 right-1 -translate-y-1/2 rounded p-1 text-muted-foreground opacity-0 transition-opacity group-hover/item:opacity-100 hover:bg-accent hover:text-foreground focus-visible:opacity-100 focus-visible:outline-none"
                onClick={() => void removeConversation(conversation.id, conversation.title)}
              >
                <Trash2 size={14} strokeWidth={1.75} aria-hidden />
              </button>
            </div>
          ))}
          {state.conversations.length === 0 && !state.loading ? (
            <p className="px-3 py-2 text-xs text-muted-foreground">还没有会话。</p>
          ) : null}
        </div>
      </aside>

      <section className="flex min-h-0 min-w-0 flex-1 flex-col">
        {disabled ? <AgentDisabledBanner /> : null}

        {!state.loading && !disabled && !usable ? (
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
          disabled={disabled || !usable || !state.activeId}
          streaming={streaming}
          onSend={(text) => void agentStore.send(text)}
          onCancel={() => void agentStore.cancel()}
        />
      </section>
    </div>
  );
}

export default ChatPage;
