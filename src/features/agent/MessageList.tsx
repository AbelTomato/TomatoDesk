/**
 * 消息流：只渲染窗口内的最近 80 条，向上滚动按需扩大窗口。
 *
 * 滚动策略是「只在贴底时跟随」：用户往上翻看历史时不能被新内容拽回底部。
 */

import { useEffect, useRef, useState, type UIEvent } from "react";

import { Button, cn } from "../../components/ui";
import type { AgentMessageView } from "./agentStore";
import MessageItem from "./MessageItem";

interface MessageListProps {
  messages: AgentMessageView[];
  onLoadOlder: () => void;
  canLoadOlder: boolean;
  /**
   * 侧栏收起时左侧要留出浮动栏的位置。
   * 窄屏内容区放不下居中列时，消息文字不会从浮动栏底下穿过去。
   */
  railInset?: boolean;
}

function MessageList({ messages, onLoadOlder, canLoadOlder, railInset = false }: MessageListProps) {
  const containerRef = useRef<HTMLDivElement>(null);
  const [pinned, setPinned] = useState(true);

  const last = messages[messages.length - 1];
  const lastLength = last ? last.content.length + last.reasoning.length : 0;

  useEffect(() => {
    const container = containerRef.current;
    if (!container || !pinned) return;
    container.scrollTop = container.scrollHeight;
  }, [lastLength, messages.length, pinned]);

  function handleScroll(event: UIEvent<HTMLDivElement>) {
    const container = event.currentTarget;
    const distance = container.scrollHeight - container.scrollTop - container.clientHeight;
    setPinned(distance < 80);
  }

  return (
    <div className="relative min-h-0 flex-1">
      <div
        ref={containerRef}
        onScroll={handleScroll}
        className={cn(
          // 左边距跟侧栏同速过渡：展开侧栏时文字回流与宽度变化是同一个动作。
          "h-full overflow-y-auto py-5 transition-[padding] duration-200 ease-layer",
          railInset ? "pr-5 pl-12 sm:pr-7" : "px-5 sm:px-7",
        )}
      >
        {canLoadOlder ? (
          <div className="mb-4 flex justify-center">
            <Button size="sm" variant="ghost" onClick={onLoadOlder}>
              显示更早的消息
            </Button>
          </div>
        ) : null}

        {messages.length === 0 ? (
          <p className="mt-10 text-center text-sm text-muted-foreground">
            还没有消息。问一句工作站里最近有什么吧。
          </p>
        ) : (
          <div className="mx-auto flex max-w-3xl flex-col gap-6">
            {messages.map((message) => (
              // 只传 id：消息内容由子组件自己订阅，父级重渲染不牵动历史消息。
              <MessageItem key={message.id} id={message.id} />
            ))}
          </div>
        )}
      </div>

      {!pinned ? (
        <div className="pointer-events-none absolute inset-x-0 bottom-3 flex justify-center">
          <Button
            size="sm"
            variant="outline"
            className="pointer-events-auto shadow-sm"
            onClick={() => {
              const container = containerRef.current;
              if (container) container.scrollTop = container.scrollHeight;
              setPinned(true);
            }}
          >
            回到底部
          </Button>
        </div>
      ) : null}
    </div>
  );
}

export default MessageList;
