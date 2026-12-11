import { Row } from "../../components/ui";
import type { InboxReadBackStatus, InboxSource } from "../../lib/api";
import { sourceKindLabels } from "./shared";

interface InboxSourceRailProps {
  sources: InboxSource[];
  sourceId: string | null;
  onSelectSource: (sourceId: string | null) => void;
  /** 已读回写积压，为 null 表示还没取到或后端不可用。 */
  readBack: InboxReadBackStatus | null;
}

/**
 * 左侧消息源栏，宽屏常驻、窄屏隐藏（窄屏改由工具栏里的下拉承担）。
 * 只选来源，不做任何加载——来源列表由调用方一次性取好。
 */
export default function InboxSourceRail({
  sources,
  sourceId,
  onSelectSource,
  readBack,
}: InboxSourceRailProps) {
  const failingSources = sources.filter((source) => source.enabled && source.lastError);

  return (
    <aside
      className="hidden min-h-0 overflow-y-auto border-r border-border px-3 py-3 lg:block"
      aria-label="消息源"
    >
      <p className="px-3 py-1 font-mono text-xs text-muted-foreground">消息源</p>
      <Row active={sourceId === null} onClick={() => onSelectSource(null)}>
        全部来源
      </Row>
      {sources.map((source) => (
        <Row
          key={source.id}
          active={sourceId === source.id}
          onClick={() => onSelectSource(source.id)}
          // 邮箱来源用地址当名字，悬停给出完整地址。
          title={source.name}
          trailing={
            // 地址本身已经说明是邮箱，省下这段宽度让域名完整显示。
            source.kind === "email" ? null : (
              <span className="font-mono text-xs text-muted-foreground">
                {sourceKindLabels[source.kind]}
              </span>
            )
          }
        >
          {/* 邮箱来源的 name 就是地址，用等宽小号才放得下完整域名。 */}
          {source.kind === "email" ? (
            <span className="font-mono text-xs">{source.name}</span>
          ) : (
            source.name
          )}
        </Row>
      ))}
      {failingSources.map((source) => (
        <p key={source.id} className="mt-2 px-3 text-xs leading-5 text-destructive">
          {source.name} 同步失败：{source.lastError}
        </p>
      ))}
      {readBack && readBack.blocked > 0 ? (
        <p className="mt-2 px-3 text-xs leading-5 text-warning">
          {readBack.blocked} 条已读没同步出去，到设置页确认授权后可重试。
        </p>
      ) : null}
    </aside>
  );
}
