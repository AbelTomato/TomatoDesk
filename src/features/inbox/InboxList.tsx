import { Badge, Button, ListItem, ListItemMeta, ListItemTitle } from "../../components/ui";
import type { InboxMessage, InboxTab } from "../../lib/api";
import { formatRelative } from "../../lib/format";
import { isSelected, summary as describeSelection, type InboxSelection } from "./inboxSelection";
import { describeCategory, emptyHints, triageLabels } from "./shared";

interface InboxListProps {
  messages: InboxMessage[];
  selectedId: string | null;
  filter: InboxTab;
  unreadOnly: boolean;
  selecting: boolean;
  selection: InboxSelection;
  loading: boolean;
  loadingMore: boolean;
  hasMore: boolean;
  /** 加载失败时不给空态和「已显示全部」，否则会看起来像没数据。 */
  error: string | null;
  onSelectMessage: (message: InboxMessage) => void;
  onToggleSelection: (messageId: string) => void;
  onSelectVisible: () => void;
  onClearSelection: () => void;
  onLoadMore: () => void;
}

/** 中间列：消息流。选择态只影响点击行为与行前标记，不改变数据。 */
export default function InboxList({
  messages,
  selectedId,
  filter,
  unreadOnly,
  selecting,
  selection,
  loading,
  loadingMore,
  hasMore,
  error,
  onSelectMessage,
  onToggleSelection,
  onSelectVisible,
  onClearSelection,
  onLoadMore,
}: InboxListProps) {
  const empty = unreadOnly
    ? {
        title: "没有未读消息",
        hint: "取消「只看未读」可以看到当前筛选下的全部消息。",
      }
    : emptyHints[filter];

  return (
    <section
      className={
        selecting
          ? "min-h-72 overflow-y-auto border-b border-border pb-20 lg:border-r lg:border-b-0"
          : "min-h-72 overflow-y-auto border-b border-border lg:border-r lg:border-b-0"
      }
      aria-label="消息列表"
      aria-busy={loading}
    >
      {selecting ? (
        <div className="flex items-center justify-between gap-3 border-b border-border px-4 py-2">
          <span className="font-mono text-xs text-muted-foreground">
            {describeSelection(selection)}
          </span>
          <div className="flex items-center gap-3">
            <button
              className="text-xs font-medium text-muted-foreground underline hover:text-foreground"
              type="button"
              onClick={onSelectVisible}
            >
              全选本页
            </button>
            <button
              className="text-xs font-medium text-muted-foreground underline hover:text-foreground"
              type="button"
              onClick={onClearSelection}
            >
              清空
            </button>
          </div>
        </div>
      ) : null}

      {loading ? (
        <div className="divide-y divide-border" role="status" aria-label="正在加载">
          {Array.from({ length: 6 }).map((_, index) => (
            <div key={index} className="space-y-2 px-4 py-3" aria-hidden>
              <div className="h-3.5 w-4/5 animate-pulse rounded bg-muted" />
              <div className="h-3 w-2/3 animate-pulse rounded bg-muted/70" />
            </div>
          ))}
        </div>
      ) : null}

      {!loading && !error && messages.length === 0 ? (
        <div className="px-4 py-10 text-center">
          <p className="text-sm text-foreground">{empty.title}</p>
          <p className="mt-1 text-sm leading-6 text-muted-foreground">{empty.hint}</p>
        </div>
      ) : null}

      <div key={filter} className="divide-y divide-border animate-content-in">
        {messages.map((message) => (
          <ListItem
            key={message.id}
            active={message.id === selectedId}
            flush
            className="px-4 py-3"
            aria-current={message.id === selectedId ? "true" : undefined}
            onClick={() => (selecting ? onToggleSelection(message.id) : onSelectMessage(message))}
          >
            <span className="flex items-start gap-2">
              {selecting ? (
                <SelectionMark selected={isSelected(selection, message.id)} />
              ) : message.readAt ? null : (
                <span aria-hidden className="mt-1.5 size-1.5 shrink-0 rounded-full bg-link" />
              )}
              <ListItemTitle clamp={2}>{message.title}</ListItemTitle>
            </span>
            {message.summary ? (
              <p className="line-clamp-1 text-sm text-muted-foreground">{message.summary}</p>
            ) : null}
            <ListItemMeta>
              <span>{describeCategory(message.category)}</span>
              {message.actor ? <span>{message.actor}</span> : null}
              {message.triageOutcome && filter === "all" ? (
                <>
                  <Badge tone="neutral">{triageLabels[message.triageOutcome]}</Badge>
                  {/* 规则处理的消息要能看出来，不然会像凭空消失。 */}
                  {message.triageBy === "rule" ? <Badge tone="outline">规则</Badge> : null}
                </>
              ) : null}
              <time className="ml-auto" dateTime={message.occurredAt}>
                {formatRelative(message.occurredAt)}
              </time>
            </ListItemMeta>
          </ListItem>
        ))}
      </div>

      {!loading && !error ? (
        <div className="flex justify-center px-4 py-4">
          {loadingMore ? (
            <span className="font-mono text-xs text-muted-foreground">正在加载更多…</span>
          ) : hasMore ? (
            <Button variant="outline" size="sm" onClick={onLoadMore}>
              加载更多
            </Button>
          ) : messages.length > 0 ? (
            <span className="font-mono text-xs text-muted-foreground">已显示全部</span>
          ) : null}
        </div>
      ) : null}
    </section>
  );
}

/** 选择态的勾选框：填充表示已选，不用字符，避免字号进到 10px 以下。 */
function SelectionMark({ selected }: { selected: boolean }) {
  return (
    <span
      aria-hidden
      className={
        selected
          ? "mt-1 size-3.5 shrink-0 rounded-sm border border-link bg-link"
          : "mt-1 size-3.5 shrink-0 rounded-sm border border-input"
      }
    />
  );
}
