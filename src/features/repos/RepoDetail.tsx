import { useCallback, useEffect, useMemo, useState } from "react";
import { isTauri } from "@tauri-apps/api/core";
import { getCurrentWindow } from "@tauri-apps/api/window";

import { Button, Tabs, cn } from "../../components/ui";
import {
  getRepo,
  syncGithubRepo,
  updateRepoMeta,
  type GithubSyncScope,
  type RepoDetail as RepoDetailData,
  type ThreadRelationship,
} from "../../lib/api";
import { formatCount, formatRelative } from "../../lib/format";
import ThreadDetailPage from "./ThreadDetailPage";
import { reviewScopeLabels } from "./threadMeta";
import OverviewTab from "./tabs/OverviewTab";
import ReleasesTab from "./tabs/ReleasesTab";
import RepoCapturesTab from "./tabs/RepoCapturesTab";
import ThreadsTab from "./tabs/ThreadsTab";

type TabId = "overview" | "pulls" | "issues" | "reviews" | "releases" | "captures";

function RepoDetail({
  repoId,
  openThreadId,
  onOpenThread,
}: {
  repoId: string;
  /** 非空时线程详情作为覆盖层压在上面，下面的列表与筛选原地保留。由导航栈决定。 */
  openThreadId: string | null;
  onOpenThread: (threadId: string) => void;
}) {
  const [repo, setRepo] = useState<RepoDetailData | null>(null);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const [syncing, setSyncing] = useState(false);
  const [tab, setTab] = useState<TabId>("overview");
  const [reviewScope, setReviewScope] = useState<ThreadRelationship>("review_requested");

  const load = useCallback(async () => {
    setError(null);
    try {
      setRepo(await getRepo(repoId));
    } catch (loadError) {
      setError(loadError instanceof Error ? loadError.message : "加载仓库失败，请重试。");
    } finally {
      setLoading(false);
    }
  }, [repoId]);

  useEffect(() => {
    setLoading(true);
    setTab("overview");
    void load();
  }, [load]);

  useEffect(() => {
    if (!isTauri()) return;
    let disposed = false;
    const listener = getCurrentWindow().listen("github-sync-updated", () => {
      if (!disposed) void load();
    });
    void listener.then((stop) => {
      if (disposed) stop();
    });
    return () => {
      disposed = true;
      void listener.then((stop) => stop()).catch(() => {});
    };
  }, [load]);

  async function sync(scope: GithubSyncScope) {
    if (syncing) return;
    setSyncing(true);
    setError(null);
    setNotice(null);
    try {
      const summary = await syncGithubRepo(repoId, scope);
      setNotice(
        summary.notModified
          ? "内容没有变化，仓库已是最新。"
          : `${scope === "full" ? "历史加载" : "同步"}完成，${summary.changedCount} 条内容有更新。`,
      );
      await load();
    } catch (syncError) {
      setError(syncError instanceof Error ? syncError.message : "同步失败，请重试。");
    } finally {
      setSyncing(false);
    }
  }

  async function saveMeta(description: string, note: string) {
    try {
      setRepo(
        await updateRepoMeta({
          id: repoId,
          customDescription: description || null,
          customNote: note || null,
        }),
      );
    } catch (saveError) {
      setError(saveError instanceof Error ? saveError.message : "保存失败，请重试。");
    }
  }

  const tabs = useMemo(
    () => [
      { id: "overview", label: "概览" },
      { id: "pulls", label: "Pull Requests", count: repo?.counts.openPullRequests },
      { id: "issues", label: "Issues", count: repo?.counts.openIssues },
      { id: "reviews", label: "评审", count: repo?.counts.reviews },
      { id: "releases", label: "Release", count: repo?.counts.releases },
      { id: "captures", label: "相关随记", count: repo?.counts.captures },
    ],
    [repo],
  );

  return (
    <div className="relative flex min-h-0 flex-1 flex-col">
      {/* 详情页覆盖在上面时，底层只保留观感，键盘焦点一并挡住。 */}
      <div className="flex min-h-0 flex-1 flex-col" inert={openThreadId !== null}>
        {/* 返回只走顶栏：页内不再放「← 仓库列表」。 */}
        <header className="px-5 pt-3 sm:px-7">
          {loading ? (
            <div className="space-y-2 pb-4" role="status" aria-label="正在加载仓库">
              <div className="h-5 w-1/3 animate-pulse rounded bg-muted" />
              <div className="h-3 w-2/3 animate-pulse rounded bg-muted/70" />
            </div>
          ) : repo ? (
            <>
              <div className="flex flex-wrap items-start justify-between gap-4">
                <div className="min-w-0">
                  <h2 className="text-lg font-bold tracking-tight break-words">
                    <span className="text-muted-foreground">{repo.owner}/</span>
                    {repo.name}
                  </h2>
                  <p className="mt-1 line-clamp-2 text-sm text-muted-foreground">
                    {repo.customDescription ?? repo.description ?? "还没有描述。"}
                  </p>
                </div>
                <div className="flex flex-wrap items-center gap-2">
                  <Button
                    variant="outline"
                    size="sm"
                    disabled={syncing}
                    onClick={() => void sync("incremental")}
                  >
                    {syncing ? "同步中…" : "同步"}
                  </Button>
                  <Button
                    variant="ghost"
                    size="sm"
                    title="包含已关闭、已合并的历史内容"
                    disabled={syncing}
                    onClick={() => void sync("full")}
                  >
                    加载历史
                  </Button>
                </div>
              </div>
              <p className="mt-1.5 font-mono text-xs text-muted-foreground">
                {repo.language ?? "—"} · ★ {formatCount(repo.stars)} · 最近同步{" "}
                {formatRelative(repo.lastSyncedAt)}
              </p>
            </>
          ) : null}

          {error ? (
            <p className="mt-3 callout callout-error px-3 py-2 text-sm text-destructive">{error}</p>
          ) : null}
          {notice ? (
            <p className="mt-3 callout callout-success px-3 py-2 text-sm text-success">{notice}</p>
          ) : null}

          <div className="mt-3">
            <Tabs items={tabs} value={tab} onChange={(id) => setTab(id as TabId)} />
          </div>
        </header>

        {/* key 只取 tab：换分组时整块内容淡入，tab 之内换筛选不重播。 */}
        <div key={tab} className="flex min-h-0 flex-1 flex-col animate-content-in">
          {repo && tab === "overview" ? <OverviewTab repo={repo} onSaveMeta={saveMeta} /> : null}
          {tab === "pulls" ? (
            <ThreadsTab repoId={repoId} kind="pull_request" onOpenThread={onOpenThread} />
          ) : null}
          {tab === "issues" ? (
            <ThreadsTab repoId={repoId} kind="issue" onOpenThread={onOpenThread} />
          ) : null}
          {tab === "reviews" ? (
            <ThreadsTab
              key={reviewScope}
              repoId={repoId}
              kind="pull_request"
              relationship={reviewScope}
              // 评审过的 PR 多半已合并或关闭，默认放开状态筛选才看得见。
              defaultState={reviewScope === "reviewed" ? "all" : "open"}
              onOpenThread={onOpenThread}
              leading={(["review_requested", "reviewed"] as const).map((value) => (
                <button
                  key={value}
                  className={cn(
                    "h-7 rounded-md px-2 font-mono text-xs transition-colors",
                    reviewScope === value
                      ? "text-link"
                      : "text-muted-foreground hover:text-foreground",
                  )}
                  type="button"
                  onClick={() => setReviewScope(value)}
                >
                  {reviewScopeLabels[value]}
                </button>
              ))}
            />
          ) : null}
          {tab === "releases" ? <ReleasesTab repoId={repoId} /> : null}
          {tab === "captures" ? <RepoCapturesTab repoId={repoId} /> : null}
        </div>
      </div>

      {openThreadId ? (
        <div className="absolute inset-0 z-10 flex flex-col animate-layer-in">
          <ThreadDetailPage threadId={openThreadId} />
        </div>
      ) : null}
    </div>
  );
}

export default RepoDetail;
