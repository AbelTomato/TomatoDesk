import { useState } from "react";
import { ChevronDown, ChevronRight } from "lucide-react";

import Markdown from "../../components/markdown/Markdown";
import { Badge, Button, StatusIcon } from "../../components/ui";
import type { DigestDetail, DigestSource, DigestSourceRun } from "../../lib/api";
import { openExternal } from "../../lib/openExternal";
import {
  canAutoRetry,
  domainLabels,
  formatClock,
  formatDigestDateLong,
  formatDuration,
  generateLabel,
  MAX_ATTEMPTS,
  statusMeta,
} from "./shared";

interface DigestDetailPaneProps {
  date: string;
  detail: DigestDetail | null;
  loading: boolean;
  error: string | null;
  generating: boolean;
  sources: DigestSource[];
  scheduleEnabled: boolean;
  scheduleTime: string;
  onGenerate: () => void;
}

function sourceName(sources: DigestSource[], id: string): string {
  return sources.find((source) => source.id === id)?.name ?? id;
}

/** 右侧详情：当天简报正文、失败原因与可折叠的本次抓取详情。 */
function DigestDetailPane({
  date,
  detail,
  loading,
  error,
  generating,
  sources,
  scheduleEnabled,
  scheduleTime,
  onGenerate,
}: DigestDetailPaneProps) {
  const [showRuns, setShowRuns] = useState(false);
  const digest = detail?.digest ?? null;
  const status = generating ? "running" : (digest?.status ?? "none");
  const metaInfo = statusMeta[status];
  const runs = detail?.sourceRuns ?? [];
  const items = detail?.items ?? [];
  const hasRuns = runs.length > 0 || items.length > 0;
  const okCount = runs.filter((run) => run.status === "ok").length;

  return (
    <div className="px-5 py-5 sm:px-7">
      <div className="max-w-3xl">
        <div className="flex flex-wrap items-baseline justify-between gap-2">
          <h2 className="text-base font-bold tracking-tight">{formatDigestDateLong(date)}</h2>
          <StatusIcon tone={metaInfo.tone} label={metaInfo.label} title={metaInfo.hint} />
        </div>

        {error ? (
          <div className="mt-4 callout callout-error px-4 py-3 text-sm text-destructive">
            <p>{error}</p>
            <button
              className="mt-2 text-xs font-medium underline"
              type="button"
              onClick={onGenerate}
            >
              重试
            </button>
          </div>
        ) : null}

        {!error && loading ? (
          <div className="mt-5 space-y-3" role="status" aria-label="正在加载">
            <div className="h-4 w-1/3 animate-pulse rounded bg-muted" />
            <div className="h-3.5 w-full animate-pulse rounded bg-muted/70" />
            <div className="h-3.5 w-5/6 animate-pulse rounded bg-muted/70" />
            <div className="h-3.5 w-2/3 animate-pulse rounded bg-muted/70" />
          </div>
        ) : null}

        {!error && !loading && status === "running" ? (
          <div className="mt-5 rounded-xl border border-border px-4 py-6 text-center">
            <p className="text-sm text-foreground">正在抓取信源并总结今日简报…</p>
            <p className="mt-1 text-sm text-muted-foreground">
              抓取完成后会自动刷新，也可以先去忙别的。
            </p>
          </div>
        ) : null}

        {!error && !loading && status === "failed" && digest ? (
          <div className="mt-4 callout callout-error px-4 py-3 text-sm text-destructive">
            <p className="font-medium">今天的简报生成失败</p>
            <p className="mt-1 leading-6 break-words">{digest.error ?? "未知错误"}</p>
            <p className="mt-2 text-xs text-muted-foreground">
              {canAutoRetry(digest.attempt)
                ? `已尝试 ${digest.attempt}/${MAX_ATTEMPTS} 次，将在 10 分钟后自动重试。`
                : `已自动尝试 ${MAX_ATTEMPTS} 次仍未成功，已停止自动重试；可手动重试。`}
            </p>
          </div>
        ) : null}

        {!error && !loading && status === "none" ? (
          <div className="mt-5 rounded-xl border border-border px-4 py-8 text-center">
            <p className="text-sm text-foreground">这一天还没有简报</p>
            <p className="mt-1 text-sm text-muted-foreground">
              {scheduleEnabled
                ? `每天 ${scheduleTime} 自动生成；如果那时应用没开，会在当天下一次启动时补跑。`
                : "定时生成已关闭，可随时手动生成。"}
            </p>
            <Button className="mt-4" size="sm" disabled={generating} onClick={onGenerate}>
              {generating ? "生成中…" : generateLabel("none")}
            </Button>
          </div>
        ) : null}

        {!error && !loading && status === "success" && digest?.contentMd ? (
          <article className="mt-4">
            <div className="markdown">
              <Markdown source={digest.contentMd} baseUrl="" />
            </div>
          </article>
        ) : null}

        {!loading && !error && hasRuns ? (
          <section className="mt-8 border-t border-border pt-4">
            <button
              type="button"
              className="flex w-full items-center gap-2 text-left text-sm font-medium text-muted-foreground transition-colors hover:text-foreground"
              aria-expanded={showRuns}
              onClick={() => setShowRuns((open) => !open)}
            >
              {showRuns ? (
                <ChevronDown size={16} strokeWidth={1.75} aria-hidden />
              ) : (
                <ChevronRight size={16} strokeWidth={1.75} aria-hidden />
              )}
              <span>本次抓取详情</span>
              <span className="font-mono text-xs font-normal text-muted-foreground">
                {runs.length > 0 ? `${okCount}/${runs.length} 个信源成功 · ` : ""}
                {items.length} 条候选
              </span>
            </button>

            {showRuns ? (
              <div className="mt-3 space-y-5">
                {runs.length > 0 ? (
                  <div>
                    <h3 className="text-xs font-medium text-muted-foreground">信源</h3>
                    <ul className="mt-2 divide-y divide-border rounded-xl border border-border">
                      {runs.map((run) => (
                        <RunRow key={run.sourceId} run={run} sources={sources} />
                      ))}
                    </ul>
                  </div>
                ) : null}

                {items.length > 0 ? (
                  <div>
                    <h3 className="text-xs font-medium text-muted-foreground">
                      进入总结的候选条目
                    </h3>
                    <ul className="mt-2 divide-y divide-border rounded-xl border border-border">
                      {items.map((item) => (
                        <li key={item.id} className="flex items-start gap-2 px-3 py-2.5">
                          <Badge tone="outline" className="mt-0.5">
                            {domainLabels[item.domain]}
                          </Badge>
                          <div className="min-w-0 flex-1">
                            <button
                              type="button"
                              className="text-left text-sm leading-5 font-medium hover:text-link hover:underline"
                              onClick={() => void openExternal(item.url)}
                            >
                              {item.title}
                            </button>
                            <p className="mt-0.5 flex flex-wrap items-center gap-x-3 font-mono text-xs text-muted-foreground">
                              <span>{sourceName(sources, item.sourceId)}</span>
                              {item.heat ? <span>{item.heat}</span> : null}
                              {item.publishedAt ? (
                                <span>{formatClock(item.publishedAt)}</span>
                              ) : null}
                            </p>
                          </div>
                        </li>
                      ))}
                    </ul>
                  </div>
                ) : null}
              </div>
            ) : null}
          </section>
        ) : null}
      </div>
    </div>
  );
}

function RunRow({ run, sources }: { run: DigestSourceRun; sources: DigestSource[] }) {
  const ok = run.status === "ok";
  return (
    <li className="flex items-start justify-between gap-3 px-3 py-2.5">
      <div className="min-w-0 flex-1">
        <p className="truncate text-sm">{sourceName(sources, run.sourceId)}</p>
        {run.error ? (
          <p className="mt-0.5 text-xs leading-5 break-words text-destructive">{run.error}</p>
        ) : null}
      </div>
      <div className="flex shrink-0 items-center gap-3 font-mono text-xs text-muted-foreground">
        <span>{ok ? `${run.itemCount} 条` : "失败"}</span>
        <span>{formatDuration(run.durationMs)}</span>
        <StatusIcon tone={ok ? "success" : "danger"} title={ok ? "抓取成功" : "抓取失败"} />
      </div>
    </li>
  );
}

export default DigestDetailPane;
