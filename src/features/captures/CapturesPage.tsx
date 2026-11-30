import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { isTauri } from "@tauri-apps/api/core";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { openUrl } from "@tauri-apps/plugin-opener";

import { Badge, Button, ListItem, ListItemMeta, ListItemTitle, Tabs } from "../../components/ui";
import { cn } from "../../components/ui/cn";
import {
  archiveCapture,
  archiveCaptures,
  countCaptures,
  deleteCaptures,
  getCapture,
  listCapturesPage,
  listTags,
  listTagsWithCounts,
  openCaptureLogin,
  restoreCapture,
  retryCaptureEnrich,
  searchCaptures,
  type Capture,
  type CaptureCounts,
  type CaptureKind,
  type CaptureSort,
  type CaptureSummary,
  type Tag,
  type TagWithCount,
} from "../../lib/api";
import { useNavigation } from "../../app/useNavigation";
import { useToolbarSlot } from "../../app/useToolbar";
import { notifyCapturesChanged } from "../../lib/events";
import { formatDate } from "../../lib/format";
import { nextAfterRemoval } from "../../lib/selection";
import CaptureDetailPage from "./CaptureDetailPage";
import CapturePane from "./CapturePane";
import TagRail from "./TagRail";
import { useCaptureTags } from "./useCaptureTags";
import {
  captureTagPreview,
  describeCapture,
  describeEnrichState,
  getCaptureLabel,
  kindLabels,
  selectLoadedCaptures,
  sortTagCounts,
  toggleCaptureSelection as toggleCaptureSelectionState,
  visibleTagCounts,
} from "./shared";

type ArchivedFilter = "active" | "archived" | "all";
type KindFilter = "all" | CaptureKind;

const PAGE_SIZE = 50;
const SEARCH_LIMIT = 100;

const emptyCounts: CaptureCounts = { all: 0, active: 0, archived: 0 };

interface CapturesPageProps {
  /** 走查入口 `?view=captures&tag=<id>` 带进来的初始筛选；之后由页面自持。 */
  initialTagIds?: string[];
}

