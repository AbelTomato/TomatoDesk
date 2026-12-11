import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { isTauri } from "@tauri-apps/api/core";
import { getCurrentWindow } from "@tauri-apps/api/window";

import {
  countCaptures,
  getCapture,
  listCapturesPage,
  listTags,
  listTagsWithCounts,
  searchCaptures,
  type CaptureCounts,
  type CaptureSort,
  type CaptureSummary,
  type Tag,
  type TagWithCount,
} from "../../lib/api";
import {
  CAPTURE_PAGE_SIZE,
  CAPTURE_SEARCH_LIMIT,
  sortTagCounts,
  type ArchivedFilter,
  type KindFilter,
} from "./shared";

const emptyCounts: CaptureCounts = { all: 0, active: 0, archived: 0 };

export interface UseCapturesQueryInput {
  /** 走查入口 `?view=captures&tag=<id>` 带进来的初始筛选；之后由页面自持。 */
  initialTagIds?: string[];
}

/**
 * 随记的查询层：筛选值、首屏与翻页、计数、标签计数，以及按搜索条件算出的可见行。
 *
 * 筛选值放这里而不是页面，是因为它们和取数是一件事：`filterInput` 变了就要重取。
 * 选择态不放这里——它属于「准备批量操作」，由页面持有。
 */
