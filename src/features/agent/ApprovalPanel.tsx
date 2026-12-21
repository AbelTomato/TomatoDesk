/**
 * 对话页的审批条：只展示当前会话的待批单。
 *
 * 两种 HITL 来源（MCP 写工具、后续的 ACP 原生工具权限）共用这一套组件：
 * 展示工具名、标题、来源、副作用与入参，用户逐张同意或拒绝。
 * 同意/拒绝只提交决策，写操作由后端在批准后经统一用例执行。
 */

import { useEffect, useState } from "react";
import { ShieldAlert } from "lucide-react";

import { Button } from "../../components/ui";
import type { ApprovalRequest, ApprovalSideEffect } from "../../lib/api";

const sideEffectLabels: Record<ApprovalSideEffect, string> = {
  read: "读取",
  write: "写入",
  high: "高危",
};

const sourceLabels: Record<ApprovalRequest["source"], string> = {
  mcp_tool: "MCP 工具",
};

function prettyArguments(raw: string): string {
  try {
    return JSON.stringify(JSON.parse(raw), null, 2);
  } catch {
    return raw;
  }
}

function remainingSeconds(expiresAt: string, now: number): number {
  const expires = Date.parse(expiresAt);
  if (Number.isNaN(expires)) return 0;
  return Math.max(0, Math.ceil((expires - now) / 1000));
}

function formatRemaining(seconds: number): string {
  const minutes = Math.floor(seconds / 60);
  const rest = seconds % 60;
  return `${minutes}:${rest.toString().padStart(2, "0")}`;
}

interface ApprovalPanelProps {
  approvals: ApprovalRequest[];
  onDecide: (approvalId: string, approve: boolean) => Promise<boolean>;
}

function ApprovalPanel({ approvals, onDecide }: ApprovalPanelProps) {
  const [busyId, setBusyId] = useState<string | null>(null);
  const [now, setNow] = useState(() => Date.now());

  // 只有有待批单时才走秒表：倒计时到期后后端会推 `approval_resolved` 把它收走。
  useEffect(() => {
    if (approvals.length === 0) return;
    setNow(Date.now());
    const timer = window.setInterval(() => setNow(Date.now()), 1000);
    return () => window.clearInterval(timer);
  }, [approvals.length]);

  if (approvals.length === 0) return null;

  const decide = async (approvalId: string, approve: boolean) => {
    setBusyId(approvalId);
    try {
      await onDecide(approvalId, approve);
    } finally {
      setBusyId(null);
    }
  };

  return (
    <div className="mx-5 mt-3 space-y-2 sm:mx-7" aria-live="polite">
      {approvals.map((approval) => {
        const busy = busyId === approval.id;
        const locked = busyId !== null;
        return (
          <section
            key={approval.id}
            className="callout callout-warning rounded-md px-4 py-3 text-sm"
          >
            <div className="flex flex-wrap items-start justify-between gap-3">
              <div className="min-w-0 space-y-1.5">
                <p className="flex items-center gap-1.5 font-medium">
                  <ShieldAlert aria-hidden="true" className="size-4 shrink-0" />
                  <span className="break-words">{approval.title}</span>
                </p>
                <p className="text-xs text-muted-foreground">
                  {sourceLabels[approval.source] ?? approval.source}
                  <span aria-hidden="true"> · </span>
                  {approval.toolName}
                  <span aria-hidden="true"> · </span>
                  {sideEffectLabels[approval.sideEffect] ?? approval.sideEffect}
                  <span aria-hidden="true"> · </span>
                  剩余 {formatRemaining(remainingSeconds(approval.expiresAt, now))}
                </p>
                <pre className="max-h-32 overflow-auto rounded-md bg-background/60 p-2 font-mono text-xs leading-5 break-words whitespace-pre-wrap text-foreground">
                  {prettyArguments(approval.argumentsJson)}
                </pre>
              </div>
              <div className="flex shrink-0 gap-2">
                <Button
                  variant="outline"
                  size="sm"
                  disabled={locked}
                  onClick={() => void decide(approval.id, false)}
                >
                  拒绝
                </Button>
                <Button size="sm" disabled={locked} onClick={() => void decide(approval.id, true)}>
                  {busy ? "处理中…" : "同意"}
                </Button>
              </div>
            </div>
          </section>
        );
      })}
    </div>
  );
}

export default ApprovalPanel;
