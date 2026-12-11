import { useCallback, useEffect, useRef, useState } from "react";

import {
  applyInboxAction,
  convertInboxMessageToTask,
  getThread,
  ingestInboxMessage,
  markInboxMessageRead,
  markInboxMessageUnread,
  undoInboxAction,
  type ApplyInboxActionInput,
  type InboxAction,
  type InboxMessage,
} from "../../lib/api";
import { notifyInboxChanged, notifyTasksChanged } from "../../lib/events";
import { openExternal } from "../../lib/openExternal";
import {
  applyLocally,
  classifyResult,
  resolveBulkIntent,
  undoPayloadFromMessage,
} from "./inboxActions";
import {
  emptySelection,
  selectScope,
  selectVisible,
  toggle,
  type InboxSelection,
} from "./inboxSelection";
import type { InboxData } from "./useInboxData";

/** 撤销窗口：够按一次，也不至于让人以为它一直在。 */
const UNDO_WINDOW_MS = 8000;

/** 开发窗口用来造消息的样例：点一次写一条，循环使用。 */
const devSamples = [
  {
    category: "mention",
    title: "有人在 PR #490 的评论里 @ 了你",
    summary: "这个目录名要不要统一成复数？现在两种写法都有。",
    url: "https://github.com/TencentCloud/Octop/pull/490",
  },
  {
    category: "review_requested",
    title: "请求你评审 PR #488 feat: 收件箱三栏页",
    summary: "筛选与详情都做完了，主要想让人看一下已读与处理的交互。",
    url: "https://github.com/TencentCloud/Octop/pull/488",
  },
  {
    category: "ci_failed",
    title: "v0.4.0 的发布流水线失败",
    summary: "Windows 安装包签名步骤超时，重试一次即可。",
    url: "https://github.com/TencentCloud/Octop/actions/runs/1310",
  },
];

/** 最近一次动作，撤销窗口内一直留着；离开页面或超时即失效。 */
interface UndoState {
  action: InboxAction;
  ids: string[];
  taskIds: string[];
}

/** 需要先说清后果才能继续的两件事：批量转待办、条数变了。 */
type ConfirmState =
  { kind: "task"; ids: string[] } | { kind: "stale"; action: InboxAction; expected: number };

export interface UseInboxActionsInput {
  data: InboxData;
  /** 详情页当前打开的那条，没有则为 `null`。 */
  selectedMessage: InboxMessage | null;
  onSelect: (id: string) => void;
  onOpenThread: (repoId: string, threadId: string) => void;
  /** 「只看未读」下点开不自动标已读，否则读一条就消失一条。 */
  unreadOnly: boolean;
}

/**
 * 收件箱的动作层：已读、忽略、转待办、批量与撤销。
 *
 * 选择态也归这里——它是「准备执行一个动作」的中间状态，和动作同生共死，
 * 筛选一变就整体作废。
 */
