import { useCallback, useEffect, useRef, useState } from "react";

import {
  Button,
  ListItem,
  ListItemMeta,
  ListItemTitle,
  StateMark,
  cn,
} from "../../../components/ui";
import {
  getThread,
  listRepoThreads,
  type ThreadDetail,
  type ThreadKind,
  type ThreadRelationship,
  type ThreadSummary,
} from "../../../lib/api";
import { formatDate, formatRelative } from "../../../lib/format";
import { openExternal } from "../../../lib/openExternal";
import { relationLabel, stateLabels, stateTones, threadHeadline } from "../threadMeta";
import { PAGE_SIZE } from "./shared";

/** 概览面板只放摘要：优先用同步时生成的 summary，缺失时从正文压平后截一段。 */
function overviewText(thread: ThreadDetail): string | null {
  const summary = thread.summary?.trim();
  if (summary) return summary;
  const body = thread.body?.replace(/\s+/g, " ").trim();
  if (!body) return null;
  const chars = Array.from(body);
  return chars.length > 200 ? `${chars.slice(0, 200).join("")}…` : body;
}

function ThreadsTab({
  repoId,
  kind,
  relationship,
  leading,
  defaultState = "open",
  onOpenThread,
}: {
  repoId: string;
  kind: ThreadKind;
  relationship?: ThreadRelationship;
  /** 与状态筛选同排的附加筛选（评审范围），用竖线分隔。 */
  leading?: React.ReactNode;
  defaultState?: "open" | "all";
  onOpenThread: (id: string) => void;
}) {
  const [stateFilter, setStateFilter] = useState<"open" | "all">(defaultState);
  const [threads, setThreads] = useState<ThreadSummary[]>([]);
  const [cursor, setCursor] = useState<string | null>(null);
  const [hasMore, setHasMore] = useState(false);
  const [loading, setLoading] = useState(true);
  const [loadingMore, setLoadingMore] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [detail, setDetail] = useState<ThreadDetail | null>(null);
  const [detailLoading, setDetailLoading] = useState(false);
  const requestId = useRef(0);

  const loadFirstPage = useCallback(async () => {
    const current = ++requestId.current;
    setLoading(true);
    setError(null);
    try {
      const page = await listRepoThreads({
        repoId,
        kind,
        relationship: relationship ?? null,
        state: stateFilter === "open" ? "open" : null,
        limit: PAGE_SIZE,
      });
      if (current !== requestId.current) return;
      setThreads(page.threads);
      setCursor(page.nextCursor);
      setHasMore(page.hasMore);
    } catch (loadError) {
      if (current !== requestId.current) return;
      setThreads([]);
      setCursor(null);
      setHasMore(false);
      setError(loadError instanceof Error ? loadError.message : "加载列表失败，请重试。");
    } finally {
      if (current === requestId.current) setLoading(false);
    }
  }, [kind, relationship, repoId, stateFilter]);

  useEffect(() => {
    void loadFirstPage();
  }, [loadFirstPage]);

  useEffect(() => {
    if (threads.length === 0) {
      setSelectedId(null);
      return;
    }
    if (!threads.some((thread) => thread.id === selectedId)) setSelectedId(threads[0].id);
  }, [selectedId, threads]);

  useEffect(() => {
    if (!selectedId) {
      setDetail(null);
      return;
    }
    let disposed = false;
    setDetailLoading(true);
    void getThread(selectedId)
      .then((value) => {
        if (!disposed) setDetail(value);
      })
      .catch(() => {
        if (!disposed) setDetail(null);
      })
      .finally(() => {
        if (!disposed) setDetailLoading(false);
      });
    return () => {
      disposed = true;
    };
  }, [selectedId]);

  async function loadMore() {
    if (!hasMore || loadingMore || !cursor) return;
    const current = requestId.current;
    setLoadingMore(true);
    try {
      const page = await listRepoThreads({
        repoId,
        kind,
        relationship: relationship ?? null,
        state: stateFilter === "open" ? "open" : null,
        cursor,
        limit: PAGE_SIZE,
      });
      if (current !== requestId.current) return;
      setThreads((existing) => {
        const seen = new Set(existing.map((thread) => thread.id));
        return [...existing, ...page.threads.filter((thread) => !seen.has(thread.id))];
      });
      setCursor(page.nextCursor);
      setHasMore(page.hasMore);
    } catch (loadError) {
      setError(loadError instanceof Error ? loadError.message : "加载更多失败，请重试。");
    } finally {
      setLoadingMore(false);
    }
  }

  return (
    <div className="flex min-h-0 flex-1 flex-col">
      <div className="flex items-center justify-between gap-3 border-b border-border px-5 py-1.5 sm:px-7">
        <div className="flex items-center gap-1">
          {leading}
          {leading ? <span aria-hidden className="mx-1.5 h-3 w-px bg-border" /> : null}
          {(["open", "all"] as const).map((value) => (
            <button
              key={value}
              className={cn(
                "h-7 rounded-md px-2 font-mono text-xs transition-colors",
                stateFilter === value ? "text-link" : "text-muted-foreground hover:text-foreground",
              )}
              type="button"
              onClick={() => setStateFilter(value)}
            >
              {value}
            </button>
          ))}
        </div>
        <span className="font-mono text-xs text-muted-foreground">
          {threads.length} 条{hasMore ? " +" : ""}
        </span>
      </div>

      <div className="grid min-h-0 flex-1 lg:grid-cols-[minmax(20rem,1.1fr)_minmax(20rem,0.9fr)]">
        <div className="min-h-0 overflow-y-auto border-b border-border lg:border-r lg:border-b-0">
          {loading ? (
            <div className="divide-y divide-border" role="status" aria-label="正在加载">
              {Array.from({ length: 5 }).map((_, index) => (
                <div key={index} className="space-y-2 px-5 py-3 sm:px-7" aria-hidden>
                  <div className="h-3.5 w-3/4 animate-pulse rounded bg-muted" />
                  <div className="h-3 w-1/3 animate-pulse rounded bg-muted/70" />
                </div>
              ))}
            </div>
          ) : null}
          {!loading && error ? (
            <div className="mx-4 callout callout-error px-4 py-3 text-sm text-destructive">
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
          {!loading && !error && threads.length === 0 ? (
            <p className="px-5 py-10 text-center text-sm text-muted-foreground sm:px-7">
              没有符合条件的内容，同步一次或切换筛选试试。
            </p>
          ) : null}

          <div className="divide-y divide-border">
            {threads.map((thread) => {
              const relation = relationLabel(thread);
              return (
                <ListItem
                  key={thread.id}
                  active={thread.id === selectedId}
                  flush
                  className="px-5 py-3 sm:px-7"
                  aria-current={thread.id === selectedId ? "true" : undefined}
                  onClick={() => setSelectedId(thread.id)}
                >
                  <span className="flex items-start justify-between gap-3">
                    <ListItemTitle>{thread.title}</ListItemTitle>
                    <StateMark tone={stateTones[thread.state]} className="shrink-0 pt-0.5">
                      {stateLabels[thread.state]}
                    </StateMark>
                  </span>
                  <ListItemMeta>
                    <span>#{thread.number}</span>
                    {relation ? <span>{relation}</span> : null}
                    {thread.kind === "pull_request" && thread.changedFiles !== null ? (
                      <span>
                        +{thread.additions ?? 0} −{thread.deletions ?? 0}
                      </span>
                    ) : null}
                    <span>{thread.commentCount} comments</span>
                    <span className="ml-auto">{formatRelative(thread.updatedAt)}</span>
                  </ListItemMeta>
                </ListItem>
              );
            })}
          </div>

          {!loading && !error ? (
            <div className="flex justify-center px-4 py-4">
              {loadingMore ? (
                <span className="font-mono text-xs text-muted-foreground">正在加载更多…</span>
              ) : hasMore ? (
                <Button variant="outline" size="sm" onClick={() => void loadMore()}>
                  加载更多
                </Button>
              ) : threads.length > 0 ? (
                <span className="font-mono text-xs text-muted-foreground">已显示全部</span>
              ) : null}
            </div>
          ) : null}
        </div>

        <div className="min-w-0 overflow-y-auto bg-card px-5 py-6 sm:px-7">
          {detail ? (
            <div className="mx-auto max-w-2xl">
              <div className="flex flex-wrap items-center gap-3 font-mono text-xs text-muted-foreground">
                <span>{threadHeadline(detail)}</span>
                <StateMark tone={stateTones[detail.state]}>{stateLabels[detail.state]}</StateMark>
                {relationLabel(detail) ? <span>{relationLabel(detail)}</span> : null}
                <span className="ml-auto">{detail.commentCount} comments</span>
              </div>
              <h3 className="mt-2 text-xl leading-snug font-bold tracking-tight break-words">
                {detail.title}
              </h3>
              <p className="mt-1 font-mono text-xs text-muted-foreground">
                {detail.author ?? "未知作者"} · 更新于 {formatDate(detail.updatedAt)}
                {detail.mergedAt ? ` · 合并于 ${formatDate(detail.mergedAt)}` : ""}
              </p>

              <div className="mt-4 flex flex-wrap items-center gap-2">
                <Button size="sm" onClick={() => onOpenThread(detail.id)}>
                  查看详情
                </Button>
                <Button variant="outline" size="sm" onClick={() => void openExternal(detail.url)}>
                  在 GitHub 打开
                </Button>
              </div>

              {detail.kind === "pull_request" &&
              (detail.additions !== null || detail.deletions !== null) ? (
                <p className="mt-3 font-mono text-xs text-muted-foreground">
                  +{detail.additions ?? 0} −{detail.deletions ?? 0}
                  {detail.changedFiles !== null ? ` · ${detail.changedFiles} files changed` : ""}
                </p>
              ) : null}

              <div className="mt-6">
                <p className="text-xs font-medium text-muted-foreground">摘要</p>
                {detailLoading ? (
                  <div className="mt-2 space-y-2" role="status" aria-label="正在加载摘要">
                    {Array.from({ length: 3 }).map((_, index) => (
                      <div
                        key={index}
                        className="h-3 animate-pulse rounded bg-muted"
                        style={{ width: `${90 - index * 15}%` }}
                      />
                    ))}
                  </div>
                ) : overviewText(detail) ? (
                  <p className="mt-2 line-clamp-6 text-sm leading-7">{overviewText(detail)}</p>
                ) : (
                  <p className="mt-2 text-sm text-muted-foreground">这条内容没有正文。</p>
                )}
              </div>

              <button
                className="mt-3 font-mono text-xs text-link hover:underline"
                type="button"
                onClick={() => onOpenThread(detail.id)}
              >
                查看完整内容 →
              </button>
            </div>
          ) : (
            <div className="flex min-h-48 items-center justify-center text-center text-sm text-muted-foreground">
              选择一条内容查看概览
            </div>
          )}
        </div>
      </div>
    </div>
  );
}

export default ThreadsTab;
