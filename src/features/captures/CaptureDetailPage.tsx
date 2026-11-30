import { useCallback, useEffect, useMemo, useRef, useState } from "react";

import { Button, Input, Textarea } from "../../components/ui";
import Markdown from "../../components/markdown/Markdown";
import { useConfirm } from "../../app/confirm";
import { useNavigation } from "../../app/useNavigation";
import { useNavigationGuard } from "../../app/useNavigationGuard";
import { useToolbarSlot } from "../../app/useToolbar";
import {
  getCapture,
  toUpdateCaptureInput,
  updateCapture,
  type Capture,
  type CaptureSummary,
  type Tag,
} from "../../lib/api";
import { formatDate } from "../../lib/format";
import {
  getCaptureLabel,
  isCaptureDraftDirty,
  kindLabels,
  labelSourceLabels,
  type CaptureDraftValues,
} from "./shared";
import { useCaptureBody } from "./useCaptureBody";

interface CaptureDetailPageProps {
  capture: CaptureSummary;
  tags: Tag[];
  selectedTags: Tag[];
  tagSaving: boolean;
  mutating: boolean;
  enrichBusy: boolean;
  newTagName: string;
  error: string | null;
  onNewTagNameChange: (value: string) => void;
  onOpenLink: () => void;
  onToggleArchived: () => void;
  /** 硬删除当前这条：不可逆，二次确认由本组件负责。 */
  onDelete: () => void;
  onToggleTag: (tagId: string) => void;
  onAddTag: (event: React.FormEvent<HTMLFormElement>) => void;
  onRetryEnrich: () => void;
  onOpenLogin: () => void;
  onSaved: (capture: Capture) => void;
}

const draftFromCapture = (capture: CaptureSummary, body: string | null): CaptureDraftValues => ({
  title: capture.title ?? "",
  summary: capture.summary ?? "",
  note: capture.note ?? "",
  body: body ?? "",
});

