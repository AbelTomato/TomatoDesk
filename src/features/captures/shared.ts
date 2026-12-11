import type { CaptureKind, CaptureSummary, LabelSource, TagRef, TagWithCount } from "../../lib/api";

const TAG_FILTER_LIMIT = 10;
const CAPTURE_TAG_PREVIEW_LIMIT = 3;

/** 首屏与翻页的批量大小。 */
export const CAPTURE_PAGE_SIZE = 50;
/** 搜索走 FTS，不分页，只给一个上限。 */
export const CAPTURE_SEARCH_LIMIT = 100;

export type ArchivedFilter = "active" | "archived" | "all";
export type KindFilter = "all" | CaptureKind;

export interface CaptureDraftValues {
  title: string;
  summary: string;
  note: string;
  body: string;
}

export function isCaptureDraftDirty(
  draft: CaptureDraftValues,
  original: CaptureDraftValues,
): boolean {
  return (
    draft.title !== original.title ||
    draft.summary !== original.summary ||
    draft.note !== original.note ||
    draft.body !== original.body
  );
}

export const kindLabels: Record<CaptureKind, string> = {
  note: "笔记",
  link: "链接",
};

/** 标题来源的人话说明；`manual` 表示用户自己改过，后台不会再覆盖。 */
export const labelSourceLabels: Record<LabelSource, string> = {
  url: "链接推导",
  clipboard: "剪贴板",
  http_meta: "网页元数据",
  site_api: "站点接口",
  webview: "内置浏览器",
  manual: "手动修改",
};

export type EnrichHint = {
  text: string;
  tone: "neutral" | "warning";
};

/** 列表行上的补全提示；正常状态不额外占位。 */
export function describeEnrichState(capture: CaptureSummary): EnrichHint | null {
  if (capture.kind !== "link") return null;
  switch (capture.enrichState) {
    case "pending":
      return { text: "抓取中", tone: "neutral" };
    case "need_login":
      return { text: "需要登录", tone: "warning" };
    case "failed":
      return { text: "未能抓取", tone: "warning" };
    default:
      return null;
  }
}

/** 列表与详情共用同一套标题回退顺序，避免两处显示不一致。 */
export function getCaptureLabel(capture: CaptureSummary) {
  return capture.title?.trim() || capture.summary?.trim() || capture.note?.trim() || capture.source;
}

export function describeCapture(capture: CaptureSummary) {
  if (capture.summary?.trim()) return capture.summary.trim();
  if (capture.note?.trim()) return capture.note.trim();
  return capture.url || capture.source;
}

export function sortTagCounts(tags: TagWithCount[]): TagWithCount[] {
  return [...tags].sort(
    (left, right) =>
      right.count - left.count ||
      left.name.localeCompare(right.name, "zh-CN") ||
      left.id.localeCompare(right.id),
  );
}

export function visibleTagCounts(
  tags: TagWithCount[],
  expanded: boolean,
  selectedIds: ReadonlySet<string> = new Set(),
): TagWithCount[] {
  const sorted = sortTagCounts(tags);
  if (expanded || sorted.length <= TAG_FILTER_LIMIT) return sorted;
  const visibleIds = new Set(sorted.slice(0, TAG_FILTER_LIMIT).map((tag) => tag.id));
  for (const tag of sorted) {
    if (selectedIds.has(tag.id)) visibleIds.add(tag.id);
  }
  return sorted.filter((tag) => visibleIds.has(tag.id));
}

export function captureTagPreview(tags: TagRef[]): { visible: TagRef[]; overflow: number } {
  return {
    visible: tags.slice(0, CAPTURE_TAG_PREVIEW_LIMIT),
    overflow: Math.max(0, tags.length - CAPTURE_TAG_PREVIEW_LIMIT),
  };
}

export function toggleCaptureSelection(
  selectedIds: ReadonlySet<string>,
  id: string,
  visibleIds: string[],
  anchorId: string | null,
  extendRange: boolean,
): { selectedIds: Set<string>; anchorId: string | null } {
  const anchorIndex = anchorId ? visibleIds.indexOf(anchorId) : -1;
  const targetIndex = visibleIds.indexOf(id);
  if (extendRange && anchorIndex >= 0 && targetIndex >= 0) {
    const start = Math.min(anchorIndex, targetIndex);
    const end = Math.max(anchorIndex, targetIndex);
    return { selectedIds: new Set(visibleIds.slice(start, end + 1)), anchorId };
  }

  const next = new Set(selectedIds);
  if (next.has(id)) next.delete(id);
  else next.add(id);
  return { selectedIds: next, anchorId: id };
}

export function selectLoadedCaptures(visibleIds: string[]): Set<string> {
  return new Set(visibleIds);
}
