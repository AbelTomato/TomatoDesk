import type { ReactNode } from "react";

import { Button, Tabs, type TabItem } from "../../components/ui";
import type { InboxSource, InboxTab } from "../../lib/api";
import { categoryOptions } from "./shared";

interface InboxToolbarProps {
  tabs: TabItem[];
  filter: InboxTab;
  onFilterChange: (tab: InboxTab) => void;
  unreadOnly: boolean;
  onToggleUnread: () => void;
  category: string;
  onCategoryChange: (category: string) => void;
  sources: InboxSource[];
  sourceId: string | null;
  onSourceChange: (sourceId: string | null) => void;
  selecting: boolean;
  /** 列表为空时「选择」没有意义，置灰。 */
  canSelect: boolean;
  onToggleSelecting: () => void;
  onRefresh: () => void;
  /**
   * 开发构建专用按钮，由调用方构造。
   *
   * 这里收 `ReactNode` 而不是 `canIngest: boolean` + 回调，是为了让
   * `import.meta.env.DEV` 留在调用方：写成布尔 prop 的话，构建期折叠发生在另一个
   * 模块里，整段开发按钮连同样例数据会被打进生产包。
   */
  devAction?: ReactNode;
}

/** 收件箱页头：动作行 + Tab 行，筛选状态全部由调用方持有。 */
export default function InboxToolbar({
  tabs,
  filter,
  onFilterChange,
  unreadOnly,
  onToggleUnread,
  category,
  onCategoryChange,
  sources,
  sourceId,
  onSourceChange,
  selecting,
  canSelect,
  onToggleSelecting,
  onRefresh,
  devAction,
}: InboxToolbarProps) {
  return (
    <header className="px-5 pt-4 sm:px-7">
      <div className="flex flex-wrap items-center justify-end gap-2">
        {devAction ?? null}
        <Button
          variant="ghost"
          size="sm"
          disabled={!canSelect}
          aria-pressed={selecting}
          onClick={onToggleSelecting}
        >
          {selecting ? "退出选择" : "选择"}
        </Button>
        <Button variant="ghost" size="sm" onClick={onRefresh}>
          刷新
        </Button>
      </div>

      <div className="mt-3">
        <Tabs
          items={tabs}
          value={filter}
          onChange={(id) => onFilterChange(id as InboxTab)}
          trailing={
            <>
              <button
                type="button"
                aria-pressed={unreadOnly}
                className={
                  unreadOnly
                    ? "h-7 rounded-md border border-input bg-input/20 px-2 font-mono text-xs text-foreground"
                    : "h-7 rounded-md border border-transparent px-2 font-mono text-xs text-muted-foreground hover:text-foreground"
                }
                onClick={onToggleUnread}
              >
                只看未读
              </button>
              <select
                className="h-7 rounded-md bg-transparent px-1.5 font-mono text-xs text-muted-foreground outline-none hover:text-foreground focus-visible:ring-3 focus-visible:ring-ring/50"
                value={category}
                onChange={(event) => onCategoryChange(event.target.value)}
              >
                <option value="all">全部类型</option>
                {categoryOptions.map((option) => (
                  <option key={option.value} value={option.value}>
                    {option.label}
                  </option>
                ))}
              </select>
              <select
                className="h-7 rounded-md bg-transparent px-1.5 font-mono text-xs text-muted-foreground outline-none hover:text-foreground focus-visible:ring-3 focus-visible:ring-ring/50 lg:hidden"
                value={sourceId ?? "all"}
                onChange={(event) =>
                  onSourceChange(event.target.value === "all" ? null : event.target.value)
                }
              >
                <option value="all">全部来源</option>
                {sources.map((source) => (
                  <option key={source.id} value={source.id}>
                    {source.name}
                  </option>
                ))}
              </select>
            </>
          }
        />
      </div>
    </header>
  );
}
