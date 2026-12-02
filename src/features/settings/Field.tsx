import type { ReactNode } from "react";

/**
 * 设置页的字段外壳：一行小标题 + 控件 + 可选说明。
 *
 * 抽出来是因为网关表单与 harness 表单要用同一种排布；两处各写一份，改一处忘一处
 * 就会出现「同一页里两种标签颜色」。
 */
export function Field({
  label,
  hint,
  children,
}: {
  label: string;
  hint?: string;
  children: ReactNode;
}) {
  return (
    <label className="block min-w-0">
      <span className="text-xs font-medium text-muted-foreground">{label}</span>
      {children}
      {hint ? <span className="mt-1 block text-xs text-muted-foreground">{hint}</span> : null}
    </label>
  );
}
