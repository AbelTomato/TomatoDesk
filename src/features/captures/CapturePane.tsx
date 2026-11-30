import { Button } from "../../components/ui";
import Markdown from "../../components/markdown/Markdown";
import type { CaptureSummary } from "../../lib/api";
import { formatDate } from "../../lib/format";
import { getCaptureLabel, kindLabels } from "./shared";
import { useCaptureBody } from "./useCaptureBody";

interface CapturePaneProps {
  capture: CaptureSummary | null;
  onOpenLink: () => void;
  onOpenDetail?: () => void;
  /**
   * 只有搜索结果的阅读面需要正文：搜索的产物就是「读到匹配的正文」。
   * 随记概览只做概要，不传该参数（默认 false），也不会发起正文请求。
   */
  showBody?: boolean;
}

/**
 * 正文区块单独成组件，让 `useCaptureBody` 只在真正要读正文时挂载。
 * 概览不渲染它，因此不会再为一条记录多打一次正文请求。
 */
function CaptureBodySection({ capture }: { capture: CaptureSummary }) {
  const { body, loading, error, notice, busy, readWithBrowser } = useCaptureBody(capture.id);

  return (
    <section className="mt-5 border-t border-border pt-5">
      <h4 className="text-xs font-medium text-muted-foreground">正文</h4>
      {loading ? (
        <div className="mt-2 space-y-2" role="status" aria-label="正在加载正文">
          <div className="h-3 w-11/12 animate-pulse rounded bg-muted" />
          <div className="h-3 w-4/5 animate-pulse rounded bg-muted" />
        </div>
      ) : error ? (
        <p className="mt-2 text-sm text-destructive">{error}</p>
      ) : body?.body?.trim() ? (
        capture.kind === "note" ? (
          <Markdown className="mt-2" source={body.body} baseUrl={capture.url ?? ""} />
        ) : (
          <p className="mt-2 text-sm leading-7 whitespace-pre-wrap">{body.body}</p>
        )
      ) : (
        <div className="mt-2 space-y-2">
          <p className="text-sm text-muted-foreground">这条随手记没有正文。</p>
          {capture.kind === "link" ? (
            <Button
              size="sm"
              variant="outline"
              disabled={busy}
              onClick={() => void readWithBrowser()}
            >
              {busy ? "正在读取…" : "读取网页正文"}
            </Button>
          ) : null}
        </div>
      )}
      {notice ? <p className="mt-2 text-xs leading-5 text-muted-foreground">{notice}</p> : null}
    </section>
  );
}

function CapturePane({ capture, onOpenLink, onOpenDetail, showBody = false }: CapturePaneProps) {
  return (
    <section className="min-w-0 overflow-y-auto bg-card px-5 py-6 sm:px-7" aria-label="随手记概览">
      {capture ? (
        <article className="mx-auto max-w-2xl">
          <div className="flex items-start justify-between gap-3">
            <h3 className="line-clamp-2 min-w-0 text-xl leading-snug font-bold break-words">
              {getCaptureLabel(capture)}
            </h3>
            {onOpenDetail ? (
              <Button className="shrink-0" size="sm" variant="outline" onClick={onOpenDetail}>
                打开详情
              </Button>
            ) : null}
          </div>

          <p className="mt-1 truncate font-mono text-xs text-muted-foreground">
            {kindLabels[capture.kind]} · {capture.source} · 更新于 {formatDate(capture.updatedAt)}
          </p>

          {capture.url ? (
            <div className="mt-3 flex items-center gap-2">
              <Button size="sm" variant="outline" onClick={onOpenLink}>
                打开原链接
              </Button>
            </div>
          ) : null}

          {capture.tags.length > 0 ? (
            <div className="mt-5 flex flex-wrap gap-1.5" aria-label="标签">
              {capture.tags.map((tag) => (
                <span
                  key={tag.id}
                  className="rounded-md bg-muted px-2 py-1 text-xs text-muted-foreground"
                >
                  {tag.name}
                </span>
              ))}
            </div>
          ) : null}

          <section className="mt-6 border-t border-border pt-5">
            <h4 className="text-xs font-medium text-muted-foreground">摘要</h4>
            {capture.summary?.trim() ? (
              <p className="mt-2 line-clamp-6 text-sm leading-7 whitespace-pre-wrap">
                {capture.summary}
              </p>
            ) : (
              <p className="mt-2 text-sm text-muted-foreground">
                {onOpenDetail ? "这条没有摘要，打开详情查看正文。" : "这条没有摘要。"}
              </p>
            )}
          </section>

          {capture.note?.trim() ? (
            <section className="mt-5">
              <h4 className="text-xs font-medium text-muted-foreground">备注</h4>
              <p className="mt-2 line-clamp-3 text-sm leading-7 whitespace-pre-wrap">
                {capture.note}
              </p>
            </section>
          ) : null}

          {showBody ? <CaptureBodySection capture={capture} /> : null}
        </article>
      ) : (
        <div className="flex min-h-72 items-center justify-center text-center">
          <p className="text-sm text-muted-foreground">选择一条随手记查看概览</p>
        </div>
      )}
    </section>
  );
}

export default CapturePane;
