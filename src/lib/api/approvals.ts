/**
 * 审批中心：Agent 写操作的待批单查询与决策。
 *
 * 审批单由后端 MCP 网关生成，前端只负责展示与提交同意/拒绝；
 * 状态变化同时通过 `agent-stream` 的 `approval_requested` / `approval_resolved` 推送。
 */

import { call } from "./client";

export type ApprovalStatus = "pending" | "approved" | "rejected" | "expired";
/** 审批来源；首版只有 MCP 工具写状态，后续接入 ACP 原生工具权限。 */
export type ApprovalSource = "mcp_tool";
export type ApprovalSideEffect = "read" | "write" | "high";

export interface ApprovalRequest {
  id: string;
  conversationId: string;
  sessionId: string | null;
  source: ApprovalSource;
  toolName: string;
  title: string;
  /** 工具入参原文（JSON），展示时再格式化。 */
  argumentsJson: string;
  sideEffect: ApprovalSideEffect;
  status: ApprovalStatus;
  createdAt: string;
  resolvedAt: string | null;
  expiresAt: string;
  /** 批准并执行后的结果摘要（JSON）；拒绝/过期时为空。 */
  resultJson: string | null;
}

/** 待批队列；传 `conversationId` 时只取该会话的。 */
export function listPendingApprovals(conversationId?: string | null): Promise<ApprovalRequest[]> {
  return call("list_pending_approvals", {
    input: { conversationId: conversationId ?? null },
  });
}

/** 提交决策。审批单已被处理或过期时后端返回 `conflict`。 */
export function decideApproval(approvalId: string, approve: boolean): Promise<ApprovalRequest> {
  return call("decide_approval", { input: { approvalId, approve } });
}
