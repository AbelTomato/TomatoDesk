import type { ReactNode } from "react";
import { Trash2, X } from "lucide-react";

import { AddButton, Button, IconButton, Input, Select, cn } from "../../components/ui";
import type { RouterWireApi } from "../../lib/api";
import { Field } from "./Field";
import { WIRE_APIS, rowId, type ProviderDraft } from "./routerDraft";

/**
 * 单个 provider 的编辑卡片。
 *
 * 纯展示 + 受控输入：所有改动都通过 `onPatch` 冒泡回 `AgentSection`，卡片自己不持有状态。
 * 这样一次 patch 只会引起父级一次 `setDraft`，模型行的增删改不会各自维护一份副本。
 */

/**
 * 带动作按钮的列头。
 *
 * 比 `Field` 的标签行高：`AddButton` 是 28px，塞不进 16px 的行里。卡片下半块两列
 * 都用它，是为了让「模型映射」的第一行输入和「上游密钥」的输入框从同一条线开始——
 * 左边高 12px 的话，两列的第一行输入会错开一截。
 */
function ColumnHead({ label, action }: { label: string; action?: ReactNode }) {
  return (
    <div className="flex h-7 items-center justify-between gap-2">
      <span className="truncate text-xs leading-4 font-medium text-muted-foreground">{label}</span>
      {action ?? null}
    </div>
  );
}

interface ProviderCardProps {
  provider: ProviderDraft;
  /** 凭据里已经有这个 provider 的密钥（改名后按旧 id 也算）。 */
  hasKey: boolean;
  /** 这张卡片是否有未保存改动。 */
  dirty: boolean;
  /** 卡片底部的状态文案：「未保存」或「已保存 HH:mm」。 */
  statusText: string;
  saving: boolean;
  /** 配置文件不是合法 TOML：只读，所有写操作禁用。 */
  locked: boolean;
  onPatch: (patch: Partial<ProviderDraft>) => void;
  onSave: () => void;
  onDiscard: () => void;
  onRemove: () => void;
}

