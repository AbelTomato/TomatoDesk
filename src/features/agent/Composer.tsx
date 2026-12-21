/**
 * 输入框：Enter 发送、Shift+Enter 换行、Esc 取消。
 *
 * 单层圆角外壳包住无边框 textarea 与底部工具条：右侧放当前对话的模型选择器
 * （`ModelPicker`）和圆形发送/停止按钮。模型选择只影响之后的回复：新对话显示并
 * 写入全局记忆，旧对话只改会话自己的 `model`；流式生成中禁用。
 */

import { useState, type KeyboardEvent } from "react";
import { ArrowUp, Square } from "lucide-react";

import { Button, cn, Textarea } from "../../components/ui";
import ModelPicker from "./ModelPicker";

interface ComposerProps {
  disabled: boolean;
  streaming: boolean;
  model: string;
  models: string[];
  onModelChange: (model: string) => void;
  onSend: (text: string) => void;
  onCancel: () => void;
}

function Composer({
  disabled,
  streaming,
  model,
  models,
  onModelChange,
  onSend,
  onCancel,
}: ComposerProps) {
  const [text, setText] = useState("");
  const canSend = !disabled && !streaming && text.trim().length > 0;

  function submit() {
    if (!canSend) return;
    onSend(text);
    setText("");
  }

  function handleKeyDown(event: KeyboardEvent<HTMLTextAreaElement>) {
    if (event.key === "Enter" && !event.shiftKey && !event.nativeEvent.isComposing) {
      event.preventDefault();
      submit();
      return;
    }
    if (event.key === "Escape" && streaming) {
      event.preventDefault();
      onCancel();
    }
  }

  return (
    <div className="px-5 pt-2 pb-4 sm:px-7">
      <div className="mx-auto max-w-3xl">
        <div
          className={cn(
            "rounded-xl border border-input bg-card px-3 pt-3 pb-2 transition-colors",
            "has-[textarea:focus-visible]:border-ring has-[textarea:focus-visible]:ring-3 has-[textarea:focus-visible]:ring-ring/50",
          )}
        >
          <Textarea
            value={text}
            rows={2}
            disabled={disabled}
            placeholder={
              disabled ? "Ops！Tomato好像出了点问题..." : "来聊聊天吧，或者做点有意思的事"
            }
            onChange={(event) => setText(event.target.value)}
            onKeyDown={handleKeyDown}
            className="min-h-16 resize-none border-0 bg-transparent px-0 py-0 leading-6 focus-visible:ring-0"
          />
          <div className="mt-2 flex items-center justify-between gap-2">
            {/* 左侧动作位预留：附件、权限模式等后续功能放这里。 */}
            <div className="flex min-w-0 items-center gap-1" />
            <div className="flex shrink-0 items-center gap-1">
              <ModelPicker
                model={model}
                models={models}
                disabled={disabled}
                streaming={streaming}
                onChange={onModelChange}
              />
              {streaming ? (
                <Button
                  variant="outline"
                  size="icon-round"
                  aria-label="停止"
                  title="停止（Esc）"
                  onClick={onCancel}
                >
                  <Square size={12} fill="currentColor" aria-hidden />
                </Button>
              ) : (
                <Button
                  size="icon-round"
                  aria-label="发送"
                  title="发送"
                  disabled={!canSend}
                  onClick={submit}
                >
                  <ArrowUp size={16} strokeWidth={2} aria-hidden />
                </Button>
              )}
            </div>
          </div>
        </div>
      </div>
    </div>
  );
}

export default Composer;