function CaptureDetailPage({
  capture,
  tags,
  selectedTags,
  tagSaving,
  mutating,
  enrichBusy,
  newTagName,
  error,
  onNewTagNameChange,
  onOpenLink,
  onToggleArchived,
  onDelete,
  onToggleTag,
  onAddTag,
  onRetryEnrich,
  onOpenLogin,
  onSaved,
}: CaptureDetailPageProps) {
  const {
    body,
    loading: bodyLoading,
    error: bodyError,
    notice,
    busy: bodyBusy,
    readWithBrowser,
    updateBody,
  } = useCaptureBody(capture.id);
  const [draft, setDraft] = useState(() => draftFromCapture(capture, null));
  const [saving, setSaving] = useState(false);
  const [saveError, setSaveError] = useState<string | null>(null);
  /** 删除的二次确认：点击第一下只切换确认态，切页 / Esc / 改草稿都会复位。 */
  const [confirmingDelete, setConfirmingDelete] = useState(false);
  /** 基准按 id 固定：后台单行刷新或补全改标题都不该让 dirty 跳变。 */
  const baselineRef = useRef({ id: capture.id, values: draft });
  if (baselineRef.current.id !== capture.id) {
    baselineRef.current = { id: capture.id, values: draftFromCapture(capture, null) };
  }
  const dirty = isCaptureDraftDirty(draft, baselineRef.current.values);

  useEffect(() => {
    if (body?.id !== capture.id) return;
    const nextBody = body.body ?? "";
    baselineRef.current.values = { ...baselineRef.current.values, body: nextBody };
    setDraft((current) => ({ ...current, body: nextBody }));
  }, [body?.body, body?.id, capture.id]);

  // 有未保存的修改就不该停在删除确认态：真删下去草稿会跟着记录一起消失。
  useEffect(() => {
    if (dirty) setConfirmingDelete(false);
  }, [dirty]);

  const { back } = useNavigation();
  const confirm = useConfirm();

  const requestBack = useCallback(() => {
    back();
  }, [back]);

  /**
   * 后退 / 前进 / 面包屑都会先落到这里：保存中直接拦下，草稿有改动先问一句。
   * 守卫可以异步——弹层要点完才回答，取消时栈不动，详情与草稿都留在原地。
   */
  useNavigationGuard(async () => {
    if (saving) return false;
    setConfirmingDelete(false);
    if (!dirty) return true;
    return confirm({
      title: "放弃未保存的修改？",
      description: "标题、摘要、备注或正文有改动还没保存，离开详情后这些修改会丢失。",
      confirmLabel: "放弃并离开",
      cancelLabel: "继续编辑",
      tone: "destructive",
    });
  });

  const save = useCallback(async () => {
    if (!dirty || saving || bodyLoading) return;
    setSaving(true);
    setSaveError(null);
    try {
      const latest = await getCapture(capture.id);
      const baseline = baselineRef.current.values;
      const normalize = (value: string | null) => (value ?? "").trim();
      // 保存是整行覆盖：后台补全若已改过标题/摘要，先让用户决定是否覆盖。
      if (
        normalize(latest.title) !== normalize(baseline.title) ||
        normalize(latest.summary) !== normalize(baseline.summary)
      ) {
        const overwrite = await confirm({
          title: "后台更新过这条随记",
          description: "标题或摘要已经在后台被更新，保存会用当前编辑覆盖它。",
          confirmLabel: "覆盖保存",
          cancelLabel: "取消保存",
        });
        if (!overwrite) return;
      }
      const bodyValue = capture.kind === "note" ? draft.body : (latest.body ?? "");
      const updated = await updateCapture({
        ...toUpdateCaptureInput(latest, bodyValue),
        title: draft.title.trim() || null,
        summary: draft.summary.trim() || null,
        note: draft.note.trim() || null,
      });
      updateBody({
        id: updated.id,
        kind: updated.kind,
        url: updated.url,
        body: updated.body,
      });
      const nextValues = draftFromCapture(updated, updated.body);
      baselineRef.current = { id: updated.id, values: nextValues };
      setDraft(nextValues);
      onSaved(updated);
    } catch (saveError) {
      setSaveError(saveError instanceof Error ? saveError.message : "保存失败，请重试。");
    } finally {
      setSaving(false);
    }
  }, [bodyLoading, capture.id, capture.kind, confirm, dirty, draft, onSaved, saving, updateBody]);

  const discard = useCallback(() => {
    setDraft(baselineRef.current.values);
    setSaveError(null);
  }, []);

  /**
   * `save` 依赖草稿，每敲一个字都会换新；顶栏按钮用 ref 转一道，
   * 这样动作元素只在 dirty / saving / bodyLoading 变化时才重建，
   * 不会让顶栏跟着每次输入重新注册一遍。
   */
  const saveRef = useRef(save);
  useEffect(() => {
    saveRef.current = save;
  }, [save]);

  /** 顶栏右侧主操作：只有草稿脏了才出现，保存与放弃都只留在这一处。 */
  const toolbarActions = useMemo(
    () =>
      dirty ? (
        <>
          <Button variant="ghost" size="sm" disabled={saving} onClick={discard}>
            放弃
          </Button>
          <Button size="sm" disabled={saving || bodyLoading} onClick={() => void saveRef.current()}>
            {saving ? "保存中…" : "保存"}
          </Button>
        </>
      ) : null,
    [bodyLoading, discard, dirty, saving],
  );

  // 压住底下的列表页：标题取自已保存的摘要，草稿里的改动保存后才反映到顶栏。
  useToolbarSlot({
    title: getCaptureLabel(capture),
    actions: toolbarActions,
    layer: 1,
  });

  useEffect(() => {
    function handleShortcut(event: KeyboardEvent) {
      if (event.key === "Escape") {
        event.preventDefault();
        // 先撤掉删除确认，再按下一次才离开详情，避免一下 Esc 既取消又跳走。
        if (confirmingDelete) {
          setConfirmingDelete(false);
          return;
        }
        requestBack();
        return;
      }
      if ((event.metaKey || event.ctrlKey) && event.key.toLowerCase() === "s") {
        event.preventDefault();
        void save();
      }
    }

    window.addEventListener("keydown", handleShortcut);
    return () => window.removeEventListener("keydown", handleShortcut);
  }, [confirmingDelete, requestBack, save]);

  return (
    <div className="min-h-0 flex-1 overflow-y-auto">
      <article className="mx-auto max-w-3xl px-5 py-5 sm:px-7">
        {/* 返回与保存都在顶栏：这一段只留类型、更新时间与原链接入口。 */}
        <header className="flex flex-wrap items-center gap-2 border-b border-border pb-3">
          <span className="font-mono text-xs text-muted-foreground">
            {kindLabels[capture.kind]} · 更新于 {formatDate(capture.updatedAt)}
          </span>
          {capture.url ? (
            <Button className="ml-auto" size="sm" variant="outline" onClick={onOpenLink}>
              打开原链接
            </Button>
          ) : null}
        </header>

        {error || saveError || bodyError ? (
          <p className="mt-4 callout callout-error px-4 py-3 text-sm text-destructive" role="alert">
            {saveError ?? error ?? bodyError}
          </p>
        ) : null}

        {capture.kind === "link" ? (
          <EnrichStatus
            capture={capture}
            busy={enrichBusy}
            onRetry={onRetryEnrich}
            onOpenLogin={onOpenLogin}
          />
        ) : null}

        <div className="mt-6 space-y-5">
          <Field label="标题">
            <Input
              value={draft.title}
              aria-label="标题"
              onChange={(event) =>
                setDraft((current) => ({ ...current, title: event.target.value }))
              }
            />
          </Field>

          <Field label="摘要">
            <Textarea
              value={draft.summary}
              aria-label="摘要"
              rows={3}
              onChange={(event) =>
                setDraft((current) => ({ ...current, summary: event.target.value }))
              }
            />
            <p className="mt-1 text-xs text-muted-foreground">保存正文时会保留这里的摘要。</p>
          </Field>

          <Field label="备注">
            <Textarea
              value={draft.note}
              aria-label="备注"
              rows={4}
              onChange={(event) =>
                setDraft((current) => ({ ...current, note: event.target.value }))
              }
            />
          </Field>

          <Field label="正文">
            {capture.kind === "note" ? (
              <Textarea
                value={draft.body}
                aria-label="正文"
                rows={14}
                disabled={bodyLoading}
                onChange={(event) =>
                  setDraft((current) => ({ ...current, body: event.target.value }))
                }
              />
            ) : bodyLoading ? (
              <p className="text-sm text-muted-foreground" role="status">
                正在加载正文…
              </p>
            ) : body?.body?.trim() ? (
              <p className="rounded-md bg-background px-3 py-2.5 text-sm leading-7 whitespace-pre-wrap">
                {body.body}
              </p>
            ) : (
              <div className="space-y-2">
                <p className="text-sm text-muted-foreground">没有可显示的网页正文。</p>
                <Button
                  size="sm"
                  variant="outline"
                  disabled={bodyBusy}
                  onClick={() => void readWithBrowser()}
                >
                  {bodyBusy ? "正在读取…" : "读取网页正文"}
                </Button>
              </div>
            )}
            {capture.kind === "note" ? (
              <details className="mt-2">
                <summary className="cursor-pointer text-xs text-muted-foreground">预览正文</summary>
                <Markdown className="mt-2" source={draft.body} baseUrl={capture.url ?? ""} />
              </details>
            ) : null}
            {notice ? (
              <p className="mt-2 text-xs leading-5 text-muted-foreground">{notice}</p>
            ) : null}
          </Field>

          {capture.url ? (
            <Field label="URL">
              <p className="font-mono text-xs break-all text-muted-foreground">{capture.url}</p>
            </Field>
          ) : null}
          <Field label="来源">
            <p className="font-mono text-xs text-muted-foreground">{capture.source}</p>
          </Field>
          <Field label="标题来源">
            <p className="font-mono text-xs text-muted-foreground">
              {capture.labelSource ? labelSourceLabels[capture.labelSource] : "未知"}
            </p>
          </Field>
        </div>

        <section className="mt-8 border-t border-border pt-5" aria-label="标签">
          <h3 className="text-xs font-medium text-muted-foreground">标签</h3>
          <div className="mt-2 flex flex-wrap gap-1.5">
            {tags.map((tag) => {
              const active = selectedTags.some((selectedTag) => selectedTag.id === tag.id);
              return (
                <button
                  key={tag.id}
                  className={`h-7 rounded-md border px-2 text-xs transition-colors ${
                    active
                      ? "border-link/50 text-link"
                      : "border-border text-muted-foreground hover:border-foreground/30 hover:text-foreground"
                  }`}
                  type="button"
                  aria-pressed={active}
                  disabled={tagSaving}
                  onClick={() => onToggleTag(tag.id)}
                >
                  {tag.name}
                </button>
              );
            })}
            {tags.length === 0 ? (
              <span className="text-sm text-muted-foreground">还没有标签</span>
            ) : null}
          </div>
          <form className="mt-3 flex max-w-sm gap-2" onSubmit={onAddTag}>
            <Input
              value={newTagName}
              aria-label="新建标签"
              placeholder="新建标签"
              maxLength={128}
              onChange={(event) => onNewTagNameChange(event.target.value)}
            />
            <Button
              variant="outline"
              size="sm"
              type="submit"
              disabled={!newTagName.trim() || tagSaving}
            >
              添加
            </Button>
          </form>
        </section>

        <section className="mt-8 flex flex-wrap items-center gap-3 border-t border-border pt-5">
          <div className="mr-auto">
            <h3 className="text-xs font-medium text-muted-foreground">归档</h3>
            <p className="mt-1 font-mono text-xs text-muted-foreground">
              {capture.archivedAt ? `归档于 ${formatDate(capture.archivedAt)}` : "未归档"}
            </p>
          </div>
          <Button
            size="sm"
            variant={capture.archivedAt ? "outline" : "default"}
            disabled={mutating || dirty}
            onClick={onToggleArchived}
          >
            {capture.archivedAt ? "取消归档" : "归档"}
          </Button>
        </section>

        <section className="mt-8 border-t border-border pt-5" aria-label="删除">
          <div className="flex flex-wrap items-center gap-3">
            <div className="mr-auto">
              <h3 className="text-xs font-medium text-muted-foreground">删除</h3>
              <p className="mt-1 text-xs leading-5 text-muted-foreground">
                删除后不可恢复；只想收起来请先归档。
              </p>
            </div>
            {confirmingDelete ? (
              <div className="flex items-center gap-2">
                <Button
                  size="sm"
                  variant="destructive"
                  disabled={mutating || dirty}
                  onClick={onDelete}
                >
                  {mutating ? "删除中…" : "确认删除"}
                </Button>
                <Button size="sm" variant="ghost" onClick={() => setConfirmingDelete(false)}>
                  取消
                </Button>
              </div>
            ) : (
              <Button
                size="sm"
                variant="destructive"
                disabled={mutating || dirty}
                onClick={() => setConfirmingDelete(true)}
              >
                删除这条
              </Button>
            )}
          </div>
        </section>
      </article>
    </div>
  );
}

