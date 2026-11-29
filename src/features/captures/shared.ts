import type { CaptureKind, CaptureSummary, LabelSource } from "../../lib/api";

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
