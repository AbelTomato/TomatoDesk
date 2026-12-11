import { useEffect, useRef, useState } from "react";

import { Button, ConfirmDialog } from "../../components/ui";
import { previewMode, type InboxTab } from "../../lib/api";
import { useToolbarSlot } from "../../app/useToolbar";
import { formatRelative } from "../../lib/format";
import { nextAfterRemoval } from "../../lib/selection";
import BulkActionBar from "./BulkActionBar";
import InboxList from "./InboxList";
import InboxMessageDetail from "./InboxMessageDetail";
import InboxSourceRail from "./InboxSourceRail";
import InboxToolbar from "./InboxToolbar";
import { actionDoneLabels, actionLabels, inboxTabOrder, latestSyncedAt, tabLabels } from "./shared";
import { useInboxActions } from "./useInboxActions";
import { useInboxData } from "./useInboxData";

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
  const [selectedId, setSelectedId] = useState<string | null>(null);
  // 带消息 id 进来时先看「全部」，否则已处理的消息不在待处理列表里。
  const [filter, setFilter] = useState<InboxTab>(initialMessageId ? "all" : "pending");
  const [unreadOnly, setUnreadOnly] = useState(false);
  const [category, setCategory] = useState("all");
  const [sourceId, setSourceId] = useState<string | null>(null);
  const appliedInitial = useRef(false);
  /** 选中项消失前的位置：忽略或删除后落到原位置的下一条，而不是弹回列表顶部。 */
  const lastSelection = useRef<{ index: number }>({ index: 0 });

  const data = useInboxData({ filter, unreadOnly, category, sourceId });
  const { messages, sources, counts, loading, loadingMore, hasMore, scopeTotal, error, notice } =
    data;
  const selectedMessage = messages.find((message) => message.id === selectedId) ?? null;
  const selectedSource = selectedMessage
    ? (sources.find((source) => source.id === selectedMessage.sourceId) ?? null)
    : null;

  const actions = useInboxActions({
    data,
    selectedMessage,
    onSelect: setSelectedId,
    onOpenThread,
    unreadOnly,
  });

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

  // 换筛选或切 Tab 时退出选择态：否则「选择全部」会带着上一屏的条数去执行。
  const { resetSelection } = actions;
  useEffect(() => {
    resetSelection();
  }, [resetSelection, category, filter, sourceId, unreadOnly]);

  // 同步时间取所有启用来源里最新的一次，GitHub 与多个邮箱账户共用同一个位置。
  const lastSyncedAt = latestSyncedAt(sources);

  useToolbarSlot({
    title: "收件箱",
    meta: lastSyncedAt ? `${formatRelative(lastSyncedAt)}同步` : null,
  });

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
        selecting={actions.selecting}
        canSelect={messages.length > 0}
        onToggleSelecting={actions.toggleSelecting}
        onRefresh={() => void data.load()}
        devAction={
          import.meta.env.DEV && !previewMode ? (
            <Button
              variant="ghost"
              size="sm"
              disabled={actions.ingesting}
              onClick={() => void actions.ingestSample()}
            >
              {actions.ingesting ? "写入中…" : "造一条示例消息"}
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
            onClick={() => void data.load()}
          >
            重新加载
          </button>
        </div>
      ) : null}
      {actions.undo ? (
        <div className="flex flex-wrap items-center justify-between gap-3 callout callout-success border-b border-border px-5 py-2.5 text-sm text-success sm:px-7">
          <p>
            {actionDoneLabels[actions.undo.action]} {actions.undo.ids.length} 条
          </p>
          <div className="flex items-center gap-3">
            <button
              className="text-xs font-medium underline"
              type="button"
              disabled={actions.bulkBusy}
              onClick={() => void actions.undoLast()}
            >
              撤销
            </button>
            <button
              className="text-xs font-medium underline"
              type="button"
              onClick={actions.dismissUndo}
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
              onClick={() => data.setNotice(null)}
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
          readBack={data.readBack}
        />

        <InboxList
          messages={messages}
          selectedId={selectedId}
          filter={filter}
          unreadOnly={unreadOnly}
          selecting={actions.selecting}
          selection={actions.selection}
          loading={loading}
          loadingMore={loadingMore}
          hasMore={hasMore}
          error={error}
          onSelectMessage={(message) => void actions.selectMessage(message)}
          onToggleSelection={actions.toggleSelection}
          onSelectVisible={actions.selectAllVisible}
          onClearSelection={actions.clearSelection}
          onLoadMore={() => void data.loadMore()}
        />

        <InboxMessageDetail
          message={selectedMessage}
          source={selectedSource}
          mutating={actions.mutating || actions.bulkBusy}
          onToggleRead={() => void actions.toggleRead()}
          onDismiss={() => void actions.dismiss()}
          onConvert={() => void actions.convert()}
          onUndo={() => void actions.undoSelected()}
          onOpenLink={() => void actions.openSelectedLink()}
          onOpenLocal={
            selectedMessage?.relatedKind === "github_thread" && selectedMessage.relatedId
              ? () => void actions.openRelated()
              : null
          }
        />
      </div>

      {actions.selecting ? (
        <BulkActionBar
          selection={actions.selection}
          hasMore={hasMore}
          scopeTotal={scopeTotal}
          busy={actions.bulkBusy}
          onSelectScope={actions.selectAllInScope}
          onAction={actions.handleBulkAction}
          onClear={actions.exitSelecting}
        />
      ) : null}

      {actions.confirm ? (
        <ConfirmDialog
          title={
            actions.confirm.kind === "stale"
              ? "条数变了"
              : `转为待办 ${actions.confirm.ids.length} 条`
          }
          description={
            actions.confirm.kind === "stale"
              ? `现在是 ${actions.confirm.expected} 条，仍要${actionLabels[actions.confirm.action]}吗？`
              : "会按消息标题新建待办。撤销只解除关联，待办会留下。"
          }
          details={
            actions.confirm.kind === "task"
              ? actions.confirm.ids
                  .slice(0, 5)
                  .map((id) => messages.find((message) => message.id === id)?.title ?? id)
              : undefined
          }
          confirmLabel={actions.confirm.kind === "stale" ? "仍要处理" : "转为待办"}
          busy={actions.bulkBusy}
          onCancel={actions.cancelConfirm}
          onConfirm={actions.confirmPending}
        >
          {actions.confirm.kind === "task" && actions.confirm.ids.length > 5 ? (
            <p className="mt-2 font-mono text-xs text-muted-foreground">
              还有 {actions.confirm.ids.length - 5} 条未列出
            </p>
          ) : null}
        </ConfirmDialog>
      ) : null}
    </div>
  );
}

export default InboxPage;