function Field({ children, label }: { children: React.ReactNode; label: string }) {
  return (
    <section>
      <h3 className="mb-1.5 text-xs font-medium text-muted-foreground">{label}</h3>
      {children}
    </section>
  );
}

function EnrichStatus({
  capture,
  busy,
  onRetry,
  onOpenLogin,
}: {
  capture: CaptureSummary;
  busy: boolean;
  onRetry: () => void;
  onOpenLogin: () => void;
}) {
  if (capture.enrichState === "need_login") {
    return (
      <div className="callout callout-warning mt-5 px-3.5 py-3">
        <p className="text-sm">这个站点需要登录或通过验证</p>
        <p className="mt-1 text-xs leading-5 text-muted-foreground">
          登录窗口使用独立会话，和主窗口互不影响；登录状态只留在本机，不写进数据库。登录或通过验证后关掉窗口，会自动重试一次。
        </p>
        <div className="mt-2.5 flex flex-wrap gap-2">
          <Button size="sm" onClick={onOpenLogin}>
            打开登录窗口
          </Button>
          <Button size="sm" variant="outline" disabled={busy} onClick={onRetry}>
            {busy ? "重试中…" : "重试"}
          </Button>
        </div>
      </div>
    );
  }
  if (capture.enrichState === "failed") {
    return (
      <div className="callout callout-warning mt-5 px-3.5 py-3">
        <p className="text-sm">未能抓取 · 可重试</p>
        <p className="mt-1 text-xs leading-5 text-muted-foreground">
          当前标题仍是链接推导值。站点可能需要登录、超时，或页面本身不给标题。
        </p>
        <Button className="mt-2.5" size="sm" variant="outline" disabled={busy} onClick={onRetry}>
          {busy ? "重试中…" : "重试"}
        </Button>
      </div>
    );
  }
  if (capture.enrichState === "pending") {
    return (
      <p className="mt-5 font-mono text-xs text-muted-foreground" role="status">
        正在后台抓取标题…
      </p>
    );
  }
  return (
    <div className="mt-5 flex flex-wrap items-center gap-x-3 gap-y-1 font-mono text-xs text-muted-foreground">
      <span>标题来源：{capture.labelSource ? labelSourceLabels[capture.labelSource] : "未知"}</span>
      {capture.labelSource === "url" ? (
        <Button size="sm" variant="ghost" disabled={busy} onClick={onRetry}>
          {busy ? "抓取中…" : "重新抓取"}
        </Button>
      ) : null}
    </div>
  );
}

export default CaptureDetailPage;
