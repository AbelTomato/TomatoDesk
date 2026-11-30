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
}

function CapturePane({ capture, onOpenLink, onOpenDetail }: CapturePaneProps) {
  const { body, loading, error, notice, busy, readWithBrowser } = useCaptureBody(
    capture?.id ?? null,
  );

  return (
    <section className="min-w-0 overflow-y-auto bg-card px-5 py-6 sm:px-7" aria-label="随手记概览">
      {capture ? (
        <article className="mx-auto max-w-2xl">
          <div className="flex flex-wrap items-start justify-between gap-3">
            <div className="min-w-0">
              <h3 className="text-xl leading-snug font-bold break-words">
                {getCaptureLabel(capture)}
              </h3>
              <p className="mt-1 font-mono text-xs text-muted-foreground">
                {kindLabels[capture.kind]} · {capture.source} · 更新于{" "}
                {formatDate(capture.updatedAt)}
              </p>
            </div>
            {onOpenDetail ? (
              <Button size="sm" variant="outline" onClick={onOpenDetail}>
                打开详情
              </Button>
            ) : null}
          </div>

          <div className="mt-5 flex flex-wrap gap-2">
            {capture.url ? (
              <Button size="sm" variant="outline" onClick={onOpenLink}>
                打开原链接
              </Button>
            ) : null}
            <span className="font-mono text-xs text-muted-foreground">
              创建于 {formatDate(capture.createdAt)}
            </span>
          </div>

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

          {capture.summary ? (
            <section className="mt-6 border-t border-border pt-5">
              <h4 className="text-xs font-medium text-muted-foreground">摘要</h4>
              <p className="mt-2 text-sm leading-7 whitespace-pre-wrap">{capture.summary}</p>
            </section>
          ) : null}

          {capture.note ? (
            <section className="mt-5">
              <h4 className="text-xs font-medium text-muted-foreground">备注</h4>
              <p className="mt-2 text-sm leading-7 whitespace-pre-wrap">{capture.note}</p>
            </section>
          ) : null}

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
            {notice ? (
              <p className="mt-2 text-xs leading-5 text-muted-foreground">{notice}</p>
            ) : null}
          </section>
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
