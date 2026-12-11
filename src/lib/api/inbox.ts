/**
 * 收件箱：消息、计数、批量动作与撤销、规则、已读回写队列。
 */

import { call, preview } from "./client";
import type { Task } from "./tasks";

export type InboxSourceKind = "github" | "email" | "rss" | "manual";
export type TriageOutcome = "dismissed" | "task" | "capture";

/** 收件箱状态轴：四个 Tab 互斥且穷尽，结果本身就是 Tab。 */
export type InboxTab = "pending" | "task" | "dismissed" | "all";

export interface InboxSource {
  id: string;
  kind: InboxSourceKind;
  name: string;
  enabled: boolean;
  lastSyncedAt: string | null;
  lastError: string | null;
  createdAt: string;
  updatedAt: string;
}

/** 一条收件箱消息：原文不可编辑，用户只能改已读与判断结果。 */
export interface InboxMessage {
  id: string;
  sourceId: string;
  externalId: string;
  /** mention / review_requested / assigned / ci_failed / release / mail */
  category: string;
  title: string;
  summary: string | null;
  body: string | null;
  url: string | null;
  /** 触发人 / 发件人。 */
  actor: string | null;
  occurredAt: string;
  /** 看过时间；不等于判断过。 */
  readAt: string | null;
  triagedAt: string | null;
  triageOutcome: TriageOutcome | null;
  triageRefId: string | null;
  /** `null` 是人处理的，`rule` 是规则自动处理的。 */
  triageBy: "rule" | null;
  relatedKind: string | null;
  relatedId: string | null;
}

export interface InboxPage {
  messages: InboxMessage[];
  nextCursor: string | null;
  hasMore: boolean;
  /** 当前筛选下的总条数，只用来给「选择全部 N 条」报数。 */
  total: number;
}

export interface InboxPageInput {
  /** 缺省为 `pending`（待处理）。 */
  tab?: InboxTab | null;
  unreadOnly?: boolean;
  category?: string | null;
  sourceId?: string | null;
  cursor?: string | null;
  limit?: number;
}

/** 计数只随来源与分类变化：切 Tab 时四个数字必须还能相加等于「全部」。 */
export interface InboxCountFilter {
  sourceId?: string | null;
  category?: string | null;
}

export interface InboxCounts {
  all: number;
  pending: number;
  task: number;
  dismissed: number;
  /** 与「只看未读」同一口径：`readAt` 为空，不要求未处理。 */
  unread: number;
}

/**
 * 批量动作：单条与批量走同一条命令，撤销就是它的反向。
 * 不再区分「一键处理」，动作本身才是唯一的入口。
 */
export type InboxAction = "read" | "unread" | "dismiss" | "task";

/** 「选择全部 N 条」用的筛选：与列表查询同一套条件，避免两处漂移。 */
export interface InboxScopeFilter {
  tab?: InboxTab | null;
  unreadOnly?: boolean;
  category?: string | null;
  sourceId?: string | null;
}

export interface ApplyInboxActionInput {
  action: InboxAction;
  /** 显式勾选的 id；与 `scope` 二选一。 */
  ids?: string[] | null;
  /** 跨页「选择全部」时由后端按筛选解析 id。 */
  scope?: InboxScopeFilter | null;
  /** `scope` 模式必填：与实际条数不符时不执行，返回值里带实际数字。 */
  expectedCount?: number | null;
}

export interface UndoInboxActionInput {
  /** 当初执行的动作，不是要执行的反向动作。 */
  action: InboxAction;
  ids: string[];
  taskIds?: string[];
}

export interface InboxActionResult {
  action: InboxAction;
  /** 真正被改动的消息：重复点击或已被别处处理的行不会出现在这里。 */
  appliedIds: string[];
  /** 转待办生成的待办，撤销时用于解绑。 */
  taskIds: string[];
  skipped: number;
  /** 非 `null` 表示条数与确认时不一致、一条都没改，值是实际条数。 */
  staleCount: number | null;
}

/** 规则能做的动作：转待办会生成实体，不适合在没人看的时候静默执行。 */
export type InboxRuleAction = "read" | "dismiss";

/** 一条收件箱规则：条件之间是「且」，至少有一个条件。 */
export interface InboxRule {
  id: string;
  sourceId: string | null;
  category: string | null;
  /** 发件人 / 触发人包含这段文字。 */
  actorContains: string | null;
  titleContains: string | null;
  action: InboxRuleAction;
  enabled: boolean;
  hitCount: number;
  lastHitAt: string | null;
  createdAt: string;
  updatedAt: string;
}

/** 保存规则：`id` 为空表示新建，否则更新条件与开关。 */
export interface InboxRuleInput {
  id?: string | null;
  sourceId?: string | null;
  category?: string | null;
  actorContains?: string | null;
  titleContains?: string | null;
  action: InboxRuleAction;
  enabled?: boolean | null;
}

/** 试跑入参：只要条件，不需要动作与开关。 */
export interface InboxRuleFilterInput {
  sourceId?: string | null;
  category?: string | null;
  actorContains?: string | null;
  titleContains?: string | null;
}

/** 试跑结果：命中数含已处理的行，待处理数才是规则真正会改动的条数。 */
export interface InboxRulePreview {
  matchCount: number;
  pendingCount: number;
  sampleTitles: string[];
}

