import { Fragment, type ReactNode } from "react";
import { ArrowLeft, ArrowRight } from "lucide-react";

import { IconButton } from "../components/ui";
import { routeLabel } from "./navigation";
import { useNavigation } from "./useNavigation";
import { useToolbarCrumb } from "./useToolbar";

interface TopBarProps {
  /** 右侧主操作插槽，阶段 3 起由页面通过 toolbar 上下文注册。 */
  actions?: ReactNode;
}

/**
 * 主内容区顶栏：40px、不透明底、`border-b` 分隔。
 * 窄屏下随页面滚动吸顶；`lg` 以上内容区自身是固定高度的 flex 列，顶栏就是普通第一行。
 * 这里不用 `backdrop-blur`：设计检查脚本限定模糊只出现在浮层组件。
 */
export function TopBar({ actions }: TopBarProps) {
  const crumb = useToolbarCrumb();
  const { state, route, canBack, canForward, back, forward, jumpTo } = useNavigation();

  // 当前页有注册标题就用它，没有时退回路由自己的名字，避免顶栏空一块。
  const title = crumb?.title?.trim() || routeLabel(route);

  // 面包屑 = 当前条目之上的历史。上一层若正好和当前标题同名（详情仍沿用列表标题），
  // 就不再重复写一次「随记 / 随记」。
  const ancestors = state.entries
    .slice(0, state.index)
    .map((entry, index) => ({ label: routeLabel(entry), index }));
  if (ancestors.length > 0 && ancestors[ancestors.length - 1].label === title) ancestors.pop();

  return (
    <div className="sticky top-0 z-20 flex h-10 shrink-0 items-center gap-2 border-b border-border bg-background px-3 sm:px-5 lg:static">
      <div className="flex shrink-0 items-center gap-1">
        <IconButton label="后退" disabled={!canBack} onClick={back}>
          <ArrowLeft size={16} strokeWidth={1.75} />
        </IconButton>
        <IconButton label="前进" disabled={!canForward} onClick={forward}>
          <ArrowRight size={16} strokeWidth={1.75} />
        </IconButton>
      </div>

      <span aria-hidden="true" className="h-4 w-px shrink-0 bg-border" />

      <nav aria-label="当前位置" className="flex min-w-0 flex-1 items-baseline gap-2">
        {ancestors.map((item) => (
          <Fragment key={item.index}>
            <button
              className="shrink-0 font-mono text-xs whitespace-nowrap text-muted-foreground transition-colors hover:text-foreground hover:underline"
              type="button"
              onClick={() => jumpTo(item.index)}
            >
              {item.label}
            </button>
            <span aria-hidden="true" className="shrink-0 font-mono text-xs text-muted-foreground">
              /
            </span>
          </Fragment>
        ))}
        <span className="truncate text-sm font-medium text-foreground">{title}</span>
        {crumb?.meta ? (
          <span className="shrink-0 font-mono text-xs text-muted-foreground">{crumb.meta}</span>
        ) : null}
      </nav>

      {actions ? <div className="flex shrink-0 items-center gap-2">{actions}</div> : null}
    </div>
  );
}
