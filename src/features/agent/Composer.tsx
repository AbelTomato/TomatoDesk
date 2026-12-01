/**
 * 输入框：Enter 发送、Shift+Enter 换行、Esc 取消。
 *
 * 只读提示常驻下方——这句话是产品承诺的一部分，不放在帮助文档里。
 */

import { useState, type KeyboardEvent } from "react";

import { Button, Textarea } from "../../components/ui";

interface ComposerProps {
  disabled: boolean;
  streaming: boolean;
  onSend: (text: string) => void;
  onCancel: () => void;
}

function Composer({ disabled, streaming, onSend, onCancel }: ComposerProps) {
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
    <div className="border-t border-border px-5 py-3 sm:px-7">
      <div className="mx-auto max-w-3xl">
        <div className="flex items-end gap-2">
          <Textarea
            value={text}
            rows={2}
            disabled={disabled}
            placeholder={
              disabled ? "后端不可用时不能发送" : "问点什么…（Enter 发送，Shift+Enter 换行）"
            }
            onChange={(event) => setText(event.target.value)}
            onKeyDown={handleKeyDown}
            className="min-h-16 resize-none"
          />
          {streaming ? (
            <Button variant="outline" onClick={onCancel}>
              停止
            </Button>
          ) : (
            <Button disabled={!canSend} onClick={submit}>
              发送
            </Button>
          )}
        </div>
        <p className="mt-2 text-xs text-muted-foreground">
          当前只能读取工作站数据，不会修改任何内容。
        </p>
      </div>
    </div>
  );
}

export default Composer;
