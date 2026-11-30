import { useEffect, useMemo, useState, type FormEvent, type ReactNode } from "react";

import { Button } from "../../components/ui";
import { cn } from "../../components/ui/cn";
import { createTag, deleteTag, mergeTags, renameTag, type TagWithCount } from "../../lib/api";
import { filterTags, findTagByName, mergeTargets } from "../tags/shared";

/** 行内 ⋯ 展开后的状态；窄栏不铺开表单，所有操作都收在浮层里。 */
type RowMode = "menu" | "rename" | "merge" | "delete";

interface TagRailProps {
  /** 已按使用次数降序排好。 */
  tags: TagWithCount[];
  /** 「全部」后面的数字：当前类型筛选下的记录总数。 */
  totalCount: number;
  selectedTagIds: string[];
  onTagIdsChange: (next: string[]) => void;
  /** 标签集合或计数被改动后，由页面重新拉一次列表。 */
  onChanged: () => void;
}

/**
 * 随记页的标签子栏：筛选、新建与就地管理都在这一列完成，不再跳到独立页面。
 *
 * 只做标签的读写，自身不持有列表状态——计数与筛选结果由页面统一的
 * `loadFirstPage` 刷新，避免两处各记一份。
 */
function TagRail({ tags, totalCount, selectedTagIds, onTagIdsChange, onChanged }: TagRailProps) {
  const [query, setQuery] = useState("");
  const [openId, setOpenId] = useState<string | null>(null);
  const [mode, setMode] = useState<RowMode>("menu");
  const [draftName, setDraftName] = useState("");
  const [mergeTargetId, setMergeTargetId] = useState("");
  const [conflict, setConflict] = useState<TagWithCount | null>(null);
  const [rowError, setRowError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [creating, setCreating] = useState(false);
  const [newName, setNewName] = useState("");
  const [createConflict, setCreateConflict] = useState<TagWithCount | null>(null);
  const [createError, setCreateError] = useState<string | null>(null);

  const selected = useMemo(() => new Set(selectedTagIds), [selectedTagIds]);
  const visibleTags = useMemo(() => filterTags(tags, query), [query, tags]);

  function closeRow() {
    setOpenId(null);
    setMode("menu");
    setConflict(null);
    setRowError(null);
  }

  // 浮层开着时点别处就收起：它压在列表上，不收会一直挡住下面的标签。
  useEffect(() => {
    if (!openId) return;
    function onPointerDown(event: PointerEvent) {
      const target = event.target;
      if (!(target instanceof Element)) return;
      if (target.closest("[data-tag-row]")) return;
      setOpenId(null);
      setMode("menu");
      setConflict(null);
    }
    document.addEventListener("pointerdown", onPointerDown);
    return () => document.removeEventListener("pointerdown", onPointerDown);
  }, [openId]);

  /** 单击单选；Cmd/Ctrl 点击叠加为 AND 多选；再点一次取消。 */
  function selectTag(tagId: string, additive: boolean) {
    if (!additive) {
      onTagIdsChange(selected.has(tagId) && selectedTagIds.length === 1 ? [] : [tagId]);
      return;
    }
    onTagIdsChange(
      selected.has(tagId)
        ? selectedTagIds.filter((id) => id !== tagId)
        : [...selectedTagIds, tagId],
    );
  }

  function toggleRow(tag: TagWithCount) {
    if (openId === tag.id) {
      closeRow();
      return;
    }
    setOpenId(tag.id);
    setMode("menu");
    setConflict(null);
    setRowError(null);
  }

  function startRename(tag: TagWithCount) {
    setMode("rename");
    setDraftName(tag.name);
    setConflict(null);
  }

  async function submitRename(tag: TagWithCount) {
    const name = draftName.trim();
    if (!name || busy) return;
    if (name === tag.name) {
      closeRow();
      return;
    }
    // 本地先判重：撞名不是失败，而是提示「另一个标签已经有这个名字」，不必打一次必然失败的往返。
    const conflictTag = findTagByName(tags, name, tag.id);
    if (conflictTag) {
      setConflict(conflictTag);
      return;
    }
    setBusy(true);
    setRowError(null);
    try {
      await renameTag(tag.id, name);
      closeRow();
      onChanged();
    } catch (renameError) {
      setRowError(renameError instanceof Error ? renameError.message : "重命名失败，请重试。");
    } finally {
      setBusy(false);
    }
  }

  async function applyMerge(tag: TagWithCount, toId: string) {
    if (!toId || toId === tag.id || busy) return;
    setBusy(true);
    setRowError(null);
    try {
      await mergeTags(tag.id, toId);
      // 原标签消失：选中的是它时改指向目标标签，避免筛选条件指向一个不存在的 id。
      onTagIdsChange([...new Set(selectedTagIds.map((id) => (id === tag.id ? toId : id)))]);
      closeRow();
      onChanged();
    } catch (mergeError) {
      setRowError(mergeError instanceof Error ? mergeError.message : "合并标签失败，请重试。");
    } finally {
      setBusy(false);
    }
  }

  /** 删除就地两步确认：选中态的按钮文案换成「确认删除」才真的删。 */
  async function confirmDelete(tag: TagWithCount) {
    if (busy) return;
    setBusy(true);
    setRowError(null);
    try {
      await deleteTag(tag.id);
      onTagIdsChange(selectedTagIds.filter((id) => id !== tag.id));
      closeRow();
      onChanged();
    } catch (deleteError) {
      setRowError(deleteError instanceof Error ? deleteError.message : "删除标签失败，请重试。");
    } finally {
      setBusy(false);
    }
  }

  /** 子栏新建只建空标签，不绑定当前记录：绑定发生在概览或详情里。 */
  async function submitCreate(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const name = newName.trim();
    if (!name || busy) return;
    const existing = findTagByName(tags, name, "");
    if (existing) {
      setCreateConflict(existing);
      return;
    }
    setBusy(true);
    setCreateError(null);
    try {
      await createTag({ name, color: null });
      setNewName("");
      setCreating(false);
      setCreateConflict(null);
      onChanged();
    } catch (createError) {
      setCreateError(createError instanceof Error ? createError.message : "创建标签失败，请重试。");
    } finally {
      setBusy(false);
    }
  }

  return (
    <aside
      className="hidden w-44 shrink-0 flex-col overflow-hidden border-r border-border lg:flex"
      aria-label="标签"
    >
      <div className="px-2 py-2">
        <input
          className="h-7 w-full rounded-md border border-input bg-transparent px-2 text-xs outline-none transition placeholder:text-muted-foreground focus-visible:ring-3 focus-visible:ring-ring/50"
          type="search"
          value={query}
          placeholder="过滤标签"
          aria-label="过滤标签"
          onChange={(event) => setQuery(event.target.value)}
        />
      </div>

      <div className="min-h-0 flex-1 overflow-y-auto px-1.5 pb-20">
        <button
          type="button"
          aria-pressed={selectedTagIds.length === 0}
          onClick={() => onTagIdsChange([])}
          className={cn(
            "flex h-8 w-full items-center gap-1.5 rounded-md px-2 text-left text-sm transition-colors",
            "focus-visible:ring-3 focus-visible:ring-ring/50 outline-none",
            selectedTagIds.length === 0
              ? "bg-accent/60 font-medium text-foreground"
              : "text-muted-foreground hover:bg-accent/60 hover:text-foreground",
          )}
        >
          <span className="min-w-0 flex-1 truncate">全部</span>
          <span className="font-mono text-[11px]">{totalCount}</span>
        </button>

        {visibleTags.length === 0 && tags.length > 0 ? (
          <button
            type="button"
            className="mt-2 w-full rounded-md px-2 py-1.5 text-left text-xs text-muted-foreground hover:text-foreground"
            onClick={() => setQuery("")}
          >
            没有匹配「{query.trim()}」的标签
          </button>
        ) : null}

        {visibleTags.map((tag) => {
          const isSelected = selected.has(tag.id);
          const open = openId === tag.id;
          const targets = mergeTargets(tags, tag.id);
          return (
            <div key={tag.id} className="relative" data-tag-row={tag.id}>
              <div className="group flex items-center">
                <button
                  type="button"
                  aria-pressed={isSelected}
                  onClick={(event) => selectTag(tag.id, event.metaKey || event.ctrlKey)}
                  className={cn(
                    "flex h-8 min-w-0 flex-1 items-center gap-1.5 rounded-md px-2 text-left text-sm transition-colors",
                    "focus-visible:ring-3 focus-visible:ring-ring/50 outline-none",
                    isSelected
                      ? "bg-accent/60 font-medium text-foreground"
                      : "text-muted-foreground hover:bg-accent/60 hover:text-foreground",
                  )}
                >
                  <span className="min-w-0 flex-1 truncate">{tag.name}</span>
                  <span className="font-mono text-[11px]">{tag.count}</span>
                </button>
                <button
                  type="button"
                  aria-label={`管理标签 ${tag.name}`}
                  aria-expanded={open}
                  onClick={() => toggleRow(tag)}
                  className="ml-0.5 rounded px-1 text-sm text-muted-foreground opacity-0 transition-opacity group-hover:opacity-100 focus-visible:opacity-100 focus-visible:ring-3 focus-visible:ring-ring/50 outline-none"
                >
                  ⋯
                </button>
              </div>

              {open ? (
                <div className="absolute top-full right-0 z-20 mt-0.5 w-full rounded-lg border border-border bg-card p-1.5 shadow-lg">
                  {mode === "menu" ? (
                    <div className="flex flex-col">
                      <RailAction onClick={() => startRename(tag)}>重命名</RailAction>
                      <RailAction
                        disabled={targets.length === 0}
                        onClick={() => {
                          setMode("merge");
                          setMergeTargetId("");
                        }}
                      >
                        合并到…
                      </RailAction>
                      <RailAction destructive onClick={() => setMode("delete")}>
                        删除
                      </RailAction>
                    </div>
                  ) : null}

                  {mode === "rename" ? (
                    <form
                      className="flex flex-col gap-1.5"
                      onSubmit={(event) => {
                        event.preventDefault();
                        void submitRename(tag);
                      }}
                    >
                      <input
                        autoFocus
                        className="h-7 w-full rounded-md border border-input bg-transparent px-2 text-sm outline-none focus-visible:ring-3 focus-visible:ring-ring/50"
                        value={draftName}
                        aria-label={`重命名标签 ${tag.name}`}
                        onChange={(event) => {
                          setDraftName(event.target.value);
                          setConflict(null);
                        }}
                        onKeyDown={(event) => {
                          if (event.key === "Escape") closeRow();
                        }}
                      />
                      <div className="flex gap-1.5">
                        <Button size="sm" type="submit" disabled={busy || !draftName.trim()}>
                          保存
                        </Button>
                        <Button size="sm" variant="ghost" onClick={closeRow}>
                          取消
                        </Button>
                      </div>
                      {conflict ? (
                        <p className="text-[11px] leading-4 text-muted-foreground">
                          已存在「{conflict.name}」。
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
                    <div className="flex flex-col gap-1.5">
                      <select
                        className="h-7 w-full rounded-md border border-input bg-transparent px-1 text-xs text-foreground outline-none focus-visible:ring-3 focus-visible:ring-ring/50"
                        value={mergeTargetId}
                        aria-label="合并到"
                        onChange={(event) => setMergeTargetId(event.target.value)}
                      >
                        <option value="">合并到…</option>
                        {targets.map((target) => (
                          <option key={target.id} value={target.id}>
                            {target.name}（{target.count}）
                          </option>
                        ))}
                      </select>
                      <div className="flex gap-1.5">
                        <Button
                          size="sm"
                          disabled={busy || !mergeTargetId}
                          onClick={() => void applyMerge(tag, mergeTargetId)}
                        >
                          合并
                        </Button>
                        <Button size="sm" variant="ghost" onClick={closeRow}>
                          取消
                        </Button>
                      </div>
                    </div>
                  ) : null}

                  {mode === "delete" ? (
                    <div className="flex flex-col gap-1.5">
                      <p className="text-xs leading-4 text-foreground">
                        删除「{tag.name}」？
                        <span className="block text-[11px] text-muted-foreground">
                          {tag.count} 条记录会失去这个标签。
                        </span>
                      </p>
                      <div className="flex gap-1.5">
                        <Button
                          size="sm"
                          variant="destructive"
                          disabled={busy}
                          onClick={() => void confirmDelete(tag)}
                        >
                          确认删除
                        </Button>
                        <Button size="sm" variant="ghost" onClick={closeRow}>
                          取消
                        </Button>
                      </div>
                    </div>
                  ) : null}

                  {rowError ? (
                    <p className="mt-1 text-[11px] leading-4 text-destructive">{rowError}</p>
                  ) : null}
                </div>
              ) : null}
            </div>
          );
        })}
      </div>

      <div className="border-t border-border p-1.5">
        {creating ? (
          <form className="flex flex-col gap-1.5" onSubmit={(event) => void submitCreate(event)}>
            <input
              autoFocus
              className="h-7 w-full rounded-md border border-input bg-transparent px-2 text-sm outline-none placeholder:text-muted-foreground focus-visible:ring-3 focus-visible:ring-ring/50"
              value={newName}
              placeholder="新标签名"
              aria-label="新标签名"
              onChange={(event) => {
                setNewName(event.target.value);
                setCreateConflict(null);
              }}
              onKeyDown={(event) => {
                if (event.key !== "Escape") return;
                setCreating(false);
                setNewName("");
                setCreateConflict(null);
              }}
            />
            <div className="flex gap-1.5">
              <Button size="sm" type="submit" disabled={busy || !newName.trim()}>
                新建
              </Button>
              <Button
                size="sm"
                variant="ghost"
                onClick={() => {
                  setCreating(false);
                  setNewName("");
                  setCreateConflict(null);
                  setCreateError(null);
                }}
              >
                取消
              </Button>
            </div>
            {createConflict ? (
              <p className="text-[11px] leading-4 text-muted-foreground">
                已存在「{createConflict.name}」。
                <button
                  type="button"
                  className="ml-1 font-medium text-link underline"
                  onClick={() => {
                    onTagIdsChange([createConflict.id]);
                    setCreating(false);
                    setNewName("");
                    setCreateConflict(null);
                  }}
                >
                  选中它
                </button>
              </p>
            ) : null}
            {createError ? (
              <p className="text-[11px] leading-4 text-destructive">{createError}</p>
            ) : null}
          </form>
        ) : (
          <button
            type="button"
            className="flex h-7 w-full items-center rounded-md px-2 text-left text-xs text-muted-foreground transition-colors hover:bg-accent/60 hover:text-foreground focus-visible:ring-3 focus-visible:ring-ring/50 outline-none"
            onClick={() => {
              setCreating(true);
              setCreateError(null);
            }}
          >
            ＋ 新建标签
          </button>
        )}
      </div>
    </aside>
  );
}

function RailAction({
  children,
  onClick,
  disabled = false,
  destructive = false,
}: {
  children: ReactNode;
  onClick: () => void;
  disabled?: boolean;
  destructive?: boolean;
}) {
  return (
    <button
      type="button"
      disabled={disabled}
      onClick={onClick}
      className={cn(
        "flex h-7 w-full items-center rounded-md px-2 text-left text-xs transition-colors focus-visible:ring-3 focus-visible:ring-ring/50 outline-none disabled:pointer-events-none disabled:opacity-50",
        destructive
          ? "text-destructive hover:bg-destructive/10"
          : "text-muted-foreground hover:bg-accent/60 hover:text-foreground",
      )}
    >
      {children}
    </button>
  );
}

export default TagRail;
