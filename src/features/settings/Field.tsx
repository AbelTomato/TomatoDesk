import type { ReactNode } from "react";

/**
 * 设置页的字段外壳：一行小标题 + 控件。
 *
 * 抽出来是因为网关表单与 harness 表单要用同一种排布；两处各写一份，改一处忘一处
 * 就会出现「同一页里两种标签颜色」。
 *
 * 标签行固定 16px（`h-4` + `leading-4`），标签不再随内容长高：一行里只要有一个
 * 字段的标签折了行、或者多带一句说明，同排的控件就会整体被顶下去——网关表单
 * 那排输入框的错位就是这么来的。所以：
 *
 * - 标签只写短词，超长就截断（`truncate`），折行比截断更难看；
 * - 说明文字不进 `Field`，长说明统一放到卡片底部的说明行里。
 */
export function Field({
  label,
  children,
  as: Wrapper = "label",
}: {
  label: string;
  children: ReactNode;
  /**
   * 自定义按钮类控件（如 `Dropdown`）不要放进 `<label>`：菜单展开后也在 label 内，
   * 点击选项可能触发 label 的激活行为再次转发 click。这类字段用 `div`，控件自带
   * `aria-label` 提供可读名称。
   */
  as?: "label" | "div";
}) {
  return (
    <Wrapper className="block min-w-0">
      <span className="block h-4 truncate text-xs leading-4 font-medium text-muted-foreground">
        {label}
      </span>
      {children}
    </Wrapper>
  );
}