export function useCapturesQuery({ initialTagIds }: UseCapturesQueryInput = {}) {
  const [captures, setCaptures] = useState<CaptureSummary[]>([]);
  const [tags, setTags] = useState<Tag[]>([]);
  const [tagCounts, setTagCounts] = useState<TagWithCount[]>([]);
  const [counts, setCounts] = useState<CaptureCounts>(emptyCounts);
  const [tagIds, setTagIds] = useState<string[]>(() => initialTagIds ?? []);
  const [tagFiltersExpanded, setTagFiltersExpanded] = useState(false);
  const [query, setQuery] = useState("");
  const [archivedFilter, setArchivedFilter] = useState<ArchivedFilter>("active");
  const [kindFilter, setKindFilter] = useState<KindFilter>("all");
  const [sortOrder, setSortOrder] = useState<CaptureSort>("updated");
  const [cursor, setCursor] = useState<string | null>(null);
  const [hasMore, setHasMore] = useState(false);
  const [initialLoading, setInitialLoading] = useState(true);
  const [loadingMore, setLoadingMore] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const requestId = useRef(0);
  /** 当前列表里的 id：后台补全只更新已经看得见的那一行，避免整页重载丢掉翻页进度。 */
  const loadedIdsRef = useRef<Set<string>>(new Set());

  const searching = query.trim().length > 0;
  const selectedTagIds = useMemo(() => new Set(tagIds), [tagIds]);

  const filterInput = useMemo(
    () => ({
      archived: archivedFilter === "all" ? null : archivedFilter === "archived",
      kind: kindFilter === "all" ? null : kindFilter,
      sort: sortOrder,
      tagIds,
    }),
    [archivedFilter, kindFilter, sortOrder, tagIds],
  );

  const refreshCounts = useCallback(async () => {
    try {
      setCounts(await countCaptures(kindFilter === "all" ? undefined : kindFilter));
    } catch {
      // 计数失败不影响列表，保留上一次的角标即可。
    }
  }, [kindFilter]);

  const refreshTagCounts = useCallback(async () => {
    try {
      setTagCounts(sortTagCounts(await listTagsWithCounts()));
    } catch {
      // 标签计数失败不影响列表筛选，保留上一次结果。
    }
  }, []);

  /** 首屏只取 50 条；搜索走 FTS，最多 100 条且不分页。 */
  const loadFirstPage = useCallback(async () => {
    const currentRequest = ++requestId.current;
    const keyword = query.trim();
    setInitialLoading(true);
    setError(null);
    try {
      const [nextTags, nextTagCounts, nextCounts] = await Promise.all([
        listTags(),
        listTagsWithCounts(),
        countCaptures(kindFilter === "all" ? undefined : kindFilter),
      ]);
      if (currentRequest !== requestId.current) return;
      setTags(nextTags);
      setTagCounts(sortTagCounts(nextTagCounts));
      setCounts(nextCounts);

      if (keyword) {
        const results = await searchCaptures(keyword);
        if (currentRequest !== requestId.current) return;
        setCaptures(results.slice(0, CAPTURE_SEARCH_LIMIT));
        setCursor(null);
        setHasMore(false);
      } else {
        const page = await listCapturesPage({ ...filterInput, limit: CAPTURE_PAGE_SIZE });
        if (currentRequest !== requestId.current) return;
        setCaptures(page.captures);
        setCursor(page.nextCursor);
        setHasMore(page.hasMore);
      }
    } catch (loadError) {
      if (currentRequest !== requestId.current) return;
      setCaptures([]);
      setCursor(null);
      setHasMore(false);
      setError(loadError instanceof Error ? loadError.message : "加载随记失败，请重试。");
    } finally {
      if (currentRequest === requestId.current) setInitialLoading(false);
    }
  }, [filterInput, kindFilter, query]);

  const loadMore = useCallback(async () => {
    if (!hasMore || loadingMore || initialLoading || searching || !cursor) return;
    const currentRequest = requestId.current;
    setLoadingMore(true);
    try {
      const page = await listCapturesPage({ ...filterInput, cursor, limit: CAPTURE_PAGE_SIZE });
      if (currentRequest !== requestId.current) return;
      setCaptures((current) => {
        const seen = new Set(current.map((capture) => capture.id));
        return [...current, ...page.captures.filter((capture) => !seen.has(capture.id))];
      });
      setCursor(page.nextCursor);
      setHasMore(page.hasMore);
    } catch (loadError) {
      if (currentRequest !== requestId.current) return;
      setError(loadError instanceof Error ? loadError.message : "加载更多失败，请重试。");
    } finally {
      setLoadingMore(false);
    }
  }, [cursor, filterInput, hasMore, initialLoading, loadingMore, searching]);

  // 输入停顿 220ms 再查，避免每敲一个字都打一轮 IPC。
  useEffect(() => {
    const timer = window.setTimeout(() => void loadFirstPage(), 220);
    return () => window.clearTimeout(timer);
  }, [loadFirstPage]);

  useEffect(() => {
    if (!isTauri()) return;
    let disposed = false;
    const listener = getCurrentWindow().listen("quick-capture-completed", () => {
      if (!disposed) void loadFirstPage();
    });
    void listener.then((stop) => {
      if (disposed) stop();
    });
    return () => {
      disposed = true;
      void listener.then((stop) => stop()).catch(() => {});
    };
  }, [loadFirstPage]);

  useEffect(() => {
    loadedIdsRef.current = new Set(captures.map((capture) => capture.id));
  }, [captures]);

  // 链接抓取结束后替换那一行：成功与失败都只刷新单行，避免整页重载丢掉翻页进度。
  useEffect(() => {
    if (!isTauri() || searching) return;
    let disposed = false;
    const refreshRow = (id: string) => {
      if (disposed || !loadedIdsRef.current.has(id)) return;
      void getCapture(id)
        .then((updated) => {
          if (disposed) return;
          setCaptures((current) =>
            current.map((capture) => (capture.id === id ? { ...capture, ...updated } : capture)),
          );
        })
        .catch(() => {
          // 单行刷新失败不值得打扰用户，下次刷新列表还会拿到最新值。
        });
    };
    const listeners = Promise.all([
      getCurrentWindow().listen<string>("capture-enriched", (event) => refreshRow(event.payload)),
      getCurrentWindow().listen<string>("capture-enrich-failed", (event) =>
        refreshRow(event.payload),
      ),
    ]).then((stops) => () => stops.forEach((stop) => stop()));
    return () => {
      disposed = true;
      void listeners.then((stop) => stop()).catch(() => {});
    };
  }, [searching]);

  const visibleCaptures = useMemo(() => {
    // 搜索不分页，由前端沿用归档、类型与标签筛选；普通列表条件已在 SQL 中完成。
    const bySearchFilters = searching
      ? captures
          .filter((capture) => {
            if (archivedFilter === "all") return true;
            return Boolean(capture.archivedAt) === (archivedFilter === "archived");
          })
          .filter((capture) => kindFilter === "all" || capture.kind === kindFilter)
      : captures;
    return bySearchFilters.filter((capture) =>
      tagIds.every((tagId) => capture.tags.some((tag) => tag.id === tagId)),
    );
  }, [archivedFilter, captures, kindFilter, searching, tagIds]);

  /** 子栏「全部」跟着归档与类型筛选走，和左侧列表看到的总数保持一致。 */
  const railTotal =
    archivedFilter === "all"
      ? counts.all
      : archivedFilter === "archived"
        ? counts.archived
        : counts.active;

  const archivedTabs = useMemo(
    () => [
      { id: "active", label: "未归档", count: counts.active },
      { id: "archived", label: "已归档", count: counts.archived },
      { id: "all", label: "全部", count: counts.all },
    ],
    [counts],
  );

  return {
    captures,
    setCaptures,
    tags,
    tagCounts,
    counts,
    tagIds,
    setTagIds,
    tagFiltersExpanded,
    setTagFiltersExpanded,
    query,
    setQuery,
    archivedFilter,
    setArchivedFilter,
    kindFilter,
    setKindFilter,
    sortOrder,
    setSortOrder,
    searching,
    selectedTagIds,
    filterInput,
    initialLoading,
    loadingMore,
    hasMore,
    error,
    setError,
    visibleCaptures,
    railTotal,
    archivedTabs,
    loadFirstPage,
    loadMore,
    refreshCounts,
    refreshTagCounts,
  };
}

export type CapturesQuery = ReturnType<typeof useCapturesQuery>;
