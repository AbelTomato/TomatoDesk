import type { ReactNode } from "react";

import { cn } from "../../components/ui";

/**
 * 设置页的统一区块外壳：标题 + 可选计数 + 可选说明 + 右上动作 + 内容。
 *
 * 放在独立文件里，是因为拆分后每个 section 都要用它；留在 `SettingsPage` 会让
 * 各 section 反向依赖页面文件，拆了等于没拆。
 *
 * `bordered` 是给「同一个 section 里还要再分几块」的场景用的（Router 的 Provider 与
 * Router Chain）：描边面板把「哪几行属于同一栏」画出来。默认关闭，其余 section 不受影响。
 */
export function Section({
  title,
  description,
  action,
  count,
  bordered = false,
  children,
}: {
  title: string;
  description?: string;
  action?: ReactNode;
  /** 标题右侧的计数，等宽小号，例如「3 个」「2 条路由」。 */
  count?: string;
  /** 描边面板：`rounded-xl border p-4`，用于 section 内的子分栏。 */
  bordered?: boolean;
  children: ReactNode;
}) {
  return (
    <section className={cn(bordered ? "rounded-xl border border-border p-4" : "py-6")}>
      <div className="flex flex-wrap items-start justify-between gap-3">
        <div className="min-w-0 flex-1">
          <div className="flex flex-wrap items-baseline gap-2">
            <h3 className="text-sm font-bold tracking-tight">{title}</h3>
            {count ? (
              <span className="font-mono text-xs text-muted-foreground">{count}</span>
            ) : null}
          </div>
          {description ? (
            <p className="mt-1 text-sm leading-6 text-muted-foreground">{description}</p>
          ) : null}
        </div>
        {action ? <div className="shrink-0">{action}</div> : null}
      </div>
      <div className="mt-3">{children}</div>
    </section>
  );
}

export default Section;
