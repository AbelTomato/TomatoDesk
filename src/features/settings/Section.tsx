import type { ReactNode } from "react";

/**
 * 设置页的统一区块外壳：标题 + 可选说明 + 右上动作 + 内容。
 *
 * 放在独立文件里，是因为拆分后每个 section 都要用它；留在 `SettingsPage` 会让
 * 各 section 反向依赖页面文件，拆了等于没拆。
 */
export function Section({
  title,
  description,
  action,
  children,
}: {
  title: string;
  description?: string;
  action?: ReactNode;
  children: ReactNode;
}) {
  return (
    <section className="py-6">
      <div className="flex flex-wrap items-start justify-between gap-3">
        <div className="min-w-0 flex-1">
          <h3 className="text-sm font-bold tracking-tight">{title}</h3>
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