/** 后台轮询一轮的结果，作为 `inbox-sync-updated` 事件的载荷；失败时为 `null`。 */
export interface InboxSyncSummary {
  sourceId: string;
  fetchedCount: number;
  ingestedCount: number;
  pendingCount: number;
  syncedAt: string;
}

/** 开发用入库入参：字段与后端 `IngestInboxMessageInput` 一致。 */
export interface IngestInboxMessageInput {
  externalId: string;
  externalUpdatedAt?: string | null;
  category: string;
  title: string;
  summary?: string | null;
  body?: string | null;
  url?: string | null;
  actor?: string | null;
  occurredAt?: string | null;
  relatedKind?: string | null;
  relatedId?: string | null;
  payloadJson?: string | null;
}

export async function listInboxMessagesPage(input: InboxPageInput): Promise<InboxPage> {
  const mocked = await preview((data) => data.inboxPage(input));
  return mocked ?? call("list_inbox_messages_page", { input });
}

export async function countInboxMessages(input?: InboxCountFilter): Promise<InboxCounts> {
  const mocked = await preview((data) => data.inboxCounts(input));
  return mocked ?? call("count_inbox_messages", { input: input ?? {} });
}

export async function listInboxSources(): Promise<InboxSource[]> {
  const mocked = await preview((data) => data.inboxSources);
  return mocked ?? call("list_inbox_sources");
}

/** 按 id 取一条消息：待办回跳原消息时用，不依赖当前列表的筛选结果。 */
export async function getInboxMessage(id: string): Promise<InboxMessage> {
  const mocked = await preview((data) => data.getInboxMessage(id));
  return mocked ?? call("get_inbox_message", { input: { id } });
}

/**
 * 已读回写队列：`pending` 是还没写出去的意图（失败后按指数退避重试），
 * `blocked` 需要重新授权或手动重试。队列同时承载 GitHub 通知与邮件的已读。
 */
export interface InboxReadBackStatus {
  pending: number;
  blocked: number;
  lastError: string | null;
}

export async function getInboxReadBackStatus(): Promise<InboxReadBackStatus> {
  const mocked = await preview((data) => data.readBackStatus);
  return mocked ?? call("get_inbox_read_back_status");
}

/** 把 blocked 的记录放回队列，返回新的队列概览。 */
export async function retryInboxReadBack(): Promise<InboxReadBackStatus> {
  const mocked = await preview((data) => data.readBackStatus);
  return mocked ?? call("retry_inbox_read_back");
}

/** 收件箱规则：按创建顺序返回，禁用的一起返回。 */
export async function listInboxRules(): Promise<InboxRule[]> {
  const mocked = await preview((data) => data.inboxRules);
  return mocked ?? call("list_inbox_rules");
}

/** 保存规则：空条件会被后端拒绝，避免一条没有条件的规则吞掉整个收件箱。 */
export async function saveInboxRule(input: InboxRuleInput): Promise<InboxRule> {
  const mocked = await preview((data) => data.saveInboxRule(input));
  return mocked ?? call("save_inbox_rule", { input });
}

/** 删除规则后直接返回剩余列表，前端不必再查一次。 */
export async function deleteInboxRule(id: string): Promise<InboxRule[]> {
  const mocked = await preview((data) => data.deleteInboxRule(id));
  return mocked ?? call("delete_inbox_rule", { input: { id } });
}

/** 试跑：只看最近 14 天还有多少条会被命中，不写任何数据。 */
export async function previewInboxRule(input: InboxRuleFilterInput): Promise<InboxRulePreview> {
  const mocked = await preview((data) => data.previewInboxRule(input));
  return mocked ?? call("preview_inbox_rule", { input });
}

export async function markInboxMessageRead(id: string): Promise<InboxMessage> {
  const mocked = await preview((data) => data.markInboxRead(id, true));
  return mocked ?? call("mark_inbox_message_read", { input: { id } });
}

export async function markInboxMessageUnread(id: string): Promise<InboxMessage> {
  const mocked = await preview((data) => data.markInboxRead(id, false));
  return mocked ?? call("mark_inbox_message_unread", { input: { id } });
}

export async function dismissInboxMessage(id: string): Promise<InboxMessage> {
  const mocked = await preview((data) => data.dismissInboxMessage(id));
  return mocked ?? call("dismiss_inbox_message", { input: { id } });
}

/** 转为待办：重复调用返回同一条待办，不会生成第二条。 */
export async function convertInboxMessageToTask(id: string): Promise<Task> {
  const mocked = await preview((data) => data.convertInboxMessage(id));
  return mocked ?? call("convert_inbox_message_to_task", { input: { id } });
}

/** 批量动作：`ids` 与 `scope` 二选一，`scope` 需带 `expectedCount` 对账。 */
export async function applyInboxAction(input: ApplyInboxActionInput): Promise<InboxActionResult> {
  const mocked = await preview((data) => data.applyInboxAction(input));
  return mocked ?? call("apply_inbox_action", { input });
}

/** 撤销上一次动作：把返回的 `appliedIds` / `taskIds` 原样带回来即可。 */
export async function undoInboxAction(input: UndoInboxActionInput): Promise<InboxActionResult> {
  const mocked = await preview((data) => data.undoInboxAction(input));
  return mocked ?? call("undo_inbox_action", { input });
}

/** 只用于开发窗口造消息；正式构建里后端会直接拒绝。 */
export function ingestInboxMessage(input: IngestInboxMessageInput): Promise<InboxMessage> {
  return call("ingest_inbox_message", { input });
}
