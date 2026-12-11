import { Button, Tabs } from "../../components/ui";
import type { CaptureSort, TagWithCount } from "../../lib/api";
import { visibleTagCounts, type ArchivedFilter, type KindFilter } from "./shared";

export interface CapturesFilterBarProps {
  query: string;
  onQueryChange: (value: string) => void;
  searchRef: React.RefObject<HTMLInputElement | null>;
  onRefresh: () => void;
  archivedTabs: Array<{ id: string; label: string; count: number }>;
  archivedFilter: ArchivedFilter;
  onArchivedChange: (value: ArchivedFilter) => void;
  kindFilter: KindFilter;
  onKindChange: (value: KindFilter) => void;
  sortOrder: CaptureSort;
  onSortChange: (value: CaptureSort) => void;
  tagCounts: TagWithCount[];
  selectedTagIds: ReadonlySet<string>;
  tagFiltersExpanded: boolean;
  onToggleTagFiltersExpanded: () => void;
  onToggleTagFilter: (tagId: string) => void;
  onClearTagFilters: () => void;
}

/** 随记的筛选条：搜索、归档分组、类型与排序，窄屏下多一条标签筛选。 */
function CapturesFilterBar({
  query,
  onQueryChange,
  searchRef,
  onRefresh,
  archivedTabs,
  archivedFilter,
  onArchivedChange,
  kindFilter,
  onKindChange,
  sortOrder,
  onSortChange,
  tagCounts,
  selectedTagIds,
  tagFiltersExpanded,
  onToggleTagFiltersExpanded,
  onToggleTagFilter,
  onClearTagFilters,
}: CapturesFilterBarProps) {
  return (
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
              onChange={(event) => onQueryChange(event.target.value)}
            />
            <kbd className="pointer-events-none absolute top-1/2 right-2 -translate-y-1/2 rounded border border-border px-1.5 py-0.5 font-mono text-xs text-muted-foreground">
              Ctrl K
            </kbd>
          </label>
          <Button variant="ghost" size="sm" onClick={onRefresh}>
            刷新
          </Button>
        </div>
      </div>

      <div className="mt-3">
        <Tabs
          items={archivedTabs}
          value={archivedFilter}
          onChange={(id) => onArchivedChange(id as ArchivedFilter)}
          trailing={
            <>
              <select
                className="h-7 rounded-md bg-transparent px-1.5 font-mono text-xs text-muted-foreground outline-none hover:text-foreground focus-visible:ring-3 focus-visible:ring-ring/50"
                value={kindFilter}
                onChange={(event) => onKindChange(event.target.value as KindFilter)}
              >
                <option value="all">全部类型</option>
                <option value="note">笔记</option>
                <option value="link">链接</option>
              </select>
              <span aria-hidden className="h-4 w-px bg-border" />
              <select
                className="h-7 rounded-md bg-transparent px-1.5 font-mono text-xs text-muted-foreground outline-none hover:text-foreground focus-visible:ring-3 focus-visible:ring-ring/50"
                value={sortOrder}
                onChange={(event) => onSortChange(event.target.value as CaptureSort)}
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
                onClick={() => onToggleTagFilter(tag.id)}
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
              onClick={onToggleTagFiltersExpanded}
            >
              {tagFiltersExpanded ? "收起" : "更多标签"}
            </Button>
          ) : null}
          {selectedTagIds.size > 0 ? (
            <Button variant="ghost" size="sm" onClick={onClearTagFilters}>
              清除
            </Button>
          ) : null}
        </div>
      ) : null}
    </header>
  );
}

export default CapturesFilterBar;
