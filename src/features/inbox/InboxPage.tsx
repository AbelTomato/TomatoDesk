import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { isTauri } from "@tauri-apps/api/core";
import { getCurrentWindow } from "@tauri-apps/api/window";

import { Button, ConfirmDialog } from "../../components/ui";
import {
  applyInboxAction,
  countInboxMessages,
  convertInboxMessageToTask,
  getInboxReadBackStatus,
  getThread,
  ingestInboxMessage,
  listInboxMessagesPage,
  listInboxSources,
  markInboxMessageRead,
  markInboxMessageUnread,
  previewMode,
  undoInboxAction,
  type ApplyInboxActionInput,
  type InboxAction,
  type InboxActionResult,
  type InboxCounts,
  type InboxMessage,
  type InboxReadBackStatus,
  type InboxScopeFilter,
  type InboxSource,
  type InboxSyncSummary,
  type InboxTab,
} from "../../lib/api";
import { useToolbarSlot } from "../../app/useToolbar";
import { notifyInboxChanged, notifyTasksChanged } from "../../lib/events";
import { formatRelative } from "../../lib/format";
import { openExternal } from "../../lib/openExternal";
import { nextAfterRemoval } from "../../lib/selection";
import BulkActionBar from "./BulkActionBar";
import InboxList from "./InboxList";
import InboxMessageDetail from "./InboxMessageDetail";
import InboxSourceRail from "./InboxSourceRail";
import InboxToolbar from "./InboxToolbar";
import {
  emptySelection,
  isEmpty,
  selectScope,
  selectVisible,
  toggle,
  type InboxSelection,
} from "./inboxSelection";
import { actionDoneLabels, actionLabels, inboxTabOrder, latestSyncedAt, tabLabels } from "./shared";

const PAGE_SIZE = 50;
/** 超过这个条数才为「转为待办」弹确认框：小批量误点还能自己取消，大批量很难。 */
const TASK_CONFIRM_THRESHOLD = 20;
/** 撤销窗口：够按一次，也不至于让人以为它一直在。 */
const UNDO_WINDOW_MS = 8000;

const emptyCounts: InboxCounts = { all: 0, pending: 0, task: 0, dismissed: 0, unread: 0 };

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

