/**
 * 单条消息。只订阅自己的 id：新 delta 到来时，只有正在生成的那一条会重渲染。
 */

import { memo } from "react";

import { Button, cn } from "../../components/ui";
import { formatRelative } from "../../lib/format";
import { agentStore } from "./agentStore";
import type { AgentMessageView } from "./agentStore";
import MarkdownStream from "./MarkdownStream";
import ToolTimeline from "./ToolTimeline";
import { useAgentMessage } from "./useAgentStore";

/** 失败分类 → 人话。区分「没装」「网关没起」「中途断」，动作不同。 */
const errorLabels: Record<string, string> = {
  spawn_failed: "无法启动后端",
  handshake_failed: "后端握手失败，可能版本不兼容",
  protocol_error: "后端返回了无法解析的内容",
  request_rejected: "harness 拒绝了请求（参数不符合契约）",
  timeout: "后端响应超时",
  harness_exited: "后端进程中途退出",
  harness_config_missing: "后端配置缺失",
  llm_auth_failed: "渠道鉴权失败",
  llm_unreachable: "渠道请求失败",
  llm_rate_limited: "渠道限流",
  mcp_startup_failed: "数据面启动失败",
  interrupted_by_restart: "上次回复被中断（应用重启）",
  cancelled: "已停止",
};

function errorText(message: AgentMessageView): string {
  if (!message.errorCode) return "生成失败";
  return errorLabels[message.errorCode] ?? message.errorCode;
}

function MessageFooter({ message }: { message: AgentMessageView }) {
  if (message.status === "streaming") {
    return (
      <p className="mt-2 flex items-center gap-2 text-xs text-muted-foreground">
        <span aria-hidden="true" className="size-1.5 animate-pulse rounded-full bg-link" />
        正在生成…
      </p>
    );
  }
  if (message.status === "complete") return null;

  const retryable = message.status === "failed" || message.status === "interrupted";
  return (
    <div className="mt-2 flex flex-wrap items-center gap-2 text-xs text-muted-foreground">
      <span>{message.status === "interrupted" ? "已停止" : errorText(message)}</span>
      {retryable ? (
        <Button size="sm" variant="ghost" onClick={() => void agentStore.retry(message.id)}>
          重试
        </Button>
      ) : null}
    </div>
  );
}

const MessageItem = memo(function MessageItem({ id }: { id: string }) {
  const message = useAgentMessage(id);
  if (!message) return null;

  const isUser = message.role === "user";

  return (
    <article className={cn("flex flex-col gap-1.5", isUser ? "items-end" : "items-stretch")}>
      <header className="flex items-center gap-2 text-xs text-muted-foreground">
        <span>{isUser ? "你" : "Agent"}</span>
        <span className="font-mono">{formatRelative(message.createdAt)}</span>
      </header>

      {isUser ? (
        <div className="max-w-[85%] rounded-lg bg-secondary px-3 py-2 text-sm whitespace-pre-wrap text-secondary-foreground">
          {message.content}
        </div>
      ) : (
        <div className="min-w-0">
          {message.reasoning ? (
            <details className="mb-3 text-xs text-muted-foreground">
              <summary className="cursor-pointer select-none">思考过程</summary>
              <p className="mt-1 whitespace-pre-wrap leading-6">{message.reasoning}</p>
            </details>
          ) : null}
          <ToolTimeline tools={message.tools} />
          {message.content ? <MarkdownStream text={message.content} /> : null}
          {!message.content && message.status === "streaming" ? (
            <p className="text-sm text-muted-foreground">正在思考…</p>
          ) : null}
          <MessageFooter message={message} />
        </div>
      )}
    </article>
  );
});

export default MessageItem;