export function useInboxActions({
  data,
  selectedMessage,
  onSelect,
  onOpenThread,
  unreadOnly,
}: UseInboxActionsInput) {
  const {
    messages,
    setMessages,
    scopeTotal,
    setScopeTotal,
    load,
    loadSources,
    refreshCounts,
    matchesFilters,
    currentScope,
    setError,
    setNotice,
  } = data;

  const [mutating, setMutating] = useState(false);
  const [ingesting, setIngesting] = useState(false);
  const [bulkBusy, setBulkBusy] = useState(false);
  const [selecting, setSelecting] = useState(false);
  const [selection, setSelection] = useState<InboxSelection>(emptySelection);
  const [confirm, setConfirm] = useState<ConfirmState | null>(null);
  const [undo, setUndo] = useState<UndoState | null>(null);
  const sampleIndex = useRef(0);

  function exitSelecting() {
    setSelecting(false);
    setSelection(emptySelection);
  }

  /** 换筛选或切 Tab 时整体作废：否则「选择全部」会带着上一屏的条数去执行。 */
  // 保持稳定：页面用它响应筛选变化，作为 effect 依赖时不能每次重建。
  const resetSelection = useCallback(() => {
    setSelecting(false);
    setSelection(emptySelection);
    setConfirm(null);
  }, []);

  // 撤销窗口：一次动作只留最近一次，8 秒后自己消失。
  useEffect(() => {
    if (!undo) return;
    const timer = window.setTimeout(() => setUndo(null), UNDO_WINDOW_MS);
    return () => window.clearTimeout(timer);
  }, [undo]);

  /**
   * 点开未读消息即视为读过；失败不打断阅读。
   * 「只看未读」下不自动标已读：那样读一条就从列表里消失一条，反而打断扫读。
   */
  async function selectMessage(message: InboxMessage) {
    onSelect(message.id);
    if (message.readAt || unreadOnly) return;
    try {
      const updated = await markInboxMessageRead(message.id);
      data.applyMessage(updated);
      await refreshCounts();
      notifyInboxChanged();
    } catch {
      // 已读只是辅助状态，失败保留未读即可。
    }
  }

  async function toggleRead() {
    if (!selectedMessage || mutating) return;
    setMutating(true);
    setError(null);
    try {
      const updated = selectedMessage.readAt
        ? await markInboxMessageUnread(selectedMessage.id)
        : await markInboxMessageRead(selectedMessage.id);
      data.applyMessage(updated);
      await refreshCounts();
      notifyInboxChanged();
    } catch (updateError) {
      setError(updateError instanceof Error ? updateError.message : "更新已读状态失败，请重试。");
    } finally {
      setMutating(false);
    }
  }

  /** 详情页的「忽略」就是只勾了一条的批量动作，不另开一条路径。 */
  async function dismiss() {
    if (!selectedMessage || mutating || bulkBusy) return;
    await submitAction("dismiss", { ids: [selectedMessage.id] });
  }

  async function convert() {
    if (!selectedMessage || mutating) return;
    setMutating(true);
    setError(null);
    try {
      const task = await convertInboxMessageToTask(selectedMessage.id);
      // 转换只返回待办，消息的处理字段要重载列表才拿得到；load 会清掉旧提示，提示放在它之后。
      await load();
      setNotice(`已转为待办：${task.title}`);
      notifyInboxChanged();
      notifyTasksChanged();
    } catch (updateError) {
      setError(updateError instanceof Error ? updateError.message : "转为待办失败，请重试。");
    } finally {
      setMutating(false);
    }
  }

  async function openSelectedLink() {
    if (!selectedMessage?.url) return;
    try {
      await openExternal(selectedMessage.url);
    } catch {
      setError("打开链接失败，请复制 URL 后重试。");
    }
  }

  /** 命中本地线程时跳仓库详情，未同步时退回 GitHub 原链接。 */
  async function openRelated() {
    const message = selectedMessage;
    if (!message || message.relatedKind !== "github_thread" || !message.relatedId) return;
    try {
      const thread = await getThread(message.relatedId);
      onOpenThread(thread.repoId, thread.id);
    } catch {
      setError("本地线程不存在或尚未同步，已改为在 GitHub 打开。");
      if (message.url) {
        try {
          await openExternal(message.url);
        } catch {
          // 外部链接也失败时保留提示，用户可以手工复制 URL。
        }
      }
    }
  }

  async function ingestSample() {
    const sample = devSamples[sampleIndex.current % devSamples.length];
    sampleIndex.current += 1;
    setIngesting(true);
    setError(null);
    try {
      await ingestInboxMessage({
        externalId: `dev-${Date.now()}`,
        category: sample.category,
        title: sample.title,
        summary: sample.summary,
        url: sample.url,
        actor: "开发窗口",
        occurredAt: new Date().toISOString(),
      });
      await load();
      await loadSources();
      notifyInboxChanged();
    } catch (ingestError) {
      setError(ingestError instanceof Error ? ingestError.message : "造消息失败，请重试。");
    } finally {
      setIngesting(false);
    }
  }

  /**
   * 所有动作的唯一入口：单条、勾选、跨页全选都走这里。
   * 条数变了只弹确认框，不改任何一行；确认后再带上新的条数重试一次。
   */
  async function submitAction(action: InboxAction, input: Omit<ApplyInboxActionInput, "action">) {
    setBulkBusy(true);
    setError(null);
    try {
      const outcome = classifyResult(await applyInboxAction({ action, ...input }));
      if (outcome.kind === "stale") {
        setConfirm({ kind: "stale", action, expected: outcome.expected });
        return;
      }
      setMessages((current) =>
        applyLocally(current, action, outcome, new Date().toISOString(), matchesFilters),
      );
      setScopeTotal((current) => Math.max(0, current - outcome.ids.length));
      if (outcome.ids.length > 0) {
        setUndo({ action, ids: outcome.ids, taskIds: outcome.taskIds });
      }
      setConfirm(null);
      exitSelecting();
      await refreshCounts();
      notifyInboxChanged();
      if (action === "task") notifyTasksChanged();
    } catch (actionError) {
      setError(actionError instanceof Error ? actionError.message : "处理失败，请重试。");
      // 本地列表可能已经乐观改过一半，直接按后端重载。
      await load();
    } finally {
      setBulkBusy(false);
    }
  }

  function handleBulkAction(action: InboxAction) {
    const intent = resolveBulkIntent(selection, action);
    switch (intent.kind) {
      case "noop":
        return;
      case "scope":
        void submitAction(action, { scope: currentScope, expectedCount: intent.expectedCount });
        return;
      case "confirm":
        setConfirm({ kind: "task", ids: intent.ids });
        return;
      case "ids":
        void submitAction(action, { ids: intent.ids });
    }
  }

  async function runUndo(state: UndoState) {
    setBulkBusy(true);
    setError(null);
    try {
      await undoInboxAction({ action: state.action, ids: state.ids, taskIds: state.taskIds });
      setUndo(null);
      // 撤销要回到原状，手工回填容易错位，直接重载一次更稳。
      await load();
      notifyInboxChanged();
      if (state.action === "task") notifyTasksChanged();
    } catch (undoError) {
      setError(undoError instanceof Error ? undoError.message : "撤销失败，请重试。");
    } finally {
      setBulkBusy(false);
    }
  }

  /** 详情页的撤销：只有一条，动作由处理结果反推。 */
  async function undoSelected() {
    if (!selectedMessage || mutating) return;
    const payload = undoPayloadFromMessage(selectedMessage);
    if (!payload) return;
    setMutating(true);
    setError(null);
    try {
      await undoInboxAction(payload);
      await load();
      notifyInboxChanged();
      if (payload.action === "task") notifyTasksChanged();
    } catch (undoError) {
      setError(undoError instanceof Error ? undoError.message : "撤销失败，请重试。");
    } finally {
      setMutating(false);
    }
  }

  /** 确认框点「确定」：条数变了就带新数字重试，否则按勾选的 id 执行。 */
  function confirmPending() {
    if (!confirm) return;
    if (confirm.kind === "stale") {
      void submitAction(confirm.action, {
        scope: currentScope,
        expectedCount: confirm.expected,
      });
      return;
    }
    void submitAction("task", { ids: confirm.ids });
  }

  return {
    mutating,
    ingesting,
    bulkBusy,
    selecting,
    selection,
    confirm,
    undo,
    toggleSelecting: () => (selecting ? exitSelecting() : setSelecting(true)),
    exitSelecting,
    resetSelection,
    toggleSelection: (messageId: string) =>
      setSelection(
        toggle(
          selection,
          messageId,
          messages.map((message) => message.id),
        ),
      ),
    selectAllVisible: () => setSelection(selectVisible(messages.map((message) => message.id))),
    clearSelection: () => setSelection(emptySelection),
    selectAllInScope: () => setSelection(selectScope(scopeTotal)),
    cancelConfirm: () => setConfirm(null),
    confirmPending,
    dismissUndo: () => setUndo(null),
    undoLast: () => (undo ? runUndo(undo) : Promise.resolve()),
    selectMessage,
    toggleRead,
    dismiss,
    convert,
    openSelectedLink,
    openRelated,
    ingestSample,
    handleBulkAction,
    undoSelected,
  };
}

export type InboxActions = ReturnType<typeof useInboxActions>;
