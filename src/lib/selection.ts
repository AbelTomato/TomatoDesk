/**
 * 选中项被移除（忽略、删除或不再符合筛选）之后该落在哪一条。
 *
 * `items` 传的是移除之后的列表，`removedIndex` 是它原来的位置：
 * 取原索引上的元素即原来的下一条，删掉最后一条时退到新的最后一条。
 * 列表已经空了就返回 `null`，由调用方把选中清掉。
 */
export function nextAfterRemoval<T>(items: readonly T[], removedIndex: number): T | null {
  if (items.length === 0) return null;
  const index = Math.min(Math.max(removedIndex, 0), items.length - 1);
  return items[index] ?? null;
}
