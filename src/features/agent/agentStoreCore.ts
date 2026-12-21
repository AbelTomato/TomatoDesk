/**
 * 对话状态：外部 store + 订阅制，不引第三方状态库。
 *
 * 这里只放纯状态逻辑，命令调用通过 `AgentGateway` 注入——单测因此不需要
 * 拉起 Tauri 运行时。真正的单例在 `agentStore.ts`。
 *
 * 两个必须守住的约束：
 * 1. `getSnapshot` 必须返回稳定引用。每次返回新对象会让 `useSyncExternalStore`
 *    判定「状态一直在变」，React 会无限重渲染。
 * 2. 增量只改最后一条消息。每条消息单独订阅，新 delta 只唤醒它自己的组件。
 */

import type {
  AgentConversationSummary,
  AgentMessage,
  AgentMessagePart,
  AgentMessageStatus,
  AgentPreferences,
  AgentProvider,
  AgentStreamBatch,
  AgentStreamPart,
  AgentTitleSource,
  ApprovalRequest,
} from "../../lib/api";

/** 长会话只渲染最近 80 条，向上滚动再按需扩大窗口。 */
export const MESSAGE_WINDOW = 80;

/** 新会话的归属；两个都省略时由后端挑一个可用的 harness。 */
export interface NewConversationChoice {
  providerId?: string | null;
  model?: string | null;
}

export interface AgentGateway {
  listConversations(): Promise<AgentConversationSummary[]>;
  createConversation(choice?: NewConversationChoice): Promise<{ id: string }>;
  messages(conversationId: string, limit: number): Promise<AgentMessage[]>;
  send(conversationId: string, text: string): Promise<AgentMessage>;
  cancel(conversationId: string): Promise<void>;
  deleteConversation(conversationId: string): Promise<void>;
  renameConversation(conversationId: string, title: string): Promise<AgentConversationSummary>;
  regenerateTitle(conversationId: string): Promise<AgentConversationSummary | null>;
  probe(): Promise<AgentProvider[]>;
  getPreferences(): Promise<AgentPreferences>;
  setLastModel(model: string): Promise<AgentPreferences>;
  setConversationModel(conversationId: string, model: string): Promise<AgentConversationSummary>;
  listPendingApprovals(conversationId: string): Promise<ApprovalRequest[]>;
  decideApproval(approvalId: string, approve: boolean): Promise<ApprovalRequest>;
}

/** 工具时间线的一项；由 `tool_call` 与 `tool_result` 合并而来。 */
export interface AgentToolEntry {
  toolCallId: string;
  title: string;
  status: string;
  content: string | null;
}

/** 界面上的消息：库里的字段 + 未落库的思考过程与工具事件。 */
export interface AgentMessageView extends AgentMessage {
  reasoning: string;
  tools: AgentToolEntry[];
}

export interface AgentState {
  conversations: AgentConversationSummary[];
  activeId: string | null;
  messages: AgentMessageView[];
  providers: AgentProvider[];
  /** 对话偏好：记忆模型等；新对话的模型选择器显示它。 */
  preferences: AgentPreferences;
  /** 首屏加载中；发送与取消各自有局部状态，不共用它。 */
  loading: boolean;
  error: string | null;
  /** 正在生成的消息 id；没有生成时为 null。 */
  streamingId: string | null;
  /** 正在重新生成标题的会话 id；没有时为 null。 */
  regeneratingId: string | null;
  /** 当前会话的待批单，按到达顺序排列；首版只在对话页展示。 */
  approvals: ApprovalRequest[];
}

