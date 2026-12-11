import { useCallback, useEffect, useState } from "react";

import { Button, Textarea, cn } from "../../../components/ui";
import {
  archiveCapture,
  createCapture,
  listCapturesPage,
  restoreCapture,
  type CaptureSummary,
} from "../../../lib/api";
import { notifyCapturesChanged } from "../../../lib/events";
import { formatRelative } from "../../../lib/format";
import { PAGE_SIZE } from "./shared";

function RepoCapturesTab({ repoId }: { repoId: string }) {
  const [captures, setCaptures] = useState<CaptureSummary[]>([]);
  const [cursor, setCursor] = useState<string | null>(null);
  const [hasMore, setHasMore] = useState(false);
  const [loading, setLoading] = useState(true);
  const [busy, setBusy] = useState(false);
  const [draft, setDraft] = useState("");
  const [error, setError] = useState<string | null>(null);

  const load = useCallback(async () => {
    setLoading(true);
    setError(null);
    try {
      const page = await listCapturesPage({ repoId, limit: PAGE_SIZE });
      setCaptures(page.captures);
      setCursor(page.nextCursor);
      setHasMore(page.hasMore);
    } catch (loadError) {
      setError(loadError instanceof Error ? loadError.message : "加载随记失败。");
    } finally {
      setLoading(false);
    }
  }, [repoId]);

  useEffect(() => {
    void load();
  }, [load]);

  async function loadMore() {
    if (!hasMore || !cursor || busy) return;
    setBusy(true);
    try {
      const page = await listCapturesPage({ repoId, cursor, limit: PAGE_SIZE });
      setCaptures((current) => {
        const seen = new Set(current.map((capture) => capture.id));
        return [...current, ...page.captures.filter((capture) => !seen.has(capture.id))];
      });
      setCursor(page.nextCursor);
      setHasMore(page.hasMore);
    } catch (loadError) {
      setError(loadError instanceof Error ? loadError.message : "加载更多失败。");
    } finally {
      setBusy(false);
    }
  }

  async function addNote(event: React.FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const note = draft.trim();
    if (!note || busy) return;
    setBusy(true);
    setError(null);
    try {
      await createCapture({
        kind: "note",
        source: "repo",
        url: null,
        title: null,
        summary: null,
        note,
        body: null,
        repoId,
      });
      setDraft("");
      await load();
      notifyCapturesChanged();
    } catch (createError) {
      setError(createError instanceof Error ? createError.message : "添加随记失败。");
    } finally {
      setBusy(false);
    }
  }

  async function toggleArchived(capture: CaptureSummary) {
    if (busy) return;
    setBusy(true);
    try {
      const updated = capture.archivedAt
        ? await restoreCapture(capture.id)
        : await archiveCapture(capture.id);
      setCaptures((current) =>
        current.map((entry) => (entry.id === updated.id ? { ...entry, ...updated } : entry)),
      );
      notifyCapturesChanged();
    } catch (updateError) {
      setError(updateError instanceof Error ? updateError.message : "更新归档状态失败。");
    } finally {
      setBusy(false);
    }
  }

  return (
    <div className="min-h-0 flex-1 overflow-y-auto">
      <div className="px-5 py-5 sm:px-7">
        <form className="flex flex-col gap-2 sm:flex-row" onSubmit={addNote}>
          <Textarea
            className="flex-1"
            value={draft}
            placeholder="记一条与这个仓库相关的笔记…"
            maxLength={16_384}
            onChange={(event) => setDraft(event.target.value)}
          />
          <Button type="submit" className="self-start" disabled={busy || !draft.trim()}>
            添加随记
          </Button>
        </form>

        {error ? <p className="mt-3 text-sm text-destructive">{error}</p> : null}
      </div>

      {loading ? (
        <p className="px-5 py-6 font-mono text-xs text-muted-foreground sm:px-7">正在加载…</p>
      ) : captures.length === 0 ? (
        <p className="px-5 py-6 text-sm text-muted-foreground sm:px-7">
          还没有挂在这个仓库下的随记，可以在上面记一条。
        </p>
      ) : (
        <div className="divide-y divide-border border-t border-border">
          {captures.map((capture) => (
            <article key={capture.id} className="px-5 py-3 sm:px-7">
              <p className="text-sm leading-6 whitespace-pre-wrap">
                {capture.title ?? capture.note ?? capture.summary ?? capture.source}
              </p>
              <div className="mt-1.5 flex flex-wrap items-center gap-3">
                {capture.archivedAt ? (
                  <span className="font-mono text-xs text-muted-foreground">已归档</span>
                ) : null}
                <time className="font-mono text-xs text-muted-foreground">
                  {formatRelative(capture.updatedAt)}
                </time>
                <div className="ml-auto flex items-center gap-1">
                  <button
                    className={cn(
                      "h-6 rounded px-1.5 font-mono text-xs transition-colors",
                      capture.archivedAt
                        ? "text-link"
                        : "text-muted-foreground hover:text-foreground",
                    )}
                    type="button"
                    disabled={busy}
                    onClick={() => void toggleArchived(capture)}
                  >
                    {capture.archivedAt ? "取消归档" : "归档"}
                  </button>
                </div>
              </div>
            </article>
          ))}
        </div>
      )}

      {hasMore ? (
        <div className="flex justify-center px-4 py-4">
          <Button variant="outline" size="sm" disabled={busy} onClick={() => void loadMore()}>
            加载更多
          </Button>
        </div>
      ) : null}
    </div>
  );
}

export default RepoCapturesTab;
