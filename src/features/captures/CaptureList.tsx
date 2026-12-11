import { Badge, Button, ListItem, ListItemMeta, ListItemTitle } from "../../components/ui";
import { cn } from "../../components/ui/cn";
import type { CaptureSort, CaptureSummary } from "../../lib/api";
import { formatDate } from "../../lib/format";
import {
  CAPTURE_SEARCH_LIMIT,
  captureTagPreview,
  describeCapture,
  describeEnrichState,
  getCaptureLabel,
  kindLabels,
  type ArchivedFilter,
  type KindFilter,
} from "./shared";

export interface CaptureListProps {
  listRef: React.RefObject<HTMLElement | null>;
  sentinelRef: React.RefObject<HTMLDivElement | null>;
  initialLoading: boolean;
  loadingMore: boolean;
  hasMore: boolean;
  error: string | null;
  searching: boolean;
  tagIds: string[];
  archivedFilter: ArchivedFilter;
  kindFilter: KindFilter;
  sortOrder: CaptureSort;
  visibleCaptures: CaptureSummary[];
  selectedId: string | null;
  selectedCaptureIds: ReadonlySet<string>;
  mutating: boolean;
  confirmingDelete: boolean;
  onSelect: (id: string) => void;
  onToggleSelection: (id: string, extendRange: boolean) => void;
  onArchiveSelected: (archived: boolean) => void;
  onClearSelection: () => void;
  onDeleteSelected: () => void;
  onReload: () => void;
  onLoadMore: () => void;
  onClearTagFilters: () => void;
}

/**
 * 随记列表：批量条、骨架、错误、空态、行与翻页哨兵。
 *
 * 全部受控——选择态与筛选值都由页面持有，这里只负责渲染与回调。
 */
function CaptureList({
  listRef,
  sentinelRef,
  initialLoading,
  loadingMore,
  hasMore,
  error,
  searching,
  tagIds,
  archivedFilter,
  kindFilter,
  sortOrder,
  visibleCaptures,
  selectedId,
  selectedCaptureIds,
  mutating,
  confirmingDelete,
  onSelect,
  onToggleSelection,
  onArchiveSelected,
  onClearSelection,
  onDeleteSelected,
  onReload,
  onLoadMore,
  onClearTagFilters,
}: CaptureListProps) {
  return (
    <section
      ref={listRef}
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
            onClick={() => onArchiveSelected(true)}
          >
            归档
          </Button>
          <Button
            variant="outline"
            size="sm"
            disabled={mutating}
            onClick={() => onArchiveSelected(false)}
          >
            取消归档
          </Button>
          <Button variant="ghost" size="sm" disabled={mutating} onClick={onClearSelection}>
            取消选择
          </Button>
          <Button variant="destructive" size="sm" disabled={mutating} onClick={onDeleteSelected}>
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
          <button className="mt-2 text-xs font-medium underline" type="button" onClick={onReload}>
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
            <Button variant="ghost" size="sm" className="mt-3" onClick={onClearTagFilters}>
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
                  onToggleSelection(capture.id, Boolean(nativeEvent.shiftKey));
                }}
              />
              <ListItem
                active={capture.id === selectedId}
                flush
                className={cn("pr-4 py-3 pl-10", selected && "bg-accent/30")}
                aria-current={capture.id === selectedId ? "true" : undefined}
                onClick={() => onSelect(capture.id)}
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
                  {enrichHint ? <Badge tone={enrichHint.tone}>{enrichHint.text}</Badge> : null}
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
              搜索结果最多 {CAPTURE_SEARCH_LIMIT} 条
            </span>
          ) : loadingMore ? (
            <span className="font-mono text-xs text-muted-foreground">正在加载更多…</span>
          ) : hasMore ? (
            <Button variant="outline" size="sm" onClick={onLoadMore}>
              加载更多
            </Button>
          ) : visibleCaptures.length > 0 ? (
            <span className="font-mono text-xs text-muted-foreground">已显示全部</span>
          ) : null}
        </div>
      ) : null}
    </section>
  );
}

export default CaptureList;