export interface AgentStore {
  subscribe(listener: () => void): () => void;
  getSnapshot(): AgentState;
  subscribeMessage(id: string): (listener: () => void) => () => void;
  getMessage(id: string): AgentMessageView | undefined;
  bootstrap(): Promise<void>;
  selectConversation(id: string): Promise<void>;
  createConversation(choice?: NewConversationChoice): Promise<void>;
  reload(): Promise<void>;
  loadOlder(): Promise<void>;
  send(text: string): Promise<void>;
  cancel(): Promise<void>;
  /** 删会话：消息与沙箱目录一起收掉，不可撤销。 */
  deleteConversation(id: string): Promise<void>;
  /** 手动重命名；成功返回 true。 */
  renameConversation(id: string, title: string): Promise<boolean>;
  /** 手动重新生成标题；成功返回 true，失败保留原标题。 */
  regenerateTitle(id: string): Promise<boolean>;
  /** 切换当前会话的模型；新对话同时写入全局记忆。 */
  setModel(model: string): Promise<boolean>;
  /**
   * 同步网关当前可用的模型列表（仅 `ready` 且非空时传入，其余传 `null`）。
   * 列表变化时对当前会话做静默回退，不弹提示。
   */
  syncModels(models: string[] | null): Promise<void>;
  retry(messageId: string): Promise<void>;
  /** 同意或拒绝一张审批单；成功返回 true，冲突时刷新待批单并写入错误。 */
  decideApproval(approvalId: string, approve: boolean): Promise<boolean>;
  applyBatch(batch: AgentStreamBatch): void;
}

const initialPreferences: AgentPreferences = {
  selectedProviderId: null,
  lastModel: null,
};

const initialState: AgentState = {
  conversations: [],
  activeId: null,
  messages: [],
  providers: [],
  preferences: initialPreferences,
  loading: true,
  error: null,
  streamingId: null,
  regeneratingId: null,
  approvals: [],
};

/** harness 可用：至少有一个描述符探测通过。 */
export function hasUsableProvider(providers: AgentProvider[]): boolean {
  return providers.some((provider) => provider.enabled && provider.probeStatus === "ok");
}

/** 还没说过话的会话按「新对话」处理：模型跟随全局记忆，而不是会话自己的历史。 */
export function isNewConversation(
  conversation: Pick<AgentConversationSummary, "lastMessageAt">,
): boolean {
  return conversation.lastMessageAt === null;
}

/**
 * 输入框里显示的模型：新对话看记忆模型（没有记忆时退回会话自身），
 * 旧对话只看会话自己的 `model`。
 */
export function activeModelOf(state: AgentState): string {
  const conversation = state.conversations.find((item) => item.id === state.activeId);
  if (!conversation) return "";
  if (isNewConversation(conversation)) {
    return state.preferences.lastModel ?? conversation.model;
  }
  return conversation.model;
}

function toView(message: AgentMessage): AgentMessageView {
  return {
    ...message,
    reasoning: "",
    tools: toolsFromParts(message.parts),
  };
}

function toolsFromParts(parts: AgentMessagePart[]): AgentToolEntry[] {
  const entries: AgentToolEntry[] = [];
  for (const part of parts) {
    let payload: Record<string, unknown>;
    try {
      payload = JSON.parse(part.payloadJson) as Record<string, unknown>;
    } catch {
      continue;
    }
    const toolCallId = typeof payload.toolCallId === "string" ? payload.toolCallId : part.id;
    if (part.kind === "tool_call") {
      entries.push({
        toolCallId,
        title: typeof payload.title === "string" ? payload.title : "工具调用",
        status: typeof payload.status === "string" ? payload.status : "in_progress",
        content: null,
      });
      continue;
    }
    if (part.kind === "tool_result") {
      const status = typeof payload.status === "string" ? payload.status : "completed";
      const content = typeof payload.content === "string" ? payload.content : null;
      const existing = entries.find((entry) => entry.toolCallId === toolCallId);
      if (existing) {
        existing.status = status;
        existing.content = content;
      } else {
        entries.push({ toolCallId, title: "工具调用", status, content });
      }
    }
  }
  return entries;
}

/** 只保留正文与思考两类增量；工具走事件，不走这里。 */
function appendParts(message: AgentMessageView, parts: AgentStreamPart[]): AgentMessageView {
  let content = message.content;
  let reasoning = message.reasoning;
  for (const part of parts) {
    if (part.kind === "reasoning") reasoning += part.text;
    else content += part.text;
  }
  if (content === message.content && reasoning === message.reasoning) return message;
  return { ...message, content, reasoning };
}

function upsertTool(entries: AgentToolEntry[], next: AgentToolEntry): AgentToolEntry[] {
  const index = entries.findIndex((entry) => entry.toolCallId === next.toolCallId);
  if (index === -1) return [...entries, next];
  const merged: AgentToolEntry = {
    ...entries[index],
    ...next,
    // 结果事件不一定带标题，别把已有标题覆盖成默认值。
    title: next.title === "工具调用" ? entries[index].title : next.title,
  };
  return entries.map((entry, position) => (position === index ? merged : entry));
}

