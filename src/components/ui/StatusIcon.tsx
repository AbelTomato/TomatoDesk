import { Circle, CircleAlert, CircleCheck, CircleX, type LucideIcon } from "lucide-react";

import { cn } from "./cn";

export type StatusTone = "success" | "warning" | "danger" | "neutral";

/**
 * 状态图标：勾 / 叉 / 叹号 / 空心圈，配一个两字短标签。
 *
 * 存在的理由是「一句话说清一个状态」这件事图标比句子便宜：探测结果、网关状态、
 * 后端熔断这些都是扫一眼就够的信息，原来每条后面跟一句解释，读起来比看还慢。
 * 解释不删，挪进 `title`——需要的时候悬停就有。
 *
 * 语义色只落在图标上：不上底色、不上边框，整行仍是中性色。
 */
const tones: Record<StatusTone, { icon: LucideIcon; className: string }> = {
  success: { icon: CircleCheck, className: "text-success" },
  warning: { icon: CircleAlert, className: "text-warning" },
  danger: { icon: CircleX, className: "text-destructive" },
  neutral: { icon: Circle, className: "text-muted-foreground" },
};

interface StatusIconProps {
  tone: StatusTone;
  /** 短标签（两个字最好）。省略时只留图标，语义交给 `title` / `aria-label`。 */
  label?: string;
  /** 悬停说明：原来跟在状态后面的那句话放这里。 */
  title?: string;
  className?: string;
}

export function StatusIcon({ tone, label, title, className }: StatusIconProps) {
  const { icon: Icon, className: toneClass } = tones[tone];
  return (
    <span
      className={cn(
        "inline-flex shrink-0 items-center gap-1 font-mono text-xs leading-4",
        toneClass,
        className,
      )}
      title={title}
      aria-label={label ? undefined : title}
      role={label ? undefined : "img"}
    >
      <Icon size={14} strokeWidth={1.75} aria-hidden />
      {label ? <span>{label}</span> : null}
    </span>
  );
}
