/**
 * 工具时间线：`tool_call` 与 `tool_result` 合并后的一条条目。
 *
 * 拿不到工具事件时整块不出现——不要设计成「一定有工具面板」，
 * 不同 harness 的可观测性差得很远。
 */

import { cn } from "../../components/ui";
import type { AgentToolEntry } from "./agentStore";

const statusLabels: Record<string, string> = {
  pending: "等待中",
  in_progress: "进行中",
  completed: "已完成",
  failed: "失败",
};

function statusTone(status: string): string {
  if (status === "completed") return "bg-success";
  if (status === "failed") return "bg-destructive";
  return "bg-warning";
}

function ToolTimeline({ tools }: { tools: AgentToolEntry[] }) {
  if (tools.length === 0) return null;

  return (
    <ol className="mb-3 space-y-1 border-l border-border pl-3">
      {tools.map((tool) => (
        <li key={tool.toolCallId} className="flex items-start gap-2 text-xs">
          <span
            aria-hidden="true"
            className={cn("mt-1.5 size-1.5 shrink-0 rounded-full", statusTone(tool.status))}
          />
          <span className="min-w-0 flex-1">
            <span className="font-mono text-foreground">{tool.title}</span>
            <span className="ml-2 text-muted-foreground">
              {statusLabels[tool.status] ?? tool.status}
            </span>
          </span>
        </li>
      ))}
    </ol>
  );
}

export default ToolTimeline;
