/**
 * 随手记：列表 / 详情 / 正文补全 / 归档 / 导出之外的一切读写，以及随手记窗口的动作。
 */

import { call, preview } from "./client";
import type { TagRef } from "./tags";

export type CaptureKind = "note" | "link";
export type CaptureSort = "updated" | "created";

/** 标题来源：可信度从低到高，后台补全只能向上升级。 */
export type LabelSource = "url" | "clipboard" | "http_meta" | "site_api" | "webview" | "manual";

/** 补全状态：失败与「需要登录」都要在界面上可见，不能静默退回兜底值。 */
export type EnrichState = "skipped" | "pending" | "resolved" | "failed" | "need_login";

/** 列表行：不含正文，首屏只传索引字段。 */
export interface CaptureSummary {
  id: string;
  kind: CaptureKind;
  source: string;
  url: string | null;
  title: string | null;
  summary: string | null;
  note: string | null;
  /** 挂在某个仓库下时指向该仓库。 */
  repoId: string | null;
  /** 归档时间；null 表示未归档。 */
  archivedAt: string | null;
  /** 标题的来源；笔记类为 null。 */
  labelSource: LabelSource | null;
  enrichState: EnrichState;
  /** 列表行的标签，按名字排序；筛选带与行内 chip 共用这份数据。 */
  tags: TagRef[];
  createdAt: string;
  updatedAt: string;
}

export interface Capture extends CaptureSummary {
  body: string | null;
  /** 最近一次尝试补全的时间；从未尝试时为 null。 */
  enrichAttemptedAt: string | null;
  enrichFailures: number;
}

export interface CapturePage {
  captures: CaptureSummary[];
  nextCursor: string | null;
  hasMore: boolean;
}

export interface CapturePageInput {
  /** undefined / null 表示全部；false 只看未归档；true 只看已归档。 */
  archived?: boolean | null;
  kind?: CaptureKind | null;
  repoId?: string | null;
  /** 同时带有这些标签（AND）；空表示不筛。 */
  tagIds?: string[];
  sort?: CaptureSort;
  cursor?: string | null;
  limit?: number;
}

export interface CaptureCounts {
  all: number;
  active: number;
  archived: number;
}

export interface CaptureBody {
  id: string;
  kind: CaptureKind;
  url: string | null;
  body: string | null;
}

export interface CreateCaptureInput {
  kind: CaptureKind;
  source: string;
  url: string | null;
  title: string | null;
  summary: string | null;
  note: string | null;
  /** 完整正文；笔记类由调用方写入，链接类通常留空等回源抓取。 */
  body: string | null;
  repoId: string | null;
}

export interface QuickCaptureInput {
  value: string;
  note: string | null;
}

/** 更新只改内容；归档状态走 archive / restore，仓库关联在创建时确定。 */
export interface UpdateCaptureInput {
  id: string;
  kind: CaptureKind;
  source: string;
  url: string | null;
  title: string | null;
  summary: string | null;
  note: string | null;
  body: string;
}

/**
 * 列表行转成更新入参：后端拒绝未知字段，所以只挑 DTO 里的字段，
 * 不能直接展开 `CaptureSummary`（会带上 createdAt / updatedAt / repoId / archivedAt）。
 */
export function toUpdateCaptureInput(capture: CaptureSummary, body: string): UpdateCaptureInput {
  return {
    id: capture.id,
    kind: capture.kind,
    source: capture.source,
    url: capture.url,
    title: capture.title,
    summary: capture.summary,
    note: capture.note,
    body,
  };
}

export function createCapture(input: CreateCaptureInput): Promise<Capture> {
  return call("create_capture", { input });
}

export function captureFromClipboard(input: QuickCaptureInput): Promise<Capture> {
  return call("capture_from_clipboard", { input });
}

export function dismissCapture(): Promise<void> {
  return call<void>("dismiss_capture");
}

/** 保存成功后收起随手记窗口，并通知主窗口刷新列表与角标。 */
export function finishCapture(): Promise<void> {
  return call<void>("finish_capture");
}

export function openCapture(): Promise<void> {
  return call<void>("open_capture");
}

/** 详情页保存前会重读一次最新记录，预览模式也要能走通。 */
export async function getCapture(id: string): Promise<Capture> {
  const mocked = await preview((data) => data.captureFor(id));
  return mocked ?? call("get_capture", { input: { id } });
}

export async function listCapturesPage(input: CapturePageInput): Promise<CapturePage> {
  const mocked = await preview((data) => data.pageFor(input));
  return mocked ?? call("list_captures_page", { input });
}

export async function countCaptures(kind?: CaptureKind): Promise<CaptureCounts> {
  const mocked = await preview((data) => data.counts);
  return mocked ?? call("count_captures", { input: kind ? { kind } : {} });
}

/** 详情正文按需加载：本地有就返回，链接类为空时会回源抓一次。 */
export async function getCaptureBody(id: string): Promise<CaptureBody> {
  const mocked = await preview((data) => data.bodyFor(id));
  return mocked ?? call("get_capture_body", { input: { id } });
}

/**
 * 用浏览器读全文：命令立刻返回当前正文，抓取在后台跑，
 * 结果通过 `capture-body-ready` / `capture-body-failed` 事件推回。
 */
export async function fetchCaptureBody(id: string): Promise<CaptureBody> {
  const mocked = await preview((data) => data.bodyFor(id));
  return mocked ?? call("fetch_capture_body", { input: { id } });
}

/** 详情保存是阶段 3 的主交互，预览模式接一份就地更新的 mock，避免走查时必报错。 */
export async function updateCapture(input: UpdateCaptureInput): Promise<Capture> {
  const mocked = await preview((data) => data.updateCaptureFor(input));
  return mocked ?? call("update_capture", { input });
}

export function archiveCapture(id: string): Promise<Capture> {
  return call("archive_capture", { input: { id } });
}

export function archiveCaptures(ids: string[], archived: boolean): Promise<number> {
  return call("archive_captures", { input: { ids, archived } });
}

/**
 * 硬删除，不可逆（没有回收站）。返回真正删掉的行数：
 * 另一端已经删掉的记录只少算，不会让整批失败。
 */
export function deleteCaptures(ids: string[]): Promise<{ deleted: number }> {
  return call("delete_captures", { input: { ids } });
}

export function restoreCapture(id: string): Promise<Capture> {
  return call("restore_capture", { input: { id } });
}

export async function searchCaptures(query: string): Promise<CaptureSummary[]> {
  const mocked = await preview((data) => data.search(query));
  return mocked ?? call("search_captures", { input: { query } });
}

/** 重新抓一次标题；返回时状态已改成 pending，结果通过事件推回来。 */
export function retryCaptureEnrich(id: string): Promise<Capture> {
  return call("retry_capture_enrich", { input: { id } });
}

/** 打开可见的登录窗口，用户自己登录；关窗后后端会自动重试一次。 */
export function openCaptureLogin(id: string): Promise<void> {
  return call<void>("open_capture_login", { input: { id } });
}

/** 打开某个站点的登录窗口建立抓取会话；不绑定任何随手记，关窗也不重试。 */
export function openSiteLogin(url: string): Promise<void> {
  return call<void>("open_site_login", { input: { url } });
}