function ProviderCard({
  provider,
  hasKey,
  dirty,
  statusText,
  saving,
  locked,
  onPatch,
  onSave,
  onDiscard,
  onRemove,
}: ProviderCardProps) {
  // 文件里写着 `auth.type = "none"`。贴了密钥后 Desk 会把这一段删掉，
  // 否则 Router 判定「不鉴权」，密钥永远发不出去。
  const authKind = (provider.extra.auth as { type?: unknown } | undefined)?.type;
  const markedKeyless = typeof authKind === "string" && authKind.toLowerCase() === "none";

  return (
    <div className="relative rounded-lg border border-border p-3">
      {/* 删除按钮不进栅格：它一旦成为栅格项，2/2/5/3 就会被挤成 2/2/4/3，
          上游地址的宽度随「有没有删除按钮」变化。absolute 到右上角后，
          栅格用 pr-9 让出它的位置，四个字段的列宽固定。 */}
      <IconButton
        label="删除这个 provider"
        tone="danger"
        className="absolute top-2 right-2"
        disabled={locked || saving}
        onClick={onRemove}
      >
        <Trash2 size={14} strokeWidth={1.75} aria-hidden />
      </IconButton>

      <div className="grid grid-cols-1 gap-3 pr-9 sm:grid-cols-2 xl:grid-cols-12">
        <div className="min-w-0 xl:col-span-2">
          <Field label="id">
            <Input value={provider.id} onChange={(event) => onPatch({ id: event.target.value })} />
          </Field>
        </div>
        <div className="min-w-0 xl:col-span-2">
          <Field label="显示名">
            <Input
              value={provider.name ?? ""}
              onChange={(event) => onPatch({ name: event.target.value })}
            />
          </Field>
        </div>
        <div className="min-w-0 xl:col-span-5">
          <Field label="上游地址">
            <Input
              value={provider.base_url}
              onChange={(event) => onPatch({ base_url: event.target.value })}
            />
          </Field>
        </div>
        <div className="min-w-0 xl:col-span-3">
          <Field label="协议">
            <Select
              className="w-full"
              value={provider.wire_api}
              onChange={(event) => onPatch({ wire_api: event.target.value as RouterWireApi })}
            >
              {WIRE_APIS.map((option) => (
                <option key={option.value} value={option.value}>
                  {option.label}
                </option>
              ))}
            </Select>
          </Field>
        </div>
      </div>

      {/* 与上方栅格同宽同列：左「模型映射」右「上游密钥」，两列输入等宽。 */}
      <div className="mt-3 grid grid-cols-1 gap-3 pr-9 sm:grid-cols-2">
        <div className="min-w-0">
          <ColumnHead
            label="模型映射"
            action={
              <AddButton
                title="加一行：客户端模型名 → 上游模型名"
                onClick={() =>
                  onPatch({
                    modelRows: [
                      ...provider.modelRows,
                      { rowId: rowId(), client: "", upstream: "" },
                    ],
                  })
                }
              />
            }
          />
          {provider.modelRows.length === 0 ? (
            <p className="mt-1 text-xs text-muted-foreground">
              不填表示不暴露任何模型，对话页会没有可选项。
            </p>
          ) : (
            <div className="space-y-1">
              {provider.modelRows.map((row) => (
                <div key={row.rowId} className="flex items-center gap-1">
                  <Input
                    className="flex-1"
                    placeholder="客户端模型名"
                    value={row.client}
                    onChange={(event) =>
                      onPatch({
                        modelRows: provider.modelRows.map((item) =>
                          item.rowId === row.rowId ? { ...item, client: event.target.value } : item,
                        ),
                      })
                    }
                  />
                  <span className="w-3 shrink-0 text-center text-xs text-muted-foreground">→</span>
                  <Input
                    className="flex-1"
                    placeholder="上游模型名"
                    value={row.upstream}
                    onChange={(event) =>
                      onPatch({
                        modelRows: provider.modelRows.map((item) =>
                          item.rowId === row.rowId
                            ? { ...item, upstream: event.target.value }
                            : item,
                        ),
                      })
                    }
                  />
                  <IconButton
                    label="移除这一行"
                    onClick={() =>
                      onPatch({
                        modelRows: provider.modelRows.filter((item) => item.rowId !== row.rowId),
                      })
                    }
                  >
                    <X size={14} strokeWidth={1.75} aria-hidden />
                  </IconButton>
                </div>
              ))}
            </div>
          )}
        </div>

        <div className="min-w-0">
          <ColumnHead label="上游密钥" />
          <div className="flex items-center gap-2">
            <Input
              className="flex-1"
              type="password"
              placeholder={hasKey ? "已保存，留空表示不修改" : "粘贴上游密钥"}
              value={provider.keyInput}
              disabled={provider.keyClear}
              onChange={(event) => onPatch({ keyInput: event.target.value })}
            />
            {hasKey ? (
              <label className="flex shrink-0 items-center gap-1 text-xs text-muted-foreground">
                <input
                  type="checkbox"
                  checked={provider.keyClear}
                  onChange={(event) =>
                    onPatch({
                      keyClear: event.target.checked,
                      keyInput: event.target.checked ? "" : provider.keyInput,
                    })
                  }
                />
                移除
              </label>
            ) : null}
          </div>
          {markedKeyless ? (
            <p className="mt-1 text-xs text-warning">
              该 provider 在文件里标记为「不鉴权」（auth.type = none）
            </p>
          ) : null}
        </div>
      </div>

      {/* 卡片里唯一的长说明放这里：它一进栅格就会顶高「上游地址」那一格。 */}
      <p className="mt-3 text-xs text-muted-foreground">
        上游地址填 OpenAI 兼容前缀，例如 https://relay.example.com/v1
      </p>

      <div className="mt-3 flex flex-wrap items-center justify-between gap-2 border-t border-border pt-3">
        <span className={cn("text-xs", dirty ? "text-warning" : "text-muted-foreground")}>
          {statusText}
        </span>
        <div className="flex items-center gap-1.5">
          <Button
            size="sm"
            variant="ghost"
            disabled={!dirty || saving || locked}
            onClick={onDiscard}
          >
            放弃
          </Button>
          <Button
            size="sm"
            variant="outline"
            disabled={!dirty || saving || locked}
            onClick={onSave}
          >
            {saving ? "保存中…" : "保存"}
          </Button>
        </div>
      </div>
    </div>
  );
}

export default ProviderCard;
