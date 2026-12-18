/**
 * 输入框：Enter 发送、Shift+Enter 换行、Esc 取消。
 *
 * 底部工具条放当前对话的模型选择器：新对话显示并写入全局记忆，旧对话只改会话
 * 自己的 `model`；流式生成中禁用，避免这一轮还在跑时换模型。
 */

import { useState, type KeyboardEvent } from "react";

import { Button, Select, Textarea } from "../../components/ui";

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
  // 网关离线时当前模型可能不在配置模型里：把当前值补进选项，保持原值可见。
  const choices = model && !models.includes(model) ? [model, ...models] : models;
  const placeholder = models.length === 0 ? "未配置模型" : "默认模型";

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
              disabled ? "Ops！Tomato好像出了点问题..." : "来聊聊天吧，或者做点有意思的事"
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
        <div className="mt-2 flex items-center gap-2">
          <span className="text-xs text-muted-foreground">模型</span>
          <Select
            aria-label="对话模型"
            title="切换模型只影响之后的回复"
            className="h-7 max-w-56 text-xs"
            value={model}
            disabled={disabled || streaming || models.length === 0}
            onChange={(event) => onModelChange(event.target.value)}
          >
            {model === "" ? <option value="">{placeholder}</option> : null}
            {choices.map((name) => (
              <option key={name} value={name}>
                {name}
              </option>
            ))}
          </Select>
        </div>
      </div>
    </div>
  );
}

export default Composer;
