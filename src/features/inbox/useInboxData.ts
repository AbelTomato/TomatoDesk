import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { isTauri } from "@tauri-apps/api/core";
import { getCurrentWindow } from "@tauri-apps/api/window";

import {
  countInboxMessages,
  getInboxReadBackStatus,
  listInboxMessagesPage,
  listInboxSources,
  type InboxCounts,
  type InboxMessage,
  type InboxReadBackStatus,
  type InboxScopeFilter,
  type InboxSource,
  type InboxSyncSummary,
  type InboxTab,
} from "../../lib/api";

const PAGE_SIZE = 50;

const emptyCounts: InboxCounts = { all: 0, pending: 0, task: 0, dismissed: 0, unread: 0 };

export interface InboxDataFilters {
  filter: InboxTab;
  unreadOnly: boolean;
  /** `"all"` 表示不限分类。 */
  category: string;
  sourceId: string | null;
}

/**
 * 收件箱的数据层：加载、分页、计数、来源、已读回写状态。
 *
 * 筛选值由页面持有（它们是用户输入），这里只按传入的筛选取数。`error` / `notice`
 * 也放在这里，因为动作层要往同一条提示带上写字。
 */
export function useInboxData({ filter, unreadOnly, category, sourceId }: InboxDataFilters) {
  const [sources, setSources] = useState<InboxSource[]>([]);
  const [messages, setMessages] = useState<InboxMessage[]>([]);
  const [counts, setCounts] = useState<InboxCounts>(emptyCounts);
  const [cursor, setCursor] = useState<string | null>(null);
  const [hasMore, setHasMore] = useState(false);
  /** 当前筛选下的总条数，只用于「选择全部 N 条」那一步。 */
  const [scopeTotal, setScopeTotal] = useState(0);
  const [loading, setLoading] = useState(true);
  const [loadingMore, setLoadingMore] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const [readBack, setReadBack] = useState<InboxReadBackStatus | null>(null);
  const requestId = useRef(0);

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

  return {
    sources,
    messages,
    setMessages,
    counts,
    hasMore,
    scopeTotal,
    setScopeTotal,
    loading,
    loadingMore,
    error,
    setError,
    notice,
    setNotice,
    readBack,
    currentScope,
    load,
    loadMore,
    loadSources,
    refreshCounts,
    matchesFilters,
    applyMessage,
  };
}

export type InboxData = ReturnType<typeof useInboxData>;