/** 新到的审批单按 id 归并：同 id 覆盖，否则追加。 */
function upsertApproval(approvals: ApprovalRequest[], next: ApprovalRequest): ApprovalRequest[] {
  const index = approvals.findIndex((item) => item.id === next.id);
  if (index === -1) return [...approvals, next];
  return approvals.map((item, position) => (position === index ? next : item));
}

function statusFromStopReason(stopReason: string): AgentMessageStatus {
  return stopReason === "cancelled" ? "interrupted" : "complete";
}

const TITLE_SOURCE_RANK: Record<AgentTitleSource, number> = {
  first_message: 0,
  generated: 1,
  manual: 2,
};

/**
 * 刷新列表时保留本地更新的标题：慢响应可能把刚生成的标题覆盖回截断标题。
 * 同等级以服务端为准（重命名后的权威值）。
 */
function mergeConversationList(
  local: AgentConversationSummary[],
  remote: AgentConversationSummary[],
): AgentConversationSummary[] {
  const byId = new Map(local.map((item) => [item.id, item]));
  return remote.map((item) => {
    const existing = byId.get(item.id);
    if (!existing) return item;
    if (TITLE_SOURCE_RANK[existing.titleSource] > TITLE_SOURCE_RANK[item.titleSource]) {
      return { ...item, title: existing.title, titleSource: existing.titleSource };
    }
    return item;
  });
}

function replaceConversation(
  conversations: AgentConversationSummary[],
  updated: AgentConversationSummary,
): AgentConversationSummary[] {
  let found = false;
  const next = conversations.map((item) => {
    if (item.id !== updated.id) return item;
    found = true;
    return updated;
  });
  return found ? next : [updated, ...conversations];
}

/** 从批次里挑出 `title_updated` 更新列表；后台会话的标题也要生效。 */
function applyTitleUpdates(
  conversations: AgentConversationSummary[],
  events: AgentStreamBatch["events"],
): { conversations: AgentConversationSummary[]; changed: boolean } {
  let next = conversations;
  let changed = false;
  for (const event of events) {
    if (event.type !== "title_updated") continue;
    const index = next.findIndex((item) => item.id === event.conversationId);
    if (index === -1) continue;
    const current = next[index];
    // 本地刚手动重命名过：后到的自动生成事件不能把它盖回去。
    if (current.titleSource === "manual" && event.titleSource !== "manual") continue;
    if (current.title === event.title && current.titleSource === event.titleSource) continue;
    next = next.map((item, position) =>
      position === index ? { ...item, title: event.title, titleSource: event.titleSource } : item,
    );
    changed = true;
  }
  return { conversations: next, changed };
}