/** 随记：长期保留的个人资产，默认只看未归档，归档只是收起来而不是删除。 */
function CapturesPage({ initialTagIds }: CapturesPageProps) {
  /** 详情是不是打开着由导航栈表达；打开时详情作为覆盖层压在这两栏之上。 */
  const { route, push, back } = useNavigation();
  const detailId = route.kind === "capture" ? route.captureId : null;
  const [captures, setCaptures] = useState<CaptureSummary[]>([]);
  const [tags, setTags] = useState<Tag[]>([]);
  const [tagCounts, setTagCounts] = useState<TagWithCount[]>([]);
  const [counts, setCounts] = useState<CaptureCounts>(emptyCounts);
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [tagFiltersExpanded, setTagFiltersExpanded] = useState(false);
  const [selectedCaptureIds, setSelectedCaptureIds] = useState<Set<string>>(() => new Set());
  /** 批量删除需要就地二次确认：按钮文案换成「删除 N 条？」后才会真的删。 */
  const [confirmingDelete, setConfirmingDelete] = useState(false);
  const [tagIds, setTagIds] = useState<string[]>(() => initialTagIds ?? []);
  const [query, setQuery] = useState("");
  const [archivedFilter, setArchivedFilter] = useState<ArchivedFilter>("active");
  const [kindFilter, setKindFilter] = useState<KindFilter>("all");
  const [sortOrder, setSortOrder] = useState<CaptureSort>("updated");
  const [cursor, setCursor] = useState<string | null>(null);
  const [hasMore, setHasMore] = useState(false);
  const [initialLoading, setInitialLoading] = useState(true);
  const [loadingMore, setLoadingMore] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [mutating, setMutating] = useState(false);
  const [newTagName, setNewTagName] = useState("");
  /** 正在请求后台补全标题，避免连点重复开窗口。 */
  const [enrichBusy, setEnrichBusy] = useState(false);
  const requestId = useRef(0);
  const searchRef = useRef<HTMLInputElement | null>(null);
  const sentinelRef = useRef<HTMLDivElement | null>(null);
  const captureListRef = useRef<HTMLElement | null>(null);
  const selectionAnchorId = useRef<string | null>(null);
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

  const refreshCounts = useCallback(async (kind: KindFilter) => {
    try {
      setCounts(await countCaptures(kind === "all" ? undefined : kind));
    } catch {
      // 计数失败不影响列表，保留上一次的角标即可。
    }
  }, []);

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
        setCaptures(results.slice(0, SEARCH_LIMIT));
        setCursor(null);
        setHasMore(false);
      } else {
        const page = await listCapturesPage({ ...filterInput, limit: PAGE_SIZE });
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
      const page = await listCapturesPage({ ...filterInput, cursor, limit: PAGE_SIZE });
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

  useEffect(() => {
    setSelectedCaptureIds(new Set());
    selectionAnchorId.current = null;
  }, [filterInput, query]);

  // 选择集合一变，上一次的「确认删除」就失效，避免对着另一批记录点下确认。
  useEffect(() => {
    setConfirmingDelete(false);
  }, [selectedCaptureIds]);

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

  useEffect(() => {
    function focusSearch(event: KeyboardEvent) {
      if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === "k") {
        event.preventDefault();
        searchRef.current?.focus();
        searchRef.current?.select();
      }
    }
    window.addEventListener("keydown", focusSearch);
    return () => window.removeEventListener("keydown", focusSearch);
  }, []);

  // 滚动到列表底部时增量加载下一页。
  useEffect(() => {
    const target = sentinelRef.current;
    if (!target || !hasMore || searching) return;
    const observer = new IntersectionObserver(
      (entries) => {
        if (entries.some((entry) => entry.isIntersecting)) void loadMore();
      },
      { rootMargin: "240px 0px" },
    );
    observer.observe(target);
    return () => observer.disconnect();
  }, [hasMore, loadMore, searching]);

  const selectedCapture = captures.find((capture) => capture.id === selectedId) ?? null;
  /** 栈顶指向的那条；记录被别处删掉时退回 null，让列表接住，而不是停在空白详情上。 */
  const openCapture = detailId
    ? (captures.find((capture) => capture.id === detailId) ??
      (selectedCapture?.id === detailId ? selectedCapture : null))
    : null;

  /**
   * 标签变更后回填行内 tags 并刷新计数。当前有标签筛选时按后端结果重载一次：
   * 把命中的标签从这条记录上摘掉后，它就该立刻离开列表，而不是等下次刷新。
   */
  const handleCaptureTagsSaved = useCallback(
    (captureId: string, nextTags: Tag[]) => {
      setCaptures((current) =>
        current.map((capture) =>
          capture.id === captureId
            ? { ...capture, tags: nextTags.map(({ id, name }) => ({ id, name })) }
            : capture,
        ),
      );
      notifyCapturesChanged();
      if (tagIds.length > 0) void loadFirstPage();
      else void refreshTagCounts();
    },
    [loadFirstPage, refreshTagCounts, tagIds.length],
  );

  const handleCaptureTagsError = useCallback((message: string | null) => {
    setError(message);
  }, []);

  const captureTags = useCaptureTags(selectedId, {
    onSaved: handleCaptureTagsSaved,
    onError: handleCaptureTagsError,
  });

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

  useEffect(() => {
    function selectAllLoaded(event: KeyboardEvent) {
      if (!(event.ctrlKey || event.metaKey) || event.key.toLowerCase() !== "a") return;
      // 覆盖层打开时列表已经 inert，这里再拦一次，避免焦点还留在列表里时批量选中。
      if (openCapture !== null) return;
      if (initialLoading || visibleCaptures.length === 0) return;
      const target = event.target;
      if (!(target instanceof Node) || !captureListRef.current?.contains(target)) return;
      event.preventDefault();
      const ids = visibleCaptures.map((capture) => capture.id);
      setSelectedCaptureIds(selectLoadedCaptures(ids));
      selectionAnchorId.current = ids[0] ?? null;
    }
    window.addEventListener("keydown", selectAllLoaded);
    return () => window.removeEventListener("keydown", selectAllLoaded);
  }, [initialLoading, openCapture, visibleCaptures]);

  useEffect(() => {
    if (visibleCaptures.length === 0) {
      if (selectedId !== null) setSelectedId(null);
      return;
    }
    if (!visibleCaptures.some((capture) => capture.id === selectedId)) {
      setSelectedId(visibleCaptures[0].id);
    }
  }, [selectedId, visibleCaptures]);

  async function toggleArchived() {
    if (!selectedCapture || mutating) return;
    setMutating(true);
    setError(null);
    try {
      const updated = selectedCapture.archivedAt
        ? await restoreCapture(selectedCapture.id)
        : await archiveCapture(selectedCapture.id);
      // 筛选在后端完成，归档后不再匹配当前筛选的行要就地移除。
      const stillMatches =
        archivedFilter === "all" || Boolean(updated.archivedAt) === (archivedFilter === "archived");
      // 归档后不再符合当前筛选：详情留在原地没有意义，退回列表。
      if (!stillMatches && detailId) back();
      setCaptures((current) =>
        stillMatches
          ? current.map((capture) =>
              capture.id === updated.id ? { ...capture, ...updated } : capture,
            )
          : current.filter((capture) => capture.id !== updated.id),
      );
      void refreshCounts(kindFilter);
      notifyCapturesChanged();
    } catch (updateError) {
      setError(updateError instanceof Error ? updateError.message : "更新归档状态失败，请重试。");
    } finally {
      setMutating(false);
    }
  }

  async function archiveSelected(archived: boolean) {
    if (selectedCaptureIds.size === 0 || mutating) return;
    const selectedIds = new Set(selectedCaptureIds);
    setMutating(true);
    setError(null);
    try {
      await archiveCaptures([...selectedIds], archived);
      const now = new Date().toISOString();
      setCaptures((current) =>
        current.flatMap((capture) => {
          if (!selectedIds.has(capture.id)) return [capture];
          const updated = {
            ...capture,
            archivedAt: archived ? (capture.archivedAt ?? now) : null,
            updatedAt: now,
          };
          const stillMatches =
            archivedFilter === "all" ||
            Boolean(updated.archivedAt) === (archivedFilter === "archived");
          return stillMatches ? [updated] : [];
        }),
      );
      setSelectedCaptureIds(new Set());
      selectionAnchorId.current = null;
      void refreshCounts(kindFilter);
      notifyCapturesChanged();
    } catch (updateError) {
      setError(
        updateError instanceof Error ? updateError.message : "批量更新归档状态失败，请重试。",
      );
    } finally {
      setMutating(false);
    }
  }

  /** 批量删除：第一次点击只切成确认态，第二次才真删；不弹 modal。 */
  async function deleteSelected() {
    if (selectedCaptureIds.size === 0 || mutating) return;
    if (!confirmingDelete) {
      setConfirmingDelete(true);
      return;
    }
    const deletedIds = new Set(selectedCaptureIds);
    // 落点用删除前的可见列表算：原索引上的元素就是被删那条的下一条。
    const removedIndex = selectedId
      ? visibleCaptures.findIndex((capture) => capture.id === selectedId)
      : -1;
    const remaining = visibleCaptures.filter((capture) => !deletedIds.has(capture.id));
    const next = removedIndex >= 0 ? nextAfterRemoval(remaining, removedIndex) : null;

    setMutating(true);
    setError(null);
    try {
      await deleteCaptures([...deletedIds]);
      setCaptures((current) => current.filter((capture) => !deletedIds.has(capture.id)));
      setSelectedCaptureIds(new Set());
      selectionAnchorId.current = null;
      if (removedIndex >= 0) {
        setSelectedId(next?.id ?? null);
        if (detailId) back();
      }
      void refreshCounts(kindFilter);
      void refreshTagCounts();
      notifyCapturesChanged();
    } catch (deleteError) {
      setError(deleteError instanceof Error ? deleteError.message : "删除失败，请重试。");
    } finally {
      setMutating(false);
    }
  }

  /** 详情页删除：与批量同一条命令，删完回列表并落到原来的下一条。 */
  async function deleteCurrentCapture() {
    if (!selectedCapture || mutating) return;
    const deletedId = selectedCapture.id;
    const removedIndex = visibleCaptures.findIndex((capture) => capture.id === deletedId);
    const remaining = visibleCaptures.filter((capture) => capture.id !== deletedId);
    const next = removedIndex >= 0 ? nextAfterRemoval(remaining, removedIndex) : null;

    setMutating(true);
    setError(null);
    try {
      await deleteCaptures([deletedId]);
      setCaptures((current) => current.filter((capture) => capture.id !== deletedId));
      setSelectedCaptureIds((current) => {
        if (!current.has(deletedId)) return current;
        const remainingSelection = new Set(current);
        remainingSelection.delete(deletedId);
        return remainingSelection;
      });
      // 删掉的正是当前详情：后退一层回到列表，不要停在一条已经不存在的记录上。
      if (detailId) back();
      setSelectedId(next?.id ?? null);
      void refreshCounts(kindFilter);
      void refreshTagCounts();
      notifyCapturesChanged();
    } catch (deleteError) {
      setError(deleteError instanceof Error ? deleteError.message : "删除失败，请重试。");
    } finally {
      setMutating(false);
    }
  }

  function toggleCaptureSelection(id: string, extendRange: boolean) {
    const update = toggleCaptureSelectionState(
      selectedCaptureIds,
      id,
      visibleCaptures.map((capture) => capture.id),
      selectionAnchorId.current,
      extendRange,
    );
    setSelectedCaptureIds(update.selectedIds);
    selectionAnchorId.current = update.anchorId;
  }

  function toggleTagFilter(tagId: string) {
    const next = new Set(selectedTagIds);
    if (next.has(tagId)) next.delete(tagId);
    else next.add(tagId);
    setTagIds([...next]);
  }

  /** 概览与详情共用同一条标签写入路径，两边状态不会分叉。 */
  function toggleTag(tagId: string) {
    captureTags.toggle(tagId);
  }

  async function addTag(event: React.FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const name = newTagName.trim();
    if (!name) return;
    // 新建成功后标签区由 hook 回填，这里只负责清空输入。
    if (await captureTags.attachNew(name)) setNewTagName("");
  }

  async function openSelectedLink() {
    if (!selectedCapture?.url) return;
    try {
      if (isTauri()) await openUrl(selectedCapture.url);
      else window.open(selectedCapture.url, "_blank", "noopener,noreferrer");
    } catch {
      setError("打开链接失败，请复制 URL 后重试。");
    }
  }

  /** 重试抓取：命令返回时状态已变成 pending，后续结果由事件推回来。 */
  async function retrySelectedEnrich() {
    if (!selectedCapture || enrichBusy || !isTauri()) return;
    setEnrichBusy(true);
    setError(null);
    try {
      const updated = await retryCaptureEnrich(selectedCapture.id);
      setCaptures((current) =>
        current.map((capture) =>
          capture.id === updated.id ? { ...capture, ...updated } : capture,
        ),
      );
    } catch (enrichError) {
      setError(enrichError instanceof Error ? enrichError.message : "重新抓取失败，请重试。");
    } finally {
      setEnrichBusy(false);
    }
  }

  /** 登录墙站点：打开可见窗口让用户自己登录，关窗后后端自动重试一次。 */
  async function openSelectedLogin() {
    if (!selectedCapture || !isTauri()) return;
    setError(null);
    try {
      await openCaptureLogin(selectedCapture.id);
    } catch (loginError) {
      setError(loginError instanceof Error ? loginError.message : "打开登录窗口失败，请重试。");
    }
  }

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

  useToolbarSlot({ title: "随记", meta: `未归档 ${counts.active} / 共 ${counts.all}` });

  return (
    <div className="relative flex min-h-0 flex-1">
      {/* 详情是覆盖层：底层两栏留在原地，返回时滚动位置、筛选与分页进度都还在。 */}
      <div
        className="flex min-h-0 flex-1"
        inert={openCapture !== null}
        aria-hidden={openCapture !== null ? true : undefined}
      >
        <TagRail
          tags={tagCounts}
          totalCount={railTotal}
          selectedTagIds={tagIds}
          onTagIdsChange={setTagIds}
          onChanged={() => void loadFirstPage()}
        />

        <div className="flex min-h-0 min-w-0 flex-1 flex-col">
          <header className="px-5 pt-4 sm:px-7">
            <div className="flex flex-wrap items-center gap-3">
              <div className="flex min-w-0 flex-1 items-center justify-end gap-2 sm:max-w-md">
                <label className="relative min-w-0 flex-1">
                  <span className="sr-only">搜索标题、正文和来源</span>
                  <input
                    ref={searchRef}
                    className="h-8 w-full rounded-lg border border-input bg-transparent px-2.5 pr-16 text-sm outline-none transition placeholder:text-muted-foreground focus-visible:ring-3 focus-visible:ring-ring/50"
                    type="search"
                    value={query}
                    placeholder="搜索标题、正文和来源"
                    onChange={(event) => setQuery(event.target.value)}
                  />
                  <kbd className="pointer-events-none absolute top-1/2 right-2 -translate-y-1/2 rounded border border-border px-1.5 py-0.5 font-mono text-xs text-muted-foreground">
                    Ctrl K
                  </kbd>
                </label>
                <Button variant="ghost" size="sm" onClick={() => void loadFirstPage()}>
                  刷新
                </Button>
              </div>
            </div>

            <div className="mt-3">
              <Tabs
                items={archivedTabs}
                value={archivedFilter}
                onChange={(id) => setArchivedFilter(id as ArchivedFilter)}
                trailing={
                  <>
                    <select
                      className="h-7 rounded-md bg-transparent px-1.5 font-mono text-xs text-muted-foreground outline-none hover:text-foreground focus-visible:ring-3 focus-visible:ring-ring/50"
                      value={kindFilter}
                      onChange={(event) => setKindFilter(event.target.value as KindFilter)}
                    >
                      <option value="all">全部类型</option>
                      <option value="note">笔记</option>
                      <option value="link">链接</option>
                    </select>
                    <span aria-hidden className="h-4 w-px bg-border" />
                    <select
                      className="h-7 rounded-md bg-transparent px-1.5 font-mono text-xs text-muted-foreground outline-none hover:text-foreground focus-visible:ring-3 focus-visible:ring-ring/50"
                      value={sortOrder}
                      onChange={(event) => setSortOrder(event.target.value as CaptureSort)}
                    >
                      <option value="updated">最近更新</option>
                      <option value="created">最近创建</option>
                    </select>
                  </>
                }
              />
            </div>
            {tagCounts.length > 0 ? (
              <div className="mt-2 flex flex-wrap items-center gap-1.5 border-t border-border/70 pt-2 lg:hidden">
                <span className="mr-1 font-mono text-[11px] text-muted-foreground">标签</span>
                {visibleTagCounts(tagCounts, tagFiltersExpanded, selectedTagIds).map((tag) => {
                  const selected = selectedTagIds.has(tag.id);
                  return (
                    <Button
                      key={tag.id}
                      variant={selected ? "default" : "outline"}
                      size="sm"
                      aria-pressed={selected}
                      onClick={() => toggleTagFilter(tag.id)}
                    >
                      <span className="max-w-32 truncate">{tag.name}</span>
                      <span className="font-mono text-[10px] opacity-75">{tag.count}</span>
                    </Button>
                  );
                })}
                {tagCounts.length > 10 ? (
                  <Button
                    variant="ghost"
                    size="sm"
                    aria-expanded={tagFiltersExpanded}
                    onClick={() => setTagFiltersExpanded((expanded) => !expanded)}
                  >
                    {tagFiltersExpanded ? "收起" : "更多标签"}
                  </Button>
                ) : null}
                {selectedTagIds.size > 0 ? (
                  <Button variant="ghost" size="sm" onClick={() => setTagIds([])}>
                    清除
                  </Button>
                ) : null}
              </div>
            ) : null}
          </header>

          <div className="grid min-h-0 flex-1 lg:grid-cols-[minmax(16rem,0.9fr)_minmax(20rem,1.1fr)]">
            <section
              ref={captureListRef}
              className="min-h-72 overflow-y-auto border-b border-border lg:border-r lg:border-b-0"
              aria-label="随记列表"
              aria-busy={initialLoading}
            >
              {selectedCaptureIds.size > 0 ? (
                <div
                  className="sticky top-0 z-10 flex flex-wrap items-center gap-2 border-b border-border bg-background px-4 py-2"
                  role="toolbar"
                  aria-label="随记批量操作"
                >
                  <span className="mr-auto font-mono text-xs text-muted-foreground">
                    已选 {selectedCaptureIds.size} 条
                  </span>
                  <Button
                    variant="outline"
                    size="sm"
                    disabled={mutating}
                    onClick={() => void archiveSelected(true)}
                  >
                    归档
                  </Button>
                  <Button
                    variant="outline"
                    size="sm"
                    disabled={mutating}
                    onClick={() => void archiveSelected(false)}
                  >
                    取消归档
                  </Button>
                  <Button
                    variant="ghost"
                    size="sm"
                    disabled={mutating}
                    onClick={() => {
                      setSelectedCaptureIds(new Set());
                      selectionAnchorId.current = null;
                    }}
                  >
                    取消选择
                  </Button>
                  <Button
                    variant="destructive"
                    size="sm"
                    disabled={mutating}
                    onClick={() => void deleteSelected()}
                  >
                    {confirmingDelete ? `删除 ${selectedCaptureIds.size} 条？` : "删除"}
                  </Button>
                </div>
              ) : null}
              {initialLoading ? (
                <div className="divide-y divide-border" role="status" aria-label="正在加载">
                  {Array.from({ length: 6 }).map((_, index) => (
                    <div key={index} className="space-y-2 px-4 py-3" aria-hidden>
                      <div className="h-3.5 w-3/5 animate-pulse rounded bg-muted" />
                      <div className="h-3 w-4/5 animate-pulse rounded bg-muted/70" />
                    </div>
                  ))}
                </div>
              ) : null}
              {!initialLoading && error ? (
                <div className="m-4 callout callout-error px-4 py-3 text-sm text-destructive">
                  <p>{error}</p>
                  <button
                    className="mt-2 text-xs font-medium underline"
                    type="button"
                    onClick={() => void loadFirstPage()}
                  >
                    重新加载
                  </button>
                </div>
              ) : null}
              {!initialLoading && !error && visibleCaptures.length === 0 ? (
                <div className="px-4 py-10 text-center">
                  <p className="text-sm text-foreground">
                    {searching
                      ? "没有匹配的内容"
                      : tagIds.length > 0
                        ? "没有同时带这些标签的随记"
                        : archivedFilter === "archived"
                          ? "还没有归档的随记"
                          : "还没有随记"}
                  </p>
                  <p className="mt-1 text-sm text-muted-foreground">
                    {searching
                      ? "换一个关键词，或清除搜索条件。"
                      : tagIds.length > 0
                        ? "标签之间是「且」的关系，取消其中一个会放宽结果。"
                        : "按 Ctrl + Shift + Space 随记下链接或想法。"}
                  </p>
                  {!searching && tagIds.length > 0 ? (
                    <Button
                      variant="ghost"
                      size="sm"
                      className="mt-3"
                      onClick={() => setTagIds([])}
                    >
                      清除标签筛选
                    </Button>
                  ) : null}
                </div>
              ) : null}

              {/* 换分组时整批行淡入；key 只含筛选条件，翻页与搜索不受影响。 */}
              <div
                key={`${archivedFilter}|${kindFilter}|${sortOrder}`}
                className="divide-y divide-border animate-content-in"
              >
                {visibleCaptures.map((capture) => {
                  const enrichHint = describeEnrichState(capture);
                  const selected = selectedCaptureIds.has(capture.id);
                  const tagPreview = captureTagPreview(capture.tags);
                  return (
                    <div key={capture.id} className="relative">
                      <input
                        className="absolute top-4 left-4 z-10 size-4 accent-primary"
                        type="checkbox"
                        checked={selected}
                        aria-label={`选择：${getCaptureLabel(capture)}`}
                        onChange={(event) => {
                          // React 用 click 触发 checkbox 的 onChange，原生事件带修饰键。
                          const nativeEvent = event.nativeEvent as MouseEvent;
                          toggleCaptureSelection(capture.id, Boolean(nativeEvent.shiftKey));
                        }}
                      />
                      <ListItem
                        active={capture.id === selectedId}
                        flush
                        className={cn("pr-4 py-3 pl-10", selected && "bg-accent/30")}
                        aria-current={capture.id === selectedId ? "true" : undefined}
                        onClick={() => setSelectedId(capture.id)}
                      >
                        <ListItemTitle>{getCaptureLabel(capture)}</ListItemTitle>
                        <p className="line-clamp-1 text-sm text-muted-foreground">
                          {describeCapture(capture)}
                        </p>
                        {tagPreview.visible.length > 0 ? (
                          <div className="flex min-w-0 flex-wrap gap-1" aria-label="标签">
                            {tagPreview.visible.map((tag) => (
                              <span
                                key={tag.id}
                                className="max-w-32 truncate rounded-md bg-muted px-1.5 py-0.5 text-[11px] leading-4 text-muted-foreground"
                              >
                                {tag.name}
                              </span>
                            ))}
                            {tagPreview.overflow > 0 ? (
                              <span className="rounded-md bg-muted px-1.5 py-0.5 font-mono text-[11px] leading-4 text-muted-foreground">
                                +{tagPreview.overflow}
                              </span>
                            ) : null}
                          </div>
                        ) : null}
                        <ListItemMeta>
                          <span>{kindLabels[capture.kind]}</span>
                          {enrichHint ? (
                            <Badge tone={enrichHint.tone}>{enrichHint.text}</Badge>
                          ) : null}
                          {capture.archivedAt ? <span>已归档</span> : null}
                          <time className="ml-auto" dateTime={capture.updatedAt}>
                            {formatDate(capture.updatedAt)}
                          </time>
                        </ListItemMeta>
                      </ListItem>
                    </div>
                  );
                })}
              </div>

              {!initialLoading && !error ? (
                <div ref={sentinelRef} className="flex justify-center px-4 py-4">
                  {searching ? (
                    <span className="font-mono text-xs text-muted-foreground">
                      搜索结果最多 {SEARCH_LIMIT} 条
                    </span>
                  ) : loadingMore ? (
                    <span className="font-mono text-xs text-muted-foreground">正在加载更多…</span>
                  ) : hasMore ? (
                    <Button variant="outline" size="sm" onClick={() => void loadMore()}>
                      加载更多
                    </Button>
                  ) : visibleCaptures.length > 0 ? (
                    <span className="font-mono text-xs text-muted-foreground">已显示全部</span>
                  ) : null}
                </div>
              ) : null}
            </section>

            <CapturePane
              capture={selectedCapture}
              onOpenLink={() => void openSelectedLink()}
              onOpenDetail={() => {
                if (selectedCapture) push({ kind: "capture", captureId: selectedCapture.id });
              }}
              tagEditor={{
                tags: tagCounts,
                saving: captureTags.saving,
                onToggle: toggleTag,
                onCreate: captureTags.attachNew,
              }}
            />
          </div>
        </div>
      </div>

      {openCapture ? (
        <div className="absolute inset-0 z-10 flex flex-col bg-background animate-layer-in">
          <CaptureDetailPage
            key={openCapture.id}
            capture={openCapture}
            tags={tags}
            selectedTags={captureTags.tags}
            tagSaving={captureTags.saving}
            mutating={mutating}
            enrichBusy={enrichBusy}
            newTagName={newTagName}
            error={error}
            onNewTagNameChange={setNewTagName}
            onOpenLink={() => void openSelectedLink()}
            onToggleArchived={() => void toggleArchived()}
            onDelete={() => void deleteCurrentCapture()}
            onToggleTag={(tagId) => void toggleTag(tagId)}
            onAddTag={addTag}
            onRetryEnrich={() => void retrySelectedEnrich()}
            onOpenLogin={() => void openSelectedLogin()}
            onSaved={(updated: Capture) => {
              // updated 是完整 Capture（带正文），列表行只挑摘要字段，别把全文带进来。
              setCaptures((current) =>
                current.map((row) =>
                  row.id === updated.id
                    ? {
                        ...row,
                        kind: updated.kind,
                        source: updated.source,
                        url: updated.url,
                        title: updated.title,
                        summary: updated.summary,
                        note: updated.note,
                        labelSource: updated.labelSource,
                        enrichState: updated.enrichState,
                        archivedAt: updated.archivedAt,
                        createdAt: updated.createdAt,
                        updatedAt: updated.updatedAt,
                      }
                    : row,
                ),
              );
              setError(null);
              notifyCapturesChanged();
            }}
          />
        </div>
      ) : null}
    </div>
  );
}

export default CapturesPage;
