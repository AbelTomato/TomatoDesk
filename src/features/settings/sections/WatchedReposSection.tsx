import { useState } from "react";

import { Button, Input } from "../../../components/ui";
import {
  addGithubRepo,
  removeGithubRepo,
  syncAllGithubRepos,
  syncGithubRepo,
  type GithubRepo,
  type GithubSyncScope,
} from "../../../lib/api";
import { formatDate } from "../../../lib/format";
import Section from "../Section";

interface WatchedReposSectionProps {
  repos: GithubRepo[];
  tokenConfigured: boolean;
  onReload: () => Promise<void>;
  onError: (message: string | null) => void;
  onNotice: (message: string | null) => void;
}

/** 关注的仓库：添加、同步、移除。同步范围（增量 / 全量）沿用「加载历史」的说法。 */
function WatchedReposSection({
  repos,
  tokenConfigured,
  onReload,
  onError,
  onNotice,
}: WatchedReposSectionProps) {
  const [repositoryUrl, setRepositoryUrl] = useState("");
  const [busy, setBusy] = useState(false);

  async function submitRepository(event: React.FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (!repositoryUrl.trim() || busy) return;
    setBusy(true);
    onError(null);
    onNotice(null);
    try {
      const created = await addGithubRepo(repositoryUrl);
      setRepositoryUrl("");
      onNotice(`已添加 ${created.owner}/${created.name}，回到「仓库」页同步即可。`);
      await onReload();
    } catch (addError) {
      onError(addError instanceof Error ? addError.message : "添加仓库失败。");
    } finally {
      setBusy(false);
    }
  }

  async function deleteRepository(repo: GithubRepo) {
    if (busy) return;
    setBusy(true);
    onError(null);
    onNotice(null);
    try {
      await removeGithubRepo(repo.id);
      onNotice(`已移除 ${repo.owner}/${repo.name}，其线程与 Release 一并删除。`);
      await onReload();
    } catch (removeError) {
      onError(removeError instanceof Error ? removeError.message : "移除仓库失败。");
    } finally {
      setBusy(false);
    }
  }

  async function sync(repoId?: string, scope: GithubSyncScope = "incremental") {
    if (busy) return;
    setBusy(true);
    onError(null);
    onNotice(null);
    try {
      if (repoId) {
        const result = await syncGithubRepo(repoId, scope);
        onNotice(
          result.notModified
            ? "内容没有变化，仓库已是最新。"
            : `${scope === "full" ? "历史加载" : "同步"}完成，${result.changedCount} 条内容有更新。`,
        );
      } else {
        const results = await syncAllGithubRepos();
        const changed = results.reduce((total, result) => total + result.changedCount, 0);
        onNotice(`同步完成，检查 ${results.length} 个仓库，${changed} 条内容有更新。`);
      }
      await onReload();
    } catch (syncError) {
      onError(syncError instanceof Error ? syncError.message : "GitHub 同步失败，请重试。");
      await onReload();
    } finally {
      setBusy(false);
    }
  }

  return (
    <Section
      title="关注的仓库"
      description="添加后到「仓库」页同步"
      action={
        <Button
          variant="outline"
          size="sm"
          disabled={busy || !tokenConfigured || repos.length === 0}
          onClick={() => void sync()}
        >
          同步全部
        </Button>
      }
    >
      <form className="flex flex-col gap-2 sm:flex-row" onSubmit={submitRepository}>
        <Input
          className="flex-1"
          type="url"
          value={repositoryUrl}
          onChange={(event) => setRepositoryUrl(event.target.value)}
          placeholder="https://github.com/owner/repository"
          maxLength={4096}
        />
        <Button type="submit" disabled={busy || !repositoryUrl.trim()}>
          添加仓库
        </Button>
      </form>

      <div className="mt-3 divide-y divide-border border-t border-border">
        {repos.map((repo) => (
          <div key={repo.id} className="flex flex-wrap items-center justify-between gap-3 py-2.5">
            <div className="min-w-0">
              <p className="text-sm">
                {repo.owner}/{repo.name}
              </p>
              <p className="mt-0.5 font-mono text-xs text-muted-foreground">
                最近同步：{formatDate(repo.lastSyncedAt)}
              </p>
            </div>
            <div className="flex flex-wrap items-center gap-1">
              <Button
                variant="ghost"
                size="sm"
                disabled={busy || !tokenConfigured}
                onClick={() => void sync(repo.id)}
              >
                同步
              </Button>
              <Button
                variant="ghost"
                size="sm"
                title="包含已关闭、已合并的历史内容"
                disabled={busy || !tokenConfigured}
                onClick={() => void sync(repo.id, "full")}
              >
                加载历史
              </Button>
              <Button
                variant="destructive"
                size="sm"
                disabled={busy}
                onClick={() => void deleteRepository(repo)}
              >
                移除
              </Button>
            </div>
          </div>
        ))}
        {repos.length === 0 ? (
          <p className="py-3 text-sm text-muted-foreground">还没有关注的仓库。</p>
        ) : null}
      </div>
    </Section>
  );
}

export default WatchedReposSection;
