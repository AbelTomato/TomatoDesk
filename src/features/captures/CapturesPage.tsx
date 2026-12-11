import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { isTauri } from "@tauri-apps/api/core";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { openUrl } from "@tauri-apps/plugin-opener";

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
  type CaptureSort,
  type CaptureSummary,
  type Tag,
  type TagWithCount,
} from "../../lib/api";
import { useNavigation } from "../../app/useNavigation";
import { useToolbarSlot } from "../../app/useToolbar";
import { notifyCapturesChanged } from "../../lib/events";
import { nextAfterRemoval } from "../../lib/selection";
import CaptureDetailPage from "./CaptureDetailPage";
import CaptureList from "./CaptureList";
import CapturePane from "./CapturePane";
import CapturesFilterBar from "./CapturesFilterBar";
import TagRail from "./TagRail";
import { useCaptureTags } from "./useCaptureTags";
import {
  CAPTURE_PAGE_SIZE,
  CAPTURE_SEARCH_LIMIT,
  selectLoadedCaptures,
  sortTagCounts,
  toggleCaptureSelection as toggleCaptureSelectionState,
  type ArchivedFilter,
  type KindFilter,
} from "./shared";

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
          <CapturesFilterBar
            query={query}
            onQueryChange={setQuery}
            searchRef={searchRef}
            onRefresh={() => void loadFirstPage()}
            archivedTabs={archivedTabs}
            archivedFilter={archivedFilter}
            onArchivedChange={setArchivedFilter}
            kindFilter={kindFilter}
            onKindChange={setKindFilter}
            sortOrder={sortOrder}
            onSortChange={setSortOrder}
            tagCounts={tagCounts}
            selectedTagIds={selectedTagIds}
            tagFiltersExpanded={tagFiltersExpanded}
            onToggleTagFiltersExpanded={() => setTagFiltersExpanded((expanded) => !expanded)}
            onToggleTagFilter={toggleTagFilter}
            onClearTagFilters={() => setTagIds([])}
          />

          <div className="grid min-h-0 flex-1 lg:grid-cols-[minmax(16rem,0.9fr)_minmax(20rem,1.1fr)]">
            <CaptureList
              listRef={captureListRef}
              sentinelRef={sentinelRef}
              initialLoading={initialLoading}
              loadingMore={loadingMore}
              hasMore={hasMore}
              error={error}
              searching={searching}
              tagIds={tagIds}
              archivedFilter={archivedFilter}
              kindFilter={kindFilter}
              sortOrder={sortOrder}
              visibleCaptures={visibleCaptures}
              selectedId={selectedId}
              selectedCaptureIds={selectedCaptureIds}
              mutating={mutating}
              confirmingDelete={confirmingDelete}
              onSelect={setSelectedId}
              onToggleSelection={toggleCaptureSelection}
              onArchiveSelected={(archived) => void archiveSelected(archived)}
              onClearSelection={() => {
                setSelectedCaptureIds(new Set());
                selectionAnchorId.current = null;
              }}
              onDeleteSelected={() => void deleteSelected()}
              onReload={() => void loadFirstPage()}
              onLoadMore={() => void loadMore()}
              onClearTagFilters={() => setTagIds([])}
            />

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
