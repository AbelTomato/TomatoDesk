/**
 * 侧栏收起后的浮动入口栏。
 *
 * 目的只有一个：让「收起」与「展开」落在同一视野的相邻位置。收起后这一栏出现在内容区
 * 左上角，与侧栏头部那颗折叠按钮同一行高；展开后它淡出并 `inert`，键盘不会 Tab 进
 * 一组看不见的按钮。
 *
 * 常驻挂载、只切透明度：宽度过渡的中途条件挂载会让元素闪现。不写投影、不用
 * `backdrop-blur`——设计语言只允许浮层用模糊，这里靠描边与不透明底立起来。
 */

import { PanelLeft } from "lucide-react";

import { AddButton, IconButton, cn } from "../../components/ui";

interface SidebarRailProps {
  /** 侧栏是否已展开。展开时这一栏淡出，同时退出 Tab 序。 */
  open: boolean;
  onExpand: () => void;
  onNew: () => void;
}

function SidebarRail({ open, onExpand, onNew }: SidebarRailProps) {
  return (
    <div
      aria-hidden={open ? true : undefined}
      inert={open}
      className={cn(
        // 3px + 1px 上边框 + 4px 内边距 = 8px，与侧栏头部 `py-2` 里那颗 28px 折叠按钮同高。
        "absolute top-[3px] left-2 z-10 flex flex-col gap-1 rounded-lg border border-border bg-background p-1",
        "transition-opacity duration-150",
        open ? "pointer-events-none opacity-0" : "opacity-100",
      )}
    >
      {/* 顺序镜像侧栏头部：折叠在上、新对话在下，手指不用换位置。 */}
      <IconButton label="展开会话列表" onClick={onExpand}>
        <PanelLeft size={16} strokeWidth={1.75} aria-hidden />
      </IconButton>
      <AddButton title="新对话" onClick={onNew} />
    </div>
  );
}

export default SidebarRail;