/** 收件箱：来源、消息流、详情三栏；处理动作全部人工触发。 */
function InboxPage({
  onOpenTasks,
  onOpenThread,
  initialMessageId,
}: {
  onOpenTasks: () => void;
  /** 通知已关联到本地线程时跳仓库详情；仓库页由外层切换。 */
  onOpenThread: (repoId: string, threadId: string) => void;
  /** 从待办「查看原消息」进来时定位到指定消息。 */
  initialMessageId?: string | null;
}) {
  const [sources, setSources] = useState<InboxSource[]>([]);
  const [messages, setMessages] = useState<InboxMessage[]>([]);
  const [counts, setCounts] = useState<InboxCounts>(emptyCounts);
  const [selectedId, setSelectedId] = useState<string | null>(null);
  // 带消息 id 进来时先看「全部」，否则已处理的消息不在待处理列表里。
  const [filter, setFilter] = useState<InboxTab>(initialMessageId ? "all" : "pending");
  const [unreadOnly, setUnreadOnly] = useState(false);
  const [category, setCategory] = useState("all");
  const [sourceId, setSourceId] = useState<string | null>(null);
  const [cursor, setCursor] = useState<string | null>(null);
  const [hasMore, setHasMore] = useState(false);
  /** 当前筛选下的总条数，只用于「选择全部 N 条」那一步。 */
  const [scopeTotal, setScopeTotal] = useState(0);
  const [loading, setLoading] = useState(true);
  const [loadingMore, setLoadingMore] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const [mutating, setMutating] = useState(false);
  const [ingesting, setIngesting] = useState(false);
  const [selecting, setSelecting] = useState(false);
  const [selection, setSelection] = useState<InboxSelection>(emptySelection);
  const [bulkBusy, setBulkBusy] = useState(false);
  const [confirm, setConfirm] = useState<ConfirmState | null>(null);
  const [undo, setUndo] = useState<UndoState | null>(null);
  const [readBack, setReadBack] = useState<InboxReadBackStatus | null>(null);
  const requestId = useRef(0);
  const sampleIndex = useRef(0);
  const appliedInitial = useRef(false);
  /** 选中项消失前的位置：忽略或删除后落到原位置的下一条，而不是弹回列表顶部。 */
  const lastSelection = useRef<{ index: number }>({ index: 0 });

  /**
   * 计数只随来源与分类变化，不随 Tab 与未读变化：
   * 这样同一来源下四个 Tab 的数字加起来等于「全部」。
   */
  const countFilter = useMemo(
    () => ({ sourceId, category: category === "all" ? null : category }),
    [category, sourceId],
  );

  /** 列表与「选择全部」共用同一套筛选，避免两处慢慢漂移。 */
  const currentScope = useMemo<InboxScopeFilter>(
    () => ({
      tab: filter,
      unreadOnly,
      category: category === "all" ? null : category,
      sourceId,
    }),
    [category, filter, sourceId, unreadOnly],
  );

  const refreshCounts = useCallback(async () => {
    try {
      setCounts(await countInboxMessages(countFilter));
    } catch {
      // 角标失败不影响列表，保留上一次的数字。
    }
  }, [countFilter]);

  const load = useCallback(async () => {
    const currentRequest = ++requestId.current;
    setLoading(true);
    setError(null);
    setNotice(null);
    try {
      const [page, nextCounts] = await Promise.all([
        listInboxMessagesPage({
          tab: filter,
          unreadOnly,
          category: category === "all" ? null : category,
          sourceId,
          limit: PAGE_SIZE,
        }),
        countInboxMessages(countFilter),
      ]);
      if (currentRequest !== requestId.current) return;
      setMessages(page.messages);
      setCursor(page.nextCursor);
      setHasMore(page.hasMore);
      setScopeTotal(page.total);
      setCounts(nextCounts);
    } catch (loadError) {
      if (currentRequest !== requestId.current) return;
      setMessages([]);
      setCursor(null);
      setHasMore(false);
      setError(loadError instanceof Error ? loadError.message : "加载收件箱失败，请重试。");
    } finally {
      if (currentRequest === requestId.current) setLoading(false);
    }
  }, [category, countFilter, filter, sourceId, unreadOnly]);

  useEffect(() => {
    void load();
  }, [load]);

  // 消息源是只读展示，进页面取一次；开发用 ingest 新建来源后要再取一次。
  const loadSources = useCallback(async () => {
    try {
      setSources(await listInboxSources());
    } catch {
      setSources([]);
    }
  }, []);

  useEffect(() => {
    void loadSources();
  }, [loadSources]);

  // 已读回写失败不阻塞本地已读，但要在消息源栏提示一句，避免「已读」悄悄没同步出去。
  const loadReadBack = useCallback(async () => {
    try {
      setReadBack(await getInboxReadBackStatus());
    } catch {
      setReadBack(null);
    }
  }, []);

  useEffect(() => {
    void loadReadBack();
  }, [loadReadBack]);

  /**
   * 通知由后台每五分钟轮询一次，同步完成后发事件过来。
   * 这里静默重载：用户正在读的那条如果还在列表里，选中项不会跳走。
   */
  useEffect(() => {
    if (!isTauri()) return;
    let disposed = false;
    const stops: Array<() => void> = [];
    void getCurrentWindow()
      .listen<InboxSyncSummary | null>("inbox-sync-updated", () => {
        if (disposed) return;
        void load();
        void loadSources();
      })
      .then((stop) => {
        if (disposed) stop();
        else stops.push(stop);
      });
    void getCurrentWindow()
      .listen("inbox-read-back-updated", () => {
        if (!disposed) void loadReadBack();
      })
      .then((stop) => {
        if (disposed) stop();
        else stops.push(stop);
      });
    return () => {
      disposed = true;
      stops.forEach((stop) => stop());
    };
  }, [load, loadReadBack, loadSources]);

  // 换筛选或切 Tab 时退出选择态：否则「选择全部」会带着上一屏的条数去执行。
  useEffect(() => {
    setSelecting(false);
    setSelection(emptySelection);
    setConfirm(null);
  }, [category, filter, sourceId, unreadOnly]);

  // 撤销窗口：一次动作只留最近一次，8 秒后自己消失。
  useEffect(() => {
    if (!undo) return;
    const timer = window.setTimeout(() => setUndo(null), UNDO_WINDOW_MS);
    return () => window.clearTimeout(timer);
  }, [undo]);

  const loadMore = useCallback(async () => {
    if (!hasMore || loadingMore || loading || !cursor) return;
    const currentRequest = requestId.current;
    setLoadingMore(true);
    try {
      const page = await listInboxMessagesPage({
        tab: filter,
        unreadOnly,
        category: category === "all" ? null : category,
        sourceId,
        cursor,
        limit: PAGE_SIZE,
      });
      if (currentRequest !== requestId.current) return;
      setMessages((current) => {
        const seen = new Set(current.map((message) => message.id));
        return [...current, ...page.messages.filter((message) => !seen.has(message.id))];
      });
      setCursor(page.nextCursor);
      setHasMore(page.hasMore);
      setScopeTotal(page.total);
    } catch (loadError) {
      if (currentRequest !== requestId.current) return;
      setError(loadError instanceof Error ? loadError.message : "加载更多失败，请重试。");
    } finally {
      setLoadingMore(false);
    }
  }, [category, cursor, filter, hasMore, loading, loadingMore, sourceId, unreadOnly]);

  const matchesFilters = useCallback(
    (message: InboxMessage) => {
      if (filter === "pending" && message.triagedAt) return false;
      if (filter === "task" && message.triageOutcome !== "task") return false;
      if (filter === "dismissed" && message.triageOutcome !== "dismissed") return false;
      if (unreadOnly && message.readAt) return false;
      if (category !== "all" && message.category !== category) return false;
      if (sourceId && message.sourceId !== sourceId) return false;
      return true;
    },
    [category, filter, sourceId, unreadOnly],
  );

  /** 单条变化后按当前筛选就地更新或移除，避免整页重载。 */
  const applyMessage = useCallback(
    (updated: InboxMessage) => {
      setMessages((current) => {
        if (!matchesFilters(updated)) return current.filter((message) => message.id !== updated.id);
        return current.map((message) => (message.id === updated.id ? updated : message));
      });
    },
    [matchesFilters],
  );

  useEffect(() => {
    if (messages.length === 0) {
      if (selectedId !== null) setSelectedId(null);
      return;
    }
    // 从待办回跳时只应用一次，之后用户自己选哪条就停在哪条。
    if (
      !appliedInitial.current &&
      initialMessageId &&
      messages.some((message) => message.id === initialMessageId)
    ) {
      appliedInitial.current = true;
      lastSelection.current = {
        index: messages.findIndex((message) => message.id === initialMessageId),
      };
      setSelectedId(initialMessageId);
      return;
    }
    const index = messages.findIndex((message) => message.id === selectedId);
    if (index >= 0) {
      lastSelection.current = { index };
      return;
    }
    // 选中项不在列表里：它被处理掉了（忽略、删除或不再符合筛选）。
    // 落到它原来的位置，也就是原来的下一条；越界则退到最后一条。
    const next = nextAfterRemoval(messages, lastSelection.current.index);
    if (next) setSelectedId(next.id);
  }, [initialMessageId, messages, selectedId]);

  const selectedMessage = messages.find((message) => message.id === selectedId) ?? null;
  const selectedSource = selectedMessage
    ? (sources.find((source) => source.id === selectedMessage.sourceId) ?? null)
    : null;
  // 同步时间取所有启用来源里最新的一次，GitHub 与多个邮箱账户共用同一个位置。
  const lastSyncedAt = latestSyncedAt(sources);

  useToolbarSlot({
    title: "收件箱",
    meta: lastSyncedAt ? `${formatRelative(lastSyncedAt)}同步` : null,
  });

  /**
   * 点开未读消息即视为读过；失败不打断阅读。
   * 「只看未读」下不自动标已读：那样读一条就从列表里消失一条，反而打断扫读。
   */
  async function selectMessage(message: InboxMessage) {
    setSelectedId(message.id);
    if (message.readAt || unreadOnly) return;
    try {
      const updated = await markInboxMessageRead(message.id);
      applyMessage(updated);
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
      applyMessage(updated);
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

  /** 乐观更新：只改真正变了的行，再按当前筛选决定留还是走。 */
  function applyLocally(action: InboxAction, result: InboxActionResult) {
    const touched = new Set(result.appliedIds);
    const taskByMessage = new Map(
      result.appliedIds.map((id, index) => [id, result.taskIds[index] ?? null]),
    );
    const now = new Date().toISOString();
    setMessages((current) =>
      current
        .map((message) => {
          if (!touched.has(message.id)) return message;
          switch (action) {
            case "read":
              return { ...message, readAt: message.readAt ?? now };
            case "unread":
              return { ...message, readAt: null };
            case "dismiss":
              // 忽略隐含已读，和后端保持一致，避免计数刷新前列表还显示未读点。
              return {
                ...message,
                readAt: message.readAt ?? now,
                triagedAt: now,
                triageOutcome: "dismissed" as const,
                triageRefId: null,
              };
            case "task":
              return {
                ...message,
                triagedAt: now,
                triageOutcome: "task" as const,
                triageRefId: taskByMessage.get(message.id) ?? null,
              };
          }
        })
        .filter(matchesFilters),
    );
  }

  function exitSelecting() {
    setSelecting(false);
    setSelection(emptySelection);
  }

  /**
   * 所有动作的唯一入口：单条、勾选、跨页全选都走这里。
   * 条数变了只弹确认框，不改任何一行；确认后再带上新的条数重试一次。
   */
  async function submitAction(action: InboxAction, input: Omit<ApplyInboxActionInput, "action">) {
    setBulkBusy(true);
    setError(null);
    try {
      const result = await applyInboxAction({ action, ...input });
      if (result.staleCount !== null) {
        setConfirm({ kind: "stale", action, expected: result.staleCount });
        return;
      }
      applyLocally(action, result);
      setScopeTotal((current) => Math.max(0, current - result.appliedIds.length));
      if (result.appliedIds.length > 0) {
        setUndo({ action, ids: result.appliedIds, taskIds: result.taskIds });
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
    if (isEmpty(selection)) return;
    if (selection.mode === "scope") {
      void submitAction(action, {
        scope: currentScope,
        expectedCount: selection.total,
      });
      return;
    }
    if (action === "task" && selection.ids.length > TASK_CONFIRM_THRESHOLD) {
      setConfirm({ kind: "task", ids: selection.ids });
      return;
    }
    void submitAction(action, { ids: selection.ids });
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
    if (!selectedMessage?.triageOutcome || mutating) return;
    const action: InboxAction = selectedMessage.triageOutcome === "task" ? "task" : "dismiss";
    const taskIds =
      action === "task" && selectedMessage.triageRefId ? [selectedMessage.triageRefId] : [];
    setMutating(true);
    setError(null);
    try {
      await undoInboxAction({ action, ids: [selectedMessage.id], taskIds });
      await load();
      notifyInboxChanged();
      if (action === "task") notifyTasksChanged();
    } catch (undoError) {
      setError(undoError instanceof Error ? undoError.message : "撤销失败，请重试。");
    } finally {
      setMutating(false);
    }
  }

  // 计数直接从各自条件算出，不再用 all - pending 凑数。
  const tabCounts: Record<InboxTab, number> = {
    pending: counts.pending,
    task: counts.task,
    dismissed: counts.dismissed,
    all: counts.all,
  };
  const tabs = inboxTabOrder.map((tab) => ({
    id: tab,
    label: tabLabels[tab],
    count: tabCounts[tab],
  }));

  return (
    <div className="flex min-h-0 flex-1 flex-col">
      <InboxToolbar
        tabs={tabs}
        filter={filter}
        onFilterChange={setFilter}
        unreadOnly={unreadOnly}
        onToggleUnread={() => setUnreadOnly((current) => !current)}
        category={category}
        onCategoryChange={setCategory}
        sources={sources}
        sourceId={sourceId}
        onSourceChange={setSourceId}
        selecting={selecting}
        canSelect={messages.length > 0}
        onToggleSelecting={() => (selecting ? exitSelecting() : setSelecting(true))}
        onRefresh={() => void load()}
        devAction={
          import.meta.env.DEV && !previewMode ? (
            <Button
              variant="ghost"
              size="sm"
              disabled={ingesting}
              onClick={() => void ingestSample()}
            >
              {ingesting ? "写入中…" : "造一条示例消息"}
            </Button>
          ) : null
        }
      />

      {error ? (
        <div className="flex flex-wrap items-center justify-between gap-3 callout callout-error border-b border-border px-5 py-2.5 text-sm text-destructive sm:px-7">
          <p>{error}</p>
          <button
            className="text-xs font-medium underline"
            type="button"
            onClick={() => void load()}
          >
            重新加载
          </button>
        </div>
      ) : null}
      {undo ? (
        <div className="flex flex-wrap items-center justify-between gap-3 callout callout-success border-b border-border px-5 py-2.5 text-sm text-success sm:px-7">
          <p>
            {actionDoneLabels[undo.action]} {undo.ids.length} 条
          </p>
          <div className="flex items-center gap-3">
            <button
              className="text-xs font-medium underline"
              type="button"
              disabled={bulkBusy}
              onClick={() => void runUndo(undo)}
            >
              撤销
            </button>
            <button
              className="text-xs font-medium underline"
              type="button"
              onClick={() => setUndo(null)}
            >
              知道了
            </button>
          </div>
        </div>
      ) : null}
      {notice ? (
        <div className="flex flex-wrap items-center justify-between gap-3 callout callout-success border-b border-border px-5 py-2.5 text-sm text-success sm:px-7">
          <p>{notice}</p>
          <div className="flex items-center gap-3">
            <button className="text-xs font-medium underline" type="button" onClick={onOpenTasks}>
              去待办页
            </button>
            <button
              className="text-xs font-medium underline"
              type="button"
              onClick={() => setNotice(null)}
            >
              知道了
            </button>
          </div>
        </div>
      ) : null}

      <div className="grid min-h-0 flex-1 lg:grid-cols-[13rem_minmax(17rem,0.95fr)_minmax(21rem,1.05fr)]">
        <InboxSourceRail
          sources={sources}
          sourceId={sourceId}
          onSelectSource={setSourceId}
          readBack={readBack}
        />

        <InboxList
          messages={messages}
          selectedId={selectedId}
          filter={filter}
          unreadOnly={unreadOnly}
          selecting={selecting}
          selection={selection}
          loading={loading}
          loadingMore={loadingMore}
          hasMore={hasMore}
          error={error}
          onSelectMessage={(message) => void selectMessage(message)}
          onToggleSelection={(messageId) =>
            setSelection(
              toggle(
                selection,
                messageId,
                messages.map((item) => item.id),
              ),
            )
          }
          onSelectVisible={() => setSelection(selectVisible(messages.map((item) => item.id)))}
          onClearSelection={() => setSelection(emptySelection)}
          onLoadMore={() => void loadMore()}
        />

        <InboxMessageDetail
          message={selectedMessage}
          source={selectedSource}
          mutating={mutating || bulkBusy}
          onToggleRead={() => void toggleRead()}
          onDismiss={() => void dismiss()}
          onConvert={() => void convert()}
          onUndo={() => void undoSelected()}
          onOpenLink={() => void openSelectedLink()}
          onOpenLocal={
            selectedMessage?.relatedKind === "github_thread" && selectedMessage.relatedId
              ? () => void openRelated()
              : null
          }
        />
      </div>

      {selecting ? (
        <BulkActionBar
          selection={selection}
          hasMore={hasMore}
          scopeTotal={scopeTotal}
          busy={bulkBusy}
          onSelectScope={() => setSelection(selectScope(scopeTotal))}
          onAction={handleBulkAction}
          onClear={exitSelecting}
        />
      ) : null}

      {confirm ? (
        <ConfirmDialog
          title={confirm.kind === "stale" ? "条数变了" : `转为待办 ${confirm.ids.length} 条`}
          description={
            confirm.kind === "stale"
              ? `现在是 ${confirm.expected} 条，仍要${actionLabels[confirm.action]}吗？`
              : "会按消息标题新建待办。撤销只解除关联，待办会留下。"
          }
          details={
            confirm.kind === "task"
              ? confirm.ids
                  .slice(0, 5)
                  .map((id) => messages.find((message) => message.id === id)?.title ?? id)
              : undefined
          }
          confirmLabel={confirm.kind === "stale" ? "仍要处理" : "转为待办"}
          busy={bulkBusy}
          onCancel={() => setConfirm(null)}
          onConfirm={() => {
            if (confirm.kind === "stale") {
              void submitAction(confirm.action, {
                scope: currentScope,
                expectedCount: confirm.expected,
              });
              return;
            }
            void submitAction("task", { ids: confirm.ids });
          }}
        >
          {confirm.kind === "task" && confirm.ids.length > 5 ? (
            <p className="mt-2 font-mono text-xs text-muted-foreground">
              还有 {confirm.ids.length - 5} 条未列出
            </p>
          ) : null}
        </ConfirmDialog>
      ) : null}
    </div>
  );
}

export default InboxPage;
