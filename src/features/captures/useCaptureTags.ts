import { useCallback, useEffect, useRef, useState } from "react";

import { createTag, getCaptureTags, setCaptureTags, type Tag } from "../../lib/api";

interface CaptureTagsHandlers {
  /** 保存成功后把最新标签回填到列表行，并按筛选情况决定是否重载。 */
  onSaved: (captureId: string, tags: Tag[]) => void;
  onError: (message: string | null) => void;
}

interface CaptureTagsResult {
  tags: Tag[];
  saving: boolean;
  /** 切换某个标签在这个记录上的去留。 */
  toggle: (tagId: string) => void;
  /** 新建标签并立刻绑到这条记录；成功返回 true，调用方据此清空输入框。 */
  attachNew: (name: string) => Promise<boolean>;
}

/**
 * 当前记录的标签读写。概览与详情共用同一条路径：都是先拿到最新关联，
 * 再整组写回，因此两边对同一条记录的标签状态不会分叉。
 */
export function useCaptureTags(
  captureId: string | null,
  handlers: CaptureTagsHandlers,
): CaptureTagsResult {
  const [tags, setTags] = useState<Tag[]>([]);
  const [saving, setSaving] = useState(false);
  /** 保存中的即时判断：`saving` 进依赖会让回调跟着重建，得不偿失。 */
  const savingRef = useRef(false);
  const handlersRef = useRef(handlers);

  useEffect(() => {
    handlersRef.current = handlers;
  });

  useEffect(() => {
    if (!captureId) {
      setTags([]);
      return;
    }
    let disposed = false;
    void getCaptureTags(captureId)
      .then((next) => {
        if (!disposed) setTags(next);
      })
      .catch(() => {
        if (!disposed) setTags([]);
      });
    return () => {
      disposed = true;
    };
  }, [captureId]);

  const save = useCallback(async (targetId: string, tagIds: string[]) => {
    savingRef.current = true;
    setSaving(true);
    handlersRef.current.onError(null);
    try {
      const saved = await setCaptureTags(targetId, tagIds);
      setTags(saved);
      handlersRef.current.onSaved(targetId, saved);
      return true;
    } catch (error) {
      handlersRef.current.onError(
        error instanceof Error ? error.message : "更新标签失败，请重试。",
      );
      return false;
    } finally {
      savingRef.current = false;
      setSaving(false);
    }
  }, []);

  const toggle = useCallback(
    (tagId: string) => {
      if (!captureId || savingRef.current) return;
      const ids = new Set(tags.map((tag) => tag.id));
      if (ids.has(tagId)) ids.delete(tagId);
      else ids.add(tagId);
      void save(captureId, [...ids]);
    },
    [captureId, save, tags],
  );

  const attachNew = useCallback(
    async (name: string) => {
      const trimmed = name.trim();
      if (!captureId || !trimmed || savingRef.current) return false;
      savingRef.current = true;
      setSaving(true);
      handlersRef.current.onError(null);
      try {
        const created = await createTag({ name: trimmed, color: null });
        const ids = [...new Set([...tags.map((tag) => tag.id), created.id])];
        const saved = await setCaptureTags(captureId, ids);
        setTags(saved);
        handlersRef.current.onSaved(captureId, saved);
        return true;
      } catch (error) {
        handlersRef.current.onError(
          error instanceof Error ? error.message : "创建标签失败，请重试。",
        );
        return false;
      } finally {
        savingRef.current = false;
        setSaving(false);
      }
    },
    [captureId, tags],
  );

  return { tags, saving, toggle, attachNew };
}
