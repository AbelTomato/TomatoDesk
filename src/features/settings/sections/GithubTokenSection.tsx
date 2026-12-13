import { useState } from "react";

import { Button, Input, cn } from "../../../components/ui";
import { deleteGithubToken, saveGithubToken, type GithubSyncRun } from "../../../lib/api";
import { formatDate } from "../../../lib/format";
import Section from "../Section";
import { summarizeRuns } from "../syncRuns";

/** 状态词与配色只在这里定义一次，摘要行与列表行共用。 */
const STATUS: Record<GithubSyncRun["status"], { label: string; tone: string }> = {
  succeeded: { label: "成功", tone: "text-success" },
  failed: { label: "失败", tone: "text-destructive" },
  running: { label: "进行中", tone: "text-warning" },
};

function RunRow({ run }: { run: GithubSyncRun }) {
  const status = STATUS[run.status];
  return (
    <div className="py-2.5">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <span className={cn("font-mono text-xs", status.tone)}>{status.label}</span>
        <time className="font-mono text-xs text-muted-foreground">{formatDate(run.startedAt)}</time>
      </div>
      {run.error ? <p className="mt-1 text-sm text-destructive">{run.error}</p> : null}
    </div>
  );
}

/**
 * GitHub PAT 与同步记录。
 *
 * 两者放一个组件：同步记录是 Token 的直接结果——凭据失效时，用户第一件事就是
 * 往下看一眼最近几次同步为什么失败。
 *
 * 记录不铺全部：后端最多给 20 条，全铺出来能把下面的区块推出一屏。默认只看摘要
 * 行加 3 条（失败优先），其余收进 `<details>`，展开后列表自身限高滚动。
 */
interface GithubTokenSectionProps {
  runs: GithubSyncRun[];
  tokenConfigured: boolean;
  onTokenConfigured: (next: boolean) => void;
  onError: (message: string | null) => void;
  onNotice: (message: string | null) => void;
}

function GithubTokenSection({
  runs,
  tokenConfigured,
  onTokenConfigured,
  onError,
  onNotice,
}: GithubTokenSectionProps) {
  const [token, setToken] = useState("");
  const [busy, setBusy] = useState(false);
  const summary = summarizeRuns(runs);

  async function submitToken(event: React.FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (!token.trim() || busy) return;
    setBusy(true);
    onError(null);
    onNotice(null);
    try {
      const status = await saveGithubToken(token);
      setToken("");
      onTokenConfigured(status.configured);
      onNotice("GitHub Token 已保存到 Windows 凭据管理器。");
    } catch (saveError) {
      onError(saveError instanceof Error ? saveError.message : "保存 Token 失败。");
    } finally {
      setBusy(false);
    }
  }

  async function clearToken() {
    if (busy) return;
    setBusy(true);
    onError(null);
    onNotice(null);
    try {
      const status = await deleteGithubToken();
      onTokenConfigured(status.configured);
      onNotice("GitHub Token 已删除。");
    } catch (deleteError) {
      onError(deleteError instanceof Error ? deleteError.message : "删除 Token 失败。");
    } finally {
      setBusy(false);
    }
  }

  return (
    <>
      <Section
        title="Github PAT"
        description="需要 Contents、Issues 与 Pull requests 的只读权限"
        action={
          <span
            className={cn("font-mono text-xs", tokenConfigured ? "text-success" : "text-warning")}
          >
            {tokenConfigured ? "已配置" : "未配置"}
          </span>
        }
      >
        <form className="flex flex-col gap-2 sm:flex-row" onSubmit={submitToken}>
          <Input
            className="flex-1"
            type="password"
            autoComplete="new-password"
            value={token}
            onChange={(event) => setToken(event.target.value)}
            placeholder={tokenConfigured ? "输入新 Token 以替换" : "github_pat_…"}
            maxLength={512}
          />
          <Button variant="outline" type="submit" disabled={busy || !token.trim()}>
            保存 Token
          </Button>
          {tokenConfigured ? (
            <Button
              variant="destructive"
              type="button"
              disabled={busy}
              onClick={() => void clearToken()}
            >
              删除 Token
            </Button>
          ) : null}
        </form>
      </Section>

      <Section title="同步记录">
        {summary.latest ? (
          <div className="flex flex-wrap items-center justify-between gap-2 pb-2">
            <p className="flex flex-wrap items-center gap-x-1.5 text-sm">
              <span className="text-muted-foreground">最近一次</span>
              <span className={cn("font-mono text-xs", STATUS[summary.latest.status].tone)}>
                {STATUS[summary.latest.status].label}
              </span>
              <span className="font-mono text-xs text-muted-foreground">
                · {formatDate(summary.latest.startedAt)}
              </span>
            </p>
            <span className="font-mono text-xs text-muted-foreground">共 {summary.total} 条</span>
          </div>
        ) : null}

        <div className="divide-y divide-border border-t border-border">
          {summary.visible.map((run) => (
            <RunRow key={run.id} run={run} />
          ))}

          {summary.hiddenCount > 0 ? (
            // 展开后的列表自己限高：记录再多也不会把下面的区块推下去。
            <details className="py-2">
              <summary className="cursor-pointer font-mono text-xs text-muted-foreground hover:text-foreground">
                查看全部 {summary.total} 条
              </summary>
              <div className="mt-2 max-h-56 divide-y divide-border overflow-y-auto border-t border-border">
                {summary.hidden.map((run) => (
                  <RunRow key={run.id} run={run} />
                ))}
              </div>
            </details>
          ) : null}

          {summary.total === 0 ? (
            <p className="py-3 text-sm text-muted-foreground">还没有同步记录。</p>
          ) : null}
        </div>
      </Section>
    </>
  );
}

export default GithubTokenSection;