export function createAgentStore(gateway: AgentGateway): AgentStore {
  let state: AgentState = initialState;
  let limit = MESSAGE_WINDOW;
  /** 网关当前认的模型列表；网关未就绪或列表为空时是 `null`，此时不做任何回退。 */
  let liveModels: string[] | null = null;
  /** 正在落库静默回退的会话，避免同一会话并发写两次。 */
  const reconciling = new Set<string>();

  const listeners = new Set<() => void>();
  const messageListeners = new Map<string, Set<() => void>>();

  /** 一次状态变更：整体订阅者全通知，消息订阅者只通知真正变了的 id。 */
  function setState(next: Partial<AgentState>, changedMessages: string[] = []): void {
    state = { ...state, ...next };
    for (const listener of listeners) listener();
    for (const id of new Set(changedMessages)) {
      messageListeners.get(id)?.forEach((listener) => listener());
    }
  }

  /** 把后端返回的会话摘要写回列表；会话已不在列表时不强行插回去。 */
  function patchConversation(updated: AgentConversationSummary): void {
    if (!state.conversations.some((item) => item.id === updated.id)) return;
    setState({ conversations: replaceConversation(state.conversations, updated) });
  }

  async function writeConversationModel(conversationId: string, model: string): Promise<void> {
    const updated = await gateway.setConversationModel(conversationId, model);
    patchConversation(updated);
  }

  /**
   * 静默回退：当前会话记的模型不在网关列表里时，直接改成第一个可用模型。
   *
   * 只在 `liveModels` 非空时生效——网关没就绪或列表为空时保持原值不动，
   * 不能拿配置里的模型去猜。失败也不写 `error`、不打断对话：下次列表刷新
   * 或重新选中会话时会再试一次。
   */
  async function reconcileModel(conversationId: string): Promise<void> {
    if (!liveModels || liveModels.length === 0) return;
    if (state.streamingId !== null && state.activeId === conversationId) return;
    if (reconciling.has(conversationId)) return;
    const conversation = state.conversations.find((item) => item.id === conversationId);
    if (!conversation) return;

    const first = liveModels[0];
    if (isNewConversation(conversation)) {
      // 新对话的模型来自全局记忆；记忆为空时看会话自身。
      const memory = state.preferences.lastModel?.trim() || null;
      const current = memory ?? conversation.model.trim();
      const target = current && liveModels.includes(current) ? current : first;
      const conversationNeedsWrite = conversation.model !== target;
      const memoryNeedsWrite = state.preferences.lastModel !== target;
      if (!conversationNeedsWrite && !memoryNeedsWrite) return;
      reconciling.add(conversationId);
      try {
        if (conversationNeedsWrite) await writeConversationModel(conversationId, target);
        if (memoryNeedsWrite) {
          const preferences = await gateway.setLastModel(target);
          setState({ preferences });
        }
      } catch {
        // 静默回退失败不提示；保持原值，下次再试。
      } finally {
        reconciling.delete(conversationId);
      }
      return;
    }

    const current = conversation.model.trim();
    if (current && liveModels.includes(current)) return;
    if (conversation.model === first) return;
    reconciling.add(conversationId);
    try {
      await writeConversationModel(conversationId, first);
    } catch {
      // 同上。
    } finally {
      reconciling.delete(conversationId);
    }
  }

  async function refreshConversations(): Promise<AgentConversationSummary[]> {
    try {
      const conversations = await gateway.listConversations();
      const merged = mergeConversationList(state.conversations, conversations);
      setState({ conversations: merged });
      return merged;
    } catch {
      // 列表刷新失败不影响当前对话，保留旧列表。
      return state.conversations;
    }
  }

  async function loadMessages(conversationId: string, nextLimit: number): Promise<void> {
    const messages = await gateway.messages(conversationId, nextLimit);
    const previous = new Map(state.messages.map((message) => [message.id, message]));
    const merged = messages.map((message) => {
      const view = toView(message);
      const existing = previous.get(message.id);
      // 重新取消息可能比流式增量更早返回：正文取更长的那个，避免把已出的字擦掉。
      if (existing && existing.content.length > view.content.length) {
        return { ...view, content: existing.content, reasoning: existing.reasoning };
      }
      return view;
    });
    limit = nextLimit;
    setState(
      { messages: merged },
      merged.map((message) => message.id),
    );
  }

  const store: AgentStore = {
    subscribe(listener) {
      listeners.add(listener);
      return () => listeners.delete(listener);
    },

    getSnapshot() {
      return state;
    },

    subscribeMessage(id) {
      return (listener: () => void) => {
        const bucket = messageListeners.get(id) ?? new Set<() => void>();
        bucket.add(listener);
        messageListeners.set(id, bucket);
        return () => {
          bucket.delete(listener);
          if (bucket.size === 0) messageListeners.delete(id);
        };
      };
    },

    getMessage(id) {
      return state.messages.find((message) => message.id === id);
    },

    async bootstrap() {
      setState({ loading: true, error: null });
      const [providers, conversations, preferences] = await Promise.allSettled([
        gateway.probe(),
        gateway.listConversations(),
        gateway.getPreferences(),
      ]);

      const resolvedProviders = providers.status === "fulfilled" ? providers.value : [];
      const resolvedConversations = conversations.status === "fulfilled" ? conversations.value : [];
      const resolvedPreferences =
        preferences.status === "fulfilled" ? preferences.value : state.preferences;

      setState({
        providers: resolvedProviders,
        conversations: resolvedConversations,
        preferences: resolvedPreferences,
        loading: false,
      });

      if (!hasUsableProvider(resolvedProviders)) return;

      if (resolvedConversations.length > 0) {
        await store.selectConversation(resolvedConversations[0].id);
      } else {
        await store.createConversation();
      }
    },

    async selectConversation(id) {
      setState({ activeId: id, messages: [], approvals: [], streamingId: null, error: null });
      try {
        await loadMessages(id, MESSAGE_WINDOW);
      } catch (error) {
        setState({ error: error instanceof Error ? error.message : "加载消息失败" });
      }
      // 待批单拉取失败不阻断对话：事件到达时仍会补进列表。
      try {
        const approvals = await gateway.listPendingApprovals(id);
        if (state.activeId === id) setState({ approvals });
      } catch {
        // 保留空列表。
      }
      // 进入会话时做一次静默回退：网关未就绪时这里是空操作。
      await reconcileModel(id);
    },

    async createConversation(choice) {
      try {
        const conversation = await gateway.createConversation(choice);
        await refreshConversations();
        await store.selectConversation(conversation.id);
      } catch (error) {
        setState({ error: error instanceof Error ? error.message : "新建对话失败" });
      }
    },

    async reload() {
      if (!state.activeId) return;
      await loadMessages(state.activeId, limit);
    },

    async loadOlder() {
      if (!state.activeId) return;
      await loadMessages(state.activeId, limit + MESSAGE_WINDOW);
    },

    async send(text) {
      const conversationId = state.activeId;
      const trimmed = text.trim();
      if (!conversationId || !trimmed) return;
      try {
        const assistant = await gateway.send(conversationId, trimmed);
        // 用户消息由后端写入，前端不猜 id：发完重新取一次。
        await loadMessages(conversationId, limit);
        setState({ streamingId: assistant.id, error: null });
        void refreshConversations();
      } catch (error) {
        setState({ error: error instanceof Error ? error.message : "发送失败" });
      }
    },

    async cancel() {
      const conversationId = state.activeId;
      if (!conversationId) return;
      try {
        await gateway.cancel(conversationId);
      } catch (error) {
        // 取消超时也要把转圈停掉，否则界面会一直以为还在生成。
        setState({
          streamingId: null,
          error: error instanceof Error ? error.message : "取消失败",
        });
      }
    },

    async deleteConversation(id) {
      try {
        await gateway.deleteConversation(id);
        // 列表以服务端为准：删掉的不是当前会话时，排位也可能变。
        const conversations = await refreshConversations();
        if (state.activeId !== id) return;
        // 先断开再选中：否则会拿一个已经删掉的 id 去 loadMessages。
        setState({ activeId: null, messages: [], approvals: [], streamingId: null });
        const next = conversations[0]?.id;
        if (next) await store.selectConversation(next);
      } catch (error) {
        setState({ error: error instanceof Error ? error.message : "删除会话失败" });
      }
    },

    async renameConversation(id, title) {
      const trimmed = title.trim();
      if (!trimmed) return false;
      try {
        const updated = await gateway.renameConversation(id, trimmed);
        setState({
          conversations: replaceConversation(state.conversations, updated),
          error: null,
        });
        return true;
      } catch (error) {
        setState({ error: error instanceof Error ? error.message : "重命名失败" });
        return false;
      }
    },

    async regenerateTitle(id) {
      if (state.regeneratingId !== null) return false;
      setState({ regeneratingId: id });
      try {
        const updated = await gateway.regenerateTitle(id);
        if (!updated) return false;
        setState({
          conversations: replaceConversation(state.conversations, updated),
          error: null,
        });
        return true;
      } catch (error) {
        setState({ error: error instanceof Error ? error.message : "生成标题失败" });
        return false;
      } finally {
        setState({ regeneratingId: null });
      }
    },

    async setModel(model) {
      const trimmed = model.trim();
      const conversationId = state.activeId;
      if (!conversationId || !trimmed) return false;
      // 流式生成中禁止切换：后端也会拒绝，界面层先拦住。
      if (state.streamingId !== null) return false;
      const conversation = state.conversations.find((item) => item.id === conversationId);
      if (!conversation) return false;
      try {
        const updated = await gateway.setConversationModel(conversationId, trimmed);
        patchConversation(updated);
        // 新对话的选择同时写进全局记忆；旧对话只改自己的 model。
        if (isNewConversation(conversation)) {
          const preferences = await gateway.setLastModel(trimmed);
          setState({ preferences, error: null });
        } else {
          setState({ error: null });
        }
        return true;
      } catch (error) {
        setState({ error: error instanceof Error ? error.message : "切换模型失败" });
        return false;
      }
    },

    async syncModels(models) {
      const cleaned = (models ?? []).map((model) => model.trim()).filter(Boolean);
      liveModels = cleaned.length > 0 ? cleaned : null;
      if (!liveModels) return;
      if (!state.activeId) return;
      await reconcileModel(state.activeId);
    },

    async retry(messageId) {
      const index = state.messages.findIndex((message) => message.id === messageId);
      if (index <= 0) return;
      // 失败或中断后重试：取这条 assistant 消息之前最近的一条用户消息原文。
      const previous = [...state.messages.slice(0, index)]
        .reverse()
        .find((message) => message.role === "user");
      if (!previous) return;
      await store.send(previous.content);
    },

    async decideApproval(approvalId, approve) {
      try {
        await gateway.decideApproval(approvalId, approve);
        // 事件会把它从列表移除；本地先移除，避免等待事件时按钮还能再点一次。
        setState({
          approvals: state.approvals.filter((item) => item.id !== approvalId),
          error: null,
        });
        return true;
      } catch (error) {
        // 已被处理或过期：重新拉一次当前会话待批单，让界面与后端状态一致。
        const conversationId = state.activeId;
        if (conversationId) {
          try {
            const approvals = await gateway.listPendingApprovals(conversationId);
            if (state.activeId === conversationId) setState({ approvals });
          } catch {
            // 刷新失败保留原列表。
          }
        }
        setState({ error: error instanceof Error ? error.message : "审批失败" });
        return false;
      }
    },

    /**
     * 灌入一批事件。整批只做一次 `setState`：一批里既有增量又有收尾时，
     * 分开写会多渲染一次，也会让状态短暂不一致。
     */
    applyBatch(batch) {
      // 标题更新对后台会话也要生效：先处理 `title_updated`，再按当前会话过滤其余事件。
      const { conversations, changed: conversationsChanged } = applyTitleUpdates(
        state.conversations,
        batch.events,
      );
      if (batch.conversationId !== state.activeId) {
        if (conversationsChanged) setState({ conversations });
        return;
      }

      let messages = state.messages;
      let approvals = state.approvals;
      let streamingId = state.streamingId;
      let error = state.error;
      const changed = new Set<string>();

      const patch = (id: string, apply: (message: AgentMessageView) => AgentMessageView) => {
        messages = messages.map((message) => (message.id === id ? apply(message) : message));
        changed.add(id);
      };

      if (batch.messageId && batch.parts.length > 0) {
        patch(batch.messageId, (message) => appendParts(message, batch.parts));
      }

      for (const event of batch.events) {
        switch (event.type) {
          case "tool_call":
            patch(event.messageId, (message) => ({
              ...message,
              tools: upsertTool(message.tools, {
                toolCallId: event.toolCallId,
                title: event.title,
                status: event.status,
                content: null,
              }),
            }));
            break;
          case "tool_result":
            patch(event.messageId, (message) => ({
              ...message,
              tools: upsertTool(message.tools, {
                toolCallId: event.toolCallId,
                title: "工具调用",
                status: event.status,
                content: event.content,
              }),
            }));
            break;
          case "turn_completed":
            patch(event.messageId, (message) => ({
              ...message,
              status: statusFromStopReason(event.stopReason),
              stopReason: event.stopReason,
            }));
            streamingId = null;
            break;
          case "turn_failed":
            patch(event.messageId, (message) => ({
              ...message,
              status: "failed",
              errorCode: event.errorCode,
            }));
            streamingId = null;
            error = event.message;
            break;
          case "approval_requested":
            approvals = upsertApproval(approvals, event.request);
            break;
          case "approval_resolved":
            approvals = approvals.filter((item) => item.id !== event.approvalId);
            break;
          case "session_ready":
          case "session_closed":
          case "plan_update":
          case "title_updated":
            // 标题已在批次入口处理；清单 M1 不渲染，会话关闭由消息终态体现。
            break;
        }
      }

      // 空批次（例如只带 session_ready）不该换快照：换了就是一次全页重渲染。
      if (
        !conversationsChanged &&
        changed.size === 0 &&
        approvals === state.approvals &&
        streamingId === state.streamingId &&
        error === state.error
      ) {
        return;
      }
      setState(
        {
          ...(conversationsChanged ? { conversations } : {}),
          messages,
          ...(approvals !== state.approvals ? { approvals } : {}),
          streamingId,
          error,
        },
        [...changed],
      );
    },
  };

  return store;
}
