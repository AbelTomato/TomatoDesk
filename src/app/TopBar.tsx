import type { ReactNode } from "react";
import { ArrowLeft, ArrowRight } from "lucide-react";

import { IconButton } from "../components/ui";

interface TopBarProps {
  /** 面包屑：当前所在位置，阶段 2 起可点。 */
  crumb: ReactNode;
  /** 右侧主操作插槽，阶段 3 起由页面通过 toolbar 上下文注册。 */
  actions?: ReactNode;
}

/**
 * 主内容区顶栏：40px、不透明底、`border-b` 分隔。
 * 窄屏下随页面滚动吸顶；`lg` 以上内容区自身是固定高度的 flex 列，顶栏就是普通第一行。
 * 这里不用 `backdrop-blur`：设计检查脚本限定模糊只出现在浮层组件。
 */
export function TopBar({ crumb, actions }: TopBarProps) {
  return (
    <div className="sticky top-0 z-20 flex h-10 shrink-0 items-center gap-2 border-b border-border bg-background px-3 sm:px-5 lg:static">
      <div className="flex shrink-0 items-center gap-1">
        <IconButton label="后退" disabled>
          <ArrowLeft size={16} strokeWidth={1.75} />
        </IconButton>
        <IconButton label="前进" disabled>
          <ArrowRight size={16} strokeWidth={1.75} />
        </IconButton>
      </div>

      <span aria-hidden="true" className="h-4 w-px shrink-0 bg-border" />

      <nav aria-label="当前位置" className="min-w-0 flex-1 truncate text-sm text-muted-foreground">
        {crumb}
      </nav>

      {actions ? <div className="flex shrink-0 items-center gap-2">{actions}</div> : null}
    </div>
  );
}
