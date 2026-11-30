import { useEffect, useState, type FormEvent } from "react";

import { Button } from "../../components/ui";
import { cn } from "../../components/ui/cn";
import Markdown from "../../components/markdown/Markdown";
import type { CaptureSummary, TagWithCount } from "../../lib/api";
import { formatDate } from "../../lib/format";
import { getCaptureLabel, kindLabels } from "./shared";
import { useCaptureBody } from "./useCaptureBody";

/** 概览里就地打标签的入口；不传时概览只读（例如搜索结果）。 */
export interface CaptureTagEditor {
  tags: TagWithCount[];
  saving: boolean;
  onToggle: (tagId: string) => void;
  /** 新建并绑定；成功返回 true 才会清空输入框。 */
  onCreate: (name: string) => Promise<boolean>;
}

interface CapturePaneProps {
  capture: CaptureSummary | null;
  onOpenLink: () => void;
  onOpenDetail?: () => void;
  tagEditor?: CaptureTagEditor;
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
          <p className="text-sm text-muted-foreground">这条随记没有正文。</p>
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

/** 概览内联标签区：点一下切换，下面一行新建，不离开概览也不用进详情。 */
function CaptureTagSection({
  capture,
  editor,
}: {
  capture: CaptureSummary;
  editor: CaptureTagEditor;
}) {
  const [draft, setDraft] = useState("");
  const selected = new Set(capture.tags.map((tag) => tag.id));

  // 换到另一条记录时丢掉上一条没提交的输入，避免误建到新记录上。
  useEffect(() => {
    setDraft("");
  }, [capture.id]);

  async function submit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const name = draft.trim();
    if (!name || editor.saving) return;
    if (await editor.onCreate(name)) setDraft("");
  }

  return (
    <section className="mt-5 border-t border-border pt-5" aria-label="标签">
      <h4 className="text-xs font-medium text-muted-foreground">标签</h4>
      {editor.tags.length > 0 ? (
        <div className="mt-2 flex max-h-24 flex-wrap gap-1.5 overflow-y-auto">
          {editor.tags.map((tag) => {
            const active = selected.has(tag.id);
            return (
              <button
                key={tag.id}
                type="button"
                aria-pressed={active}
                disabled={editor.saving}
                onClick={() => editor.onToggle(tag.id)}
                className={cn(
                  "max-w-40 truncate rounded-md border px-2 py-1 text-xs transition-colors outline-none focus-visible:ring-3 focus-visible:ring-ring/50 disabled:opacity-60",
                  active
                    ? "border-transparent bg-primary text-primary-foreground"
                    : "border-border text-muted-foreground hover:border-input hover:text-foreground",
                )}
              >
                {tag.name}
              </button>
            );
          })}
        </div>
      ) : (
        <p className="mt-2 text-sm text-muted-foreground">还没有标签，在下面新建一个。</p>
      )}
      <form className="mt-2 flex items-center gap-2" onSubmit={(event) => void submit(event)}>
        <input
          className="h-7 min-w-0 flex-1 rounded-md border border-input bg-transparent px-2 text-sm outline-none placeholder:text-muted-foreground focus-visible:ring-3 focus-visible:ring-ring/50"
          value={draft}
          placeholder="新建标签"
          aria-label="新建标签"
          onChange={(event) => setDraft(event.target.value)}
        />
        <Button size="sm" type="submit" variant="outline" disabled={editor.saving || !draft.trim()}>
          添加
        </Button>
      </form>
    </section>
  );
}

function CapturePane({
  capture,
  onOpenLink,
  onOpenDetail,
  tagEditor,
  showBody = false,
}: CapturePaneProps) {
  return (
    <section className="min-w-0 overflow-y-auto bg-card px-5 py-6 sm:px-7" aria-label="随记概览">
      {capture ? (
        <article key={capture.id} className="mx-auto max-w-2xl animate-content-in">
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

          {tagEditor ? (
            <CaptureTagSection capture={capture} editor={tagEditor} />
          ) : capture.tags.length > 0 ? (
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
          <p className="text-sm text-muted-foreground">选择一条随记查看概览</p>
        </div>
      )}
    </section>
  );
}

export default CapturePane;
