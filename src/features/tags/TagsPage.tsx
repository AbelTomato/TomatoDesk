import { useCallback, useEffect, useMemo, useState } from "react";

import { Button, Input, Panel } from "../../components/ui";
import {
  deleteTag,
  listTagsWithCounts,
  mergeTags,
  renameTag,
  type TagWithCount,
} from "../../lib/api";
import { onCapturesChanged } from "../../lib/events";
import { sortTagCounts } from "../captures/shared";
import { filterTags, findTagByName, mergeTargets } from "./shared";

interface TagsPageProps {
  /** 点卡片：切到随手记并带上这个标签的筛选。 */
  onOpenTag: (tagId: string) => void;
  /** 空态引导：去随手记给记录打标签。 */
  onOpenCaptures: () => void;
}

/** 卡片展开后的状态：菜单、改名、选合并目标、删前确认。 */
type CardMode = "menu" | "rename" | "merge" | "delete";

/** 标签索引页：卡片墙 + 就地管理，点卡片跳回随手记按标签筛选。 */
function TagsPage({ onOpenTag, onOpenCaptures }: TagsPageProps) {
  const [tags, setTags] = useState<TagWithCount[]>([]);
  const [query, setQuery] = useState("");
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  /** 同一时间只展开一张卡片，避免多块操作面板同时占位。 */
  const [openId, setOpenId] = useState<string | null>(null);
  const [mode, setMode] = useState<CardMode>("menu");
  const [draftName, setDraftName] = useState("");
  const [mergeTargetId, setMergeTargetId] = useState("");
  /** 改名撞名时提示可以合并到哪一个。 */
  const [conflict, setConflict] = useState<TagWithCount | null>(null);
  const [busy, setBusy] = useState(false);

  const load = useCallback(async () => {
    setError(null);
    try {
      setTags(sortTagCounts(await listTagsWithCounts()));
    } catch (loadError) {
      setError(loadError instanceof Error ? loadError.message : "加载标签失败，请重试。");
    } finally {
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    void load();
  }, [load]);

  // 在随手记里打标签、删记录都会改动计数，回到这页时数字必须是最新的。
  useEffect(() => onCapturesChanged(() => void load()), [load]);

  const visibleTags = useMemo(() => filterTags(tags, query), [query, tags]);

  function closeCard() {
    setOpenId(null);
    setMode("menu");
    setConflict(null);
  }

  function toggleCard(tag: TagWithCount) {
    if (openId === tag.id) {
      closeCard();
      return;
    }
    setOpenId(tag.id);
    setMode("menu");
    setConflict(null);
    setError(null);
  }

  function startRename(tag: TagWithCount) {
    setOpenId(tag.id);
    setMode("rename");
    setDraftName(tag.name);
    setConflict(null);
  }

  async function submitRename(tag: TagWithCount) {
    const name = draftName.trim();
    if (!name || busy) return;
    if (name === tag.name) {
      closeCard();
      return;
    }
    // 先在本地判重：撞名不是失败，而是提示「另一个标签已经有这个名字」，
    // 不必为一次必然失败的改名打一次往返；后端仍会兜住并发改名。
    const conflictTag = findTagByName(tags, name, tag.id);
    if (conflictTag) {
      setConflict(conflictTag);
      return;
    }
    setBusy(true);
    setError(null);
    setConflict(null);
    try {
      const renamed = await renameTag(tag.id, name);
      setTags((current) =>
        sortTagCounts(
          current.map((entry) =>
            entry.id === renamed.id ? { ...entry, name: renamed.name } : entry,
          ),
        ),
      );
      closeCard();
    } catch (renameError) {
      setError(renameError instanceof Error ? renameError.message : "重命名失败，请重试。");
    } finally {
      setBusy(false);
    }
  }

  async function applyMerge(tag: TagWithCount, toId: string) {
    if (!toId || toId === tag.id || busy) return;
    setBusy(true);
    setError(null);
    try {
      setTags(sortTagCounts(await mergeTags(tag.id, toId)));
      closeCard();
    } catch (mergeError) {
      setError(mergeError instanceof Error ? mergeError.message : "合并标签失败，请重试。");
    } finally {
      setBusy(false);
    }
  }

  async function confirmDelete(tag: TagWithCount) {
    if (busy) return;
    setBusy(true);
    setError(null);
    try {
      // 删除后停在原页：卡片消失、计数与随手记的筛选带都会跟着刷新。
      setTags(sortTagCounts(await deleteTag(tag.id)));
      closeCard();
    } catch (deleteError) {
      setError(deleteError instanceof Error ? deleteError.message : "删除标签失败，请重试。");
    } finally {
      setBusy(false);
    }
  }

  return (
    <div className="flex min-h-0 flex-1 flex-col">
      <header className="border-b border-border px-5 py-4 sm:px-7">
        <div className="flex flex-wrap items-baseline justify-between gap-3">
          <div className="flex items-baseline gap-3">
            <h2 className="text-lg font-bold tracking-tight">标签</h2>
            <span className="font-mono text-xs text-muted-foreground">
              {loading ? "加载中…" : `${tags.length} 个标签`}
            </span>
          </div>
          <div className="flex min-w-0 flex-1 items-center justify-end gap-2 sm:max-w-md">
            <label className="relative min-w-0 flex-1">
              <span className="sr-only">过滤标签</span>
              <Input
                type="search"
                value={query}
                placeholder="过滤标签"
                className="bg-transparent"
                onChange={(event) => setQuery(event.target.value)}
              />
            </label>
            <Button variant="ghost" size="sm" onClick={() => void load()}>
              刷新
            </Button>
          </div>
        </div>
        <p className="mt-1 text-sm text-muted-foreground">
          标签是随手记的横向索引，点卡片回到随手记查看这一类的全部记录。
        </p>
      </header>

      {error ? (
        <p className="callout callout-error border-b border-border px-5 py-2.5 text-sm text-destructive sm:px-7">
          {error}
        </p>
      ) : null}

      <div className="min-h-0 flex-1 overflow-y-auto px-5 py-5 sm:px-7">
        {loading ? (
          <div
            className="grid gap-3 sm:grid-cols-2 xl:grid-cols-3"
            role="status"
            aria-label="正在加载标签"
          >
            {Array.from({ length: 6 }).map((_, index) => (
              <div key={index} className="rounded-xl border border-border bg-card p-4" aria-hidden>
                <div className="h-3.5 w-1/3 animate-pulse rounded bg-muted" />
                <div className="mt-2 h-3 w-1/5 animate-pulse rounded bg-muted/70" />
              </div>
            ))}
          </div>
        ) : null}

        {!loading && tags.length === 0 ? (
          <div className="py-12 text-center">
            <p className="text-sm">还没有标签</p>
            <p className="mx-auto mt-1 max-w-md text-sm leading-6 text-muted-foreground">
              在随手记详情里给记录打上标签，这里会按使用次数把它们排成索引。
            </p>
            <Button variant="outline" size="sm" className="mt-4" onClick={onOpenCaptures}>
              去随手记打标签
            </Button>
          </div>
        ) : null}

        {!loading && tags.length > 0 && visibleTags.length === 0 ? (
          <div className="py-12 text-center">
            <p className="text-sm">没有匹配「{query.trim()}」的标签</p>
            <Button variant="ghost" size="sm" className="mt-3" onClick={() => setQuery("")}>
              清除过滤
            </Button>
          </div>
        ) : null}

        {!loading && visibleTags.length > 0 ? (
          <div className="grid gap-3 sm:grid-cols-2 xl:grid-cols-3">
            {visibleTags.map((tag) => {
              const open = openId === tag.id;
              const targets = mergeTargets(tags, tag.id);
              return (
                <Panel key={tag.id} inset="md" className="flex flex-col">
                  <div className="flex items-start justify-between gap-3">
                    <button
                      type="button"
                      className="min-w-0 flex-1 rounded-md text-left outline-none focus-visible:ring-3 focus-visible:ring-ring/50"
                      aria-label={`查看标签 ${tag.name} 下的随手记`}
                      onClick={() => onOpenTag(tag.id)}
                    >
                      <span className="block truncate text-sm font-medium text-foreground">
                        {tag.name}
                      </span>
                      <span className="mt-1 block font-mono text-xs text-muted-foreground">
                        {tag.count} 条
                      </span>
                    </button>
                    <Button
                      variant="ghost"
                      size="icon"
                      aria-label={`管理标签 ${tag.name}`}
                      aria-expanded={open}
                      onClick={() => toggleCard(tag)}
                    >
                      ⋯
                    </Button>
                  </div>

                  {open ? (
                    <div className="mt-3 flex flex-col gap-2 border-t border-border pt-3">
                      {mode === "rename" ? (
                        <form
                          className="flex flex-col gap-2"
                          onSubmit={(event) => {
                            event.preventDefault();
                            void submitRename(tag);
                          }}
                        >
                          <Input
                            autoFocus
                            value={draftName}
                            aria-label={`重命名标签 ${tag.name}`}
                            onChange={(event) => {
                              setDraftName(event.target.value);
                              setConflict(null);
                            }}
                            onKeyDown={(event) => {
                              if (event.key === "Escape") closeCard();
                            }}
                          />
                          <div className="flex flex-wrap gap-2">
                            <Button size="sm" type="submit" disabled={busy || !draftName.trim()}>
                              保存
                            </Button>
                            <Button size="sm" variant="ghost" onClick={closeCard}>
                              取消
                            </Button>
                          </div>
                          {conflict ? (
                            <p className="text-xs leading-5 text-muted-foreground">
                              已存在同名标签「{conflict.name}」。
                              <button
                                type="button"
                                className="ml-1 font-medium text-link underline"
                                onClick={() => void applyMerge(tag, conflict.id)}
                              >
                                合并到它
                              </button>
                            </p>
                          ) : null}
                        </form>
                      ) : null}

                      {mode === "merge" ? (
                        <div className="flex flex-col gap-2">
                          <label className="text-xs text-muted-foreground">
                            合并到
                            <select
                              className="mt-1 h-8 w-full rounded-lg border border-input bg-transparent px-2 text-sm text-foreground outline-none focus-visible:ring-3 focus-visible:ring-ring/50"
                              value={mergeTargetId}
                              onChange={(event) => setMergeTargetId(event.target.value)}
                            >
                              <option value="">选择目标标签</option>
                              {targets.map((target) => (
                                <option key={target.id} value={target.id}>
                                  {target.name}（{target.count} 条）
                                </option>
                              ))}
                            </select>
                          </label>
                          <div className="flex flex-wrap gap-2">
                            <Button
                              size="sm"
                              disabled={busy || !mergeTargetId}
                              onClick={() => void applyMerge(tag, mergeTargetId)}
                            >
                              合并
                            </Button>
                            <Button size="sm" variant="ghost" onClick={closeCard}>
                              取消
                            </Button>
                          </div>
                          <p className="text-xs leading-5 text-muted-foreground">
                            合并后「{tag.name}」的记录会转到目标标签，原标签被删除。
                          </p>
                        </div>
                      ) : null}

                      {mode === "delete" ? (
                        <div className="flex flex-col gap-2">
                          <p className="text-sm text-foreground">删除标签「{tag.name}」？</p>
                          <p className="text-xs leading-5 text-muted-foreground">
                            {tag.count} 条随手记会失去这个标签，记录本身不受影响。
                          </p>
                          <div className="flex flex-wrap gap-2">
                            <Button
                              size="sm"
                              variant="destructive"
                              disabled={busy}
                              onClick={() => void confirmDelete(tag)}
                            >
                              确认删除
                            </Button>
                            <Button size="sm" variant="ghost" onClick={closeCard}>
                              取消
                            </Button>
                          </div>
                        </div>
                      ) : null}

                      {mode === "menu" ? (
                        <div className="flex flex-wrap gap-2">
                          <Button size="sm" variant="outline" onClick={() => startRename(tag)}>
                            重命名
                          </Button>
                          <Button
                            size="sm"
                            variant="outline"
                            disabled={targets.length === 0}
                            onClick={() => {
                              setMode("merge");
                              setMergeTargetId("");
                            }}
                          >
                            合并到…
                          </Button>
                          <Button size="sm" variant="destructive" onClick={() => setMode("delete")}>
                            删除
                          </Button>
                        </div>
                      ) : null}
                    </div>
                  ) : null}
                </Panel>
              );
            })}
          </div>
        ) : null}
      </div>
    </div>
  );
}

export default TagsPage;
