import { X } from "lucide-react";

import { AddButton, Chip, IconButton, Input, Select } from "../../components/ui";
import type { RouteDraft } from "./routerDraft";

/**
 * 路由链编辑器：模型名 → 有序 provider 链。
 *
 * 链本身是数组，顺序就是尝试顺序，所以只有「上移 / 下移」没有拖拽——
 * 键盘和触屏都能按到，且不需要为一个 3 行的小列表引入拖拽依赖。
 */
interface RouteChainEditorProps {
  routes: RouteDraft[];
  /** 候选项：所有 provider 的 id，含尚未保存的新建项。 */
  providerIds: string[];
  onAddRoute: () => void;
  onChangeRoute: (rowId: string, patch: Partial<RouteDraft>) => void;
  onRemoveRoute: (rowId: string) => void;
}

function RouteChainEditor({
  routes,
  providerIds,
  onAddRoute,
  onChangeRoute,
  onRemoveRoute,
}: RouteChainEditorProps) {
  /** 调整链内位置。越界时原样返回，界面不会因为点边界的箭头而抖动。 */
  const move = (chain: string[], index: number, delta: number): string[] => {
    const target = index + delta;
    if (target < 0 || target >= chain.length) return chain;
    const next = [...chain];
    const [moved] = next.splice(index, 1);
    next.splice(target, 0, moved);
    return next;
  };

  return (
    <div className="mt-6">
      <div className="flex items-center justify-between">
        <div>
          <h4 className="text-sm font-bold tracking-tight">Route Chain</h4>
        </div>
        <AddButton title="加一条路由" onClick={onAddRoute} />
      </div>
      {routes.length === 0 ? (
        <p className="mt-2 text-xs text-muted-foreground">还没有路由</p>
      ) : (
        <div className="mt-2 space-y-2">
          {routes.map((route) => (
            <div key={route.rowId} className="flex flex-wrap items-center gap-2">
              <div className="w-48">
                <Input
                  placeholder="模型名，例如 * 或 gpt-6-luna"
                  value={route.model}
                  onChange={(event) => onChangeRoute(route.rowId, { model: event.target.value })}
                />
              </div>
              <div className="flex min-w-0 flex-1 flex-wrap items-center gap-1">
                {route.chain.map((id, index) => (
                  <Chip
                    key={`${route.rowId}-${id}-${index}`}
                    onMoveUp={() =>
                      onChangeRoute(route.rowId, { chain: move(route.chain, index, -1) })
                    }
                    onMoveDown={() =>
                      onChangeRoute(route.rowId, { chain: move(route.chain, index, 1) })
                    }
                    onRemove={() =>
                      onChangeRoute(route.rowId, {
                        chain: route.chain.filter((_, itemIndex) => itemIndex !== index),
                      })
                    }
                  >
                    {id}
                  </Chip>
                ))}
                <Select
                  aria-label="加入路由链"
                  className="w-32"
                  value=""
                  onChange={(event) => {
                    const id = event.target.value;
                    if (!id) return;
                    onChangeRoute(route.rowId, { chain: [...route.chain, id] });
                  }}
                >
                  <option value="">+ provider</option>
                  {providerIds
                    .filter((id) => id.trim() && !route.chain.includes(id))
                    .map((id) => (
                      <option key={id} value={id}>
                        {id}
                      </option>
                    ))}
                </Select>
              </div>
              <IconButton label="移除这条路由" onClick={() => onRemoveRoute(route.rowId)}>
                <X size={14} strokeWidth={1.75} aria-hidden />
              </IconButton>
            </div>
          ))}
        </div>
      )}
    </div>
  );
}

export default RouteChainEditor;
