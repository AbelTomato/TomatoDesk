/**
 * 对话页：左会话列表 + 右消息流 + 输入框。
 *
 * 顶栏只回答两个问题：**用哪个 Agent、用哪个模型**。网关的版本、端口、模型数
 * 是运维信息，正常时不占位置——只在需要用户动手时（未启动、需升级、需令牌、
 * 端口被占、上游熔断）才出一条提示。
 *
 * 两个选择器都只影响「下一次新建」：会话归属在创建时就写进库，改这里不该偷偷
 * 改已有会话。ACP 会话是长进程，换 Agent 或模型必须重建 session，那是 v1.1 的事。
 *
 * 会话侧栏有两种形态，**任何宽度下「新建对话」入口都恰好一个**：
 * - `lg` 以上是常驻栏，可折叠；折叠后常驻挂载、宽度收到 0，入口交给内容区左上角的
 *   浮动栏（`SidebarRail`），与侧栏头部那颗折叠按钮落在同一视野的相邻位置；
 * - `lg` 以下是抽屉，默认收起，同样从浮动栏打开。
 *
 * 侧栏始终挂载：宽度过渡期间内层固定 `w-56`，只裁切不挤压，列表行文字不会逐帧重排。
 */

import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { Pencil, PanelLeftClose, RefreshCw, Trash2 } from "lucide-react";

