/**
 * 收件箱动作层的纯逻辑：批量意图、乐观更新、结果判定、撤销载荷。
 *
 * 这些判断原本和 setState 一起埋在 InboxPage 的 async 函数里，跨在 try 块中间，
 * 既没法单独验证，也说不清先后顺序。抽出来之后，hook 只负责调用与存放状态。
 */
import type { InboxAction, InboxActionResult, InboxMessage } from "../../lib/api";
import { isEmpty, type InboxSelection } from "./inboxSelection";

/** 超过这个条数才为「转为待办」弹确认框：小批量误点还能自己取消，大批量很难。 */
export const TASK_CONFIRM_THRESHOLD = 20;

/** 一次批量动作接下来该做什么：不做事、按筛选交给后端、先确认、直接发 id。 */
export type BulkIntent =
  | { kind: "noop" }
  | { kind: "scope"; expectedCount: number }
  | { kind: "confirm"; ids: string[] }
  | { kind: "ids"; ids: string[] };

/**
 * 「选择全部 N 条」不展开 id，交给后端按同一套筛选解析；显式勾选才带 id 过去。
 * 转待办会生成实体，条数多了先让人确认一次。
 */
export function resolveBulkIntent(
  selection: InboxSelection,
  action: InboxAction,
  threshold: number = TASK_CONFIRM_THRESHOLD,
): BulkIntent {
  if (isEmpty(selection)) return { kind: "noop" };
  if (selection.mode === "scope") return { kind: "scope", expectedCount: selection.total };
  if (action === "task" && selection.ids.length > threshold) {
    return { kind: "confirm", ids: selection.ids };
  }
  return { kind: "ids", ids: selection.ids };
}

/** 后端返回的两种结局：条数对不上就一条都没改，否则是真正改动的那些行。 */
export type ActionResultOutcome =
  { kind: "stale"; expected: number } | { kind: "applied"; ids: string[]; taskIds: string[] };

export function classifyResult(result: InboxActionResult): ActionResultOutcome {
  if (result.staleCount !== null) return { kind: "stale", expected: result.staleCount };
  return { kind: "applied", ids: result.appliedIds, taskIds: result.taskIds };
}

export interface UndoPayload {
  /** 当初执行的动作，不是要执行的反向动作。 */
  action: InboxAction;
  ids: string[];
  taskIds: string[];
}

/** 详情页的撤销只有一条，动作由处理结果反推。 */
export function undoPayloadFromMessage(message: InboxMessage): UndoPayload | null {
  if (!message.triageOutcome) return null;
  const action: InboxAction = message.triageOutcome === "task" ? "task" : "dismiss";
  // 只有转待办留下实体需要解绑，忽略没有可撤销的产物。
  const taskIds = action === "task" && message.triageRefId ? [message.triageRefId] : [];
  return { action, ids: [message.id], taskIds };
}

/**
 * 乐观更新：只改真正变了的行，再按当前筛选决定留还是走。
 * `matches` 由调用方给，因为它依赖当前的 Tab / 未读 / 分类 / 来源。
 */
export function applyLocally(
  messages: InboxMessage[],
  action: InboxAction,
  result: { ids: string[]; taskIds: string[] },
  now: string,
  matches: (message: InboxMessage) => boolean,
): InboxMessage[] {
  const touched = new Set(result.ids);
  const taskByMessage = new Map(result.ids.map((id, index) => [id, result.taskIds[index] ?? null]));
  return messages
    .map((message) => {
      if (!touched.has(message.id)) return message;
      switch (action) {
        case "read":
          return { ...message, readAt: message.readAt ?? now };
        case "unread":
          return { ...message, readAt: null };
        case "dismiss":
          // 忽略隐含已读，和后端保持一致，避免计数刷新前列表还显示未读点。
          return {
            ...message,
            readAt: message.readAt ?? now,
            triagedAt: now,
            triageOutcome: "dismissed" as const,
            triageRefId: null,
          };
        case "task":
          return {
            ...message,
            triagedAt: now,
            triageOutcome: "task" as const,
            triageRefId: taskByMessage.get(message.id) ?? null,
          };
      }
    })
    .filter(matches);
}