import { useConfirm } from "../../app/confirm";
import { useToolbarSlot } from "../../app/useToolbar";
import {
  AddButton,
  Button,
  IconButton,
  Row,
  Select,
  StatusIcon,
  cn,
  type StatusTone,
} from "../../components/ui";
import {
  ensureAgentGateway,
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
import Composer from "./Composer";
import MessageList from "./MessageList";
import ProviderBanner from "./ProviderBanner";
import { describeProviders, describeRouter, modelsFromConfig } from "./routerStatus";
import SidebarRail from "./SidebarRail";
import { useAgentState } from "./useAgentStore";
import { useAgentStream } from "./useAgentStream";

/** 只在本次应用运行中探测一次：每次切回对话页都起进程探测没有必要。 */
let bootstrapped = false;

/** 侧栏折叠状态。只记 `lg` 以上的常驻栏；窄屏抽屉是一次性的，不写存档。 */
const SIDEBAR_KEY = "tomatodesk.chat.sidebar";

/** 与外壳同一个断点：够宽是常驻栏，不够宽是抽屉。 */
const WIDE_QUERY = "(min-width: 1024px)";

function readSidebarOpen(): boolean | null {
  try {
    const stored = window.localStorage.getItem(SIDEBAR_KEY);
    return stored === "open" ? true : stored === "closed" ? false : null;
  } catch {
    // 存储被禁用（隐私模式）：当作没有偏好，按宽度默认值走。
    return null;
  }
}

function rememberSidebarOpen(open: boolean) {
  try {
    window.localStorage.setItem(SIDEBAR_KEY, open ? "open" : "closed");
  } catch {
    // 存不下只是下次启动回到默认宽度，不影响这次折叠。
  }
}

/**
 * 视口够不够宽。
 *
 * 首帧同步读一次 `matchMedia`，避免「先按窄屏画一帧再跳成宽屏」的闪动；之后跟着
 * media query 走，窗口跨过断点时两种形态各自保留自己的状态。
 */
function useWideLayout(): boolean {
  const [wide, setWide] = useState(() => window.matchMedia(WIDE_QUERY).matches);
  useEffect(() => {
    const query = window.matchMedia(WIDE_QUERY);
    const sync = () => setWide(query.matches);
    sync();
    query.addEventListener("change", sync);
    return () => query.removeEventListener("change", sync);
  }, []);
  return wide;
}

/** 网关徽标的中性/描边档位在图标里没有对应语义，统一按「没结论」处理。 */
const TONES: Record<"outline" | "success" | "warning" | "destructive", StatusTone> = {
  outline: "neutral",
  success: "success",
  warning: "warning",
  destructive: "danger",
};

/** 侧栏行内重命名：Enter 或失焦保存，Esc 取消；空标题按取消处理。 */
function RenameInput({
  initial,
  onCommit,
  onCancel,
}: {
  initial: string;
  onCommit: (title: string) => void;
  onCancel: () => void;
}) {
  const [draft, setDraft] = useState(initial);
  const cancelled = useRef(false);

  function commit() {
    if (cancelled.current) return;
    const next = draft.trim();
    if (!next || next === initial) {
      onCancel();
      return;
    }
    onCommit(next);
  }

  return (
    <div className="flex h-9 items-center rounded-md bg-accent/60 px-2">
      <input
        autoFocus
        aria-label="会话标题"
        value={draft}
        maxLength={80}
        onChange={(event) => setDraft(event.target.value)}
        onFocus={(event) => event.currentTarget.select()}
        onBlur={commit}
        onKeyDown={(event) => {
          if (event.key === "Enter") {
            event.preventDefault();
            event.currentTarget.blur();
          } else if (event.key === "Escape") {
            event.preventDefault();
            cancelled.current = true;
            onCancel();
          }
        }}
        className="h-7 w-full min-w-0 rounded border border-input bg-background px-2 text-sm text-foreground outline-none focus-visible:border-ring focus-visible:ring-3 focus-visible:ring-ring/50"
      />
    </div>
  );
}

function ChatPage() {
  useAgentStream();
  const state = useAgentState();
  const confirm = useConfirm();
  const [probing, setProbing] = useState(false);
  const [gateway, setGateway] = useState<AgentGatewayReport | null>(null);
  const [startingGateway, setStartingGateway] = useState(false);
  // 网关离线时的模型兜底：配置里明明有模型，下拉不该是空的。
  const [configModels, setConfigModels] = useState<string[]>([]);
  // 只影响「下一次新建」：已有会话的归属在创建时就定了，改这里不该偷偷改它们。
  const [choice, setChoice] = useState<NewConversationChoice>({ providerId: null, model: null });
  const wide = useWideLayout();
  /** 常驻栏是否展开；没有存档时按宽度给默认值（宽屏展开、窄屏收起）。 */
  const [docked, setDocked] = useState<boolean>(
    () => readSidebarOpen() ?? window.matchMedia(WIDE_QUERY).matches,
  );
  /** 窄屏抽屉。抽屉是浮层，不是「侧栏开着」，所以不写存档。 */
  const [drawerOpen, setDrawerOpen] = useState(false);
  /** 正在行内重命名的会话 id。 */
  const [editingId, setEditingId] = useState<string | null>(null);
  /** 手动重新生成标题失败的轻提示；几秒后自动消失。 */
  const [titleNotice, setTitleNotice] = useState<string | null>(null);
  const sidebarOpen = wide ? docked : drawerOpen;

  useEffect(() => {
    if (!titleNotice) return;
    const timer = window.setTimeout(() => setTitleNotice(null), 3000);
    return () => window.clearTimeout(timer);
  }, [titleNotice]);

  useEffect(() => {
    if (!wide) return;
    setDrawerOpen(false);
    // 从窄屏拉宽回来：没存过偏好就按「宽屏默认展开」，否则侧栏位置空一块。
    if (readSidebarOpen() === null) setDocked(true);
  }, [wide]);

  // 抽屉盖住了内容区，键盘用户不能只靠点遮罩关它。
  useEffect(() => {
    if (wide || !drawerOpen) return;
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape") setDrawerOpen(false);
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [wide, drawerOpen]);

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
    // 抽屉里点「新建」：人要看的是新会话，抽屉留着只会挡住消息区。
    setDrawerOpen(false);
  }, [choice]);

  const openSidebar = useCallback(() => {
    if (wide) {
      setDocked(true);
      rememberSidebarOpen(true);
      return;
    }
    setDrawerOpen(true);
  }, [wide]);

  const collapseSidebar = useCallback(() => {
    if (wide) {
      setDocked(false);
      rememberSidebarOpen(false);
      return;
    }
    setDrawerOpen(false);
  }, [wide]);

  /** 选中会话后收起抽屉；常驻栏本来就不挡内容，不用动。 */
  const selectConversation = useCallback((id: string) => {
    void agentStore.selectConversation(id);
    setDrawerOpen(false);
  }, []);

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

  /** 行内重命名提交：先收起输入框，失败由 store 写入错误提示并保留原标题。 */
  const renameConversation = useCallback(async (id: string, title: string) => {
    setEditingId(null);
    await agentStore.renameConversation(id, title);
  }, []);

  /** 手动重新生成标题：失败保留原标题并给一句轻提示。 */
  const regenerateTitle = useCallback(async (id: string) => {
    const ok = await agentStore.regenerateTitle(id);
    if (!ok) setTitleNotice("暂时无法生成，已保留原标题");
  }, []);

  /**
   * 顶栏只放网关状态与两个选择器。侧栏入口不在这里：收起态的入口是内容区左上角的
   * 浮动栏，跟侧栏头部的折叠按钮挨在一起，同一个动作不用隔着整个窗口找两次。
   */
  const actions = useMemo(() => {
    const badge = gateway ? describeRouter(gateway) : null;
    const providers = gateway ? describeProviders(gateway) : null;
    return (
      <div className="flex items-center gap-2">
        {badge ? (
          <StatusIcon tone={TONES[badge.tone]} label={badge.label} title={badge.hint} />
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
          <StatusIcon tone={TONES[providers.tone]} label={providers.label} title={providers.hint} />
        ) : null}
        {/* Agent 始终可选：只有一项时也显示，用户要能看见「我现在用的是哪个」。 */}
        <Select
          aria-label="新会话使用的 Agent"
          title="新会话使用的 Agent（只影响新建会话）"
          className="max-w-36"
          value={choice.providerId ?? ""}
          disabled={providerOptions.length === 0}
          onChange={(event) =>
            setChoice((prev) => ({ ...prev, providerId: event.target.value || null }))
          }
        >
          <option value="">{providerOptions.length === 0 ? "Unavailable" : "Auto"}</option>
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
          disabled={modelOptions.length === 0}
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
      </div>
    );
  }, [gateway, startingGateway, providerOptions, modelOptions, choice, startGateway]);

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

  /**
   * 侧栏内容。常驻栏与抽屉共用同一份结构，只有外层的定位与动画不同。
   * 头部那颗折叠按钮的中心在距顶 22px 处，浮动栏的 `top-1` 也对齐到这里。
   */
  const sidebarBody = (
    <>
      <div className="flex items-center justify-between gap-2 py-2 pr-2 pl-3">
        <span className="text-xs font-medium text-muted-foreground">会话</span>
        <div className="flex items-center gap-1">
          <AddButton title="新对话" onClick={createConversation} />
          <IconButton label={wide ? "收起会话列表" : "关闭会话列表"} onClick={collapseSidebar}>
            <PanelLeftClose size={16} strokeWidth={1.75} aria-hidden />
          </IconButton>
        </div>
      </div>
      {titleNotice ? (
        <p role="status" className="px-3 pb-1 text-xs text-muted-foreground">
          {titleNotice}
        </p>
      ) : null}
      <div className="min-h-0 flex-1 overflow-y-auto px-2 pb-2">
        {state.conversations.map((conversation) => (
          <div key={conversation.id} className="group/item relative">
            {editingId === conversation.id ? (
              <RenameInput
                initial={conversation.title}
                onCommit={(title) => void renameConversation(conversation.id, title)}
                onCancel={() => setEditingId(null)}
              />
            ) : (
              <>
                <Row
                  active={conversation.id === state.activeId}
                  onClick={() => selectConversation(conversation.id)}
                  trailing={
                    // 悬停时让位给操作按钮：时间挪走比压在按钮下面干净。
                    <span className="font-mono text-xs text-muted-foreground transition-opacity group-hover/item:opacity-0">
                      {formatRelative(conversation.lastMessageAt ?? conversation.createdAt)}
                    </span>
                  }
                >
                  {conversation.title}
                </Row>
                <div className="absolute top-1/2 right-1 flex -translate-y-1/2 items-center gap-0.5 opacity-0 transition-opacity group-hover/item:opacity-100 focus-within:opacity-100">
                  <button
                    type="button"
                    aria-label={`重新生成标题：${conversation.title}`}
                    title="重新生成标题"
                    disabled={state.regeneratingId !== null}
                    className="rounded p-1 text-muted-foreground hover:bg-accent hover:text-foreground focus-visible:outline-none disabled:cursor-wait disabled:opacity-60"
                    onClick={() => void regenerateTitle(conversation.id)}
                  >
                    <RefreshCw
                      size={14}
                      strokeWidth={1.75}
                      aria-hidden
                      className={
                        state.regeneratingId === conversation.id ? "animate-spin" : undefined
                      }
                    />
                  </button>
                  <button
                    type="button"
                    aria-label={`重命名会话：${conversation.title}`}
                    title="重命名"
                    className="rounded p-1 text-muted-foreground hover:bg-accent hover:text-foreground focus-visible:outline-none"
                    onClick={() => setEditingId(conversation.id)}
                  >
                    <Pencil size={14} strokeWidth={1.75} aria-hidden />
                  </button>
                  <button
                    type="button"
                    aria-label={`删除会话：${conversation.title}`}
                    title="删除会话"
                    className="rounded p-1 text-muted-foreground hover:bg-accent hover:text-foreground focus-visible:outline-none"
                    onClick={() => void removeConversation(conversation.id, conversation.title)}
                  >
                    <Trash2 size={14} strokeWidth={1.75} aria-hidden />
                  </button>
                </div>
              </>
            )}
          </div>
        ))}
        {state.conversations.length === 0 && !state.loading ? (
          <p className="px-3 py-2 text-xs text-muted-foreground">还没有会话。</p>
        ) : null}
      </div>
    </>
  );

  return (
    <div className="relative flex min-h-0 flex-1">
      {/* 抽屉的遮罩：点空白处收起。常驻栏不挡内容，也就不需要遮罩。 */}
      {!wide && drawerOpen ? (
        <div
          aria-hidden="true"
          className="absolute inset-0 z-20 bg-background/60"
          onClick={() => setDrawerOpen(false)}
        />
      ) : null}

      {wide ? (
        // 常驻栏始终挂载：宽度 0 ↔ 14rem 过渡，收起后只是被裁掉，展开时列表不用重建。
        <aside
          aria-label="会话列表"
          aria-hidden={sidebarOpen ? undefined : true}
          inert={!sidebarOpen}
          className={cn(
            "flex shrink-0 flex-col overflow-hidden transition-[width] duration-200 ease-layer",
            // 收起时连右边线一起撤掉，否则会留一条 1px 竖线。
            sidebarOpen ? "w-56 border-r border-border" : "w-0",
          )}
        >
          {/* 内层固定 w-56：宽度过渡期间只裁切不挤压，列表行文字不会逐帧重排。 */}
          <div className="flex min-h-0 w-56 flex-1 flex-col">{sidebarBody}</div>
        </aside>
      ) : drawerOpen ? (
        // 窄屏抽屉：浮在内容上，只做进入动画，关闭仍瞬时卸载。
        <aside
          aria-label="会话列表"
          className="animate-drawer-in absolute inset-y-0 left-0 z-30 flex w-56 flex-col border-r border-border bg-background shadow-xl"
        >
          {sidebarBody}
        </aside>
      ) : null}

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

        {/* 浮动栏锚在消息区顶部：有 banner 时被顶下去，而不是盖住 banner。 */}
        <div className="relative flex min-h-0 flex-1 flex-col">
          <SidebarRail open={sidebarOpen} onExpand={openSidebar} onNew={createConversation} />

          <MessageList
            messages={state.messages}
            canLoadOlder={state.messages.length >= MESSAGE_WINDOW}
            onLoadOlder={() => void agentStore.loadOlder()}
            railInset={!sidebarOpen}
          />
        </div>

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
