import type { TagWithCount } from "../../lib/api";

/**
 * 标签页的本地过滤：只看标签名，忽略大小写前后空格。
 * 计数不参与匹配——用户找标签时记得的是名字，不是它挂了多少条。
 */
export function filterTags(tags: TagWithCount[], query: string): TagWithCount[] {
  const keyword = query.trim().toLowerCase();
  if (!keyword) return tags;
  return tags.filter((tag) => tag.name.toLowerCase().includes(keyword));
}

/**
 * 改名撞名后用来找「要合并进哪一个」：与后端一样按 NOCASE 比较。
 * 找不到时返回 null，说明冲突不来自当前列表（例如别处刚建的标签），交给错误提示兜底。
 */
export function findTagByName(
  tags: TagWithCount[],
  name: string,
  excludeId: string,
): TagWithCount | null {
  const target = name.trim().toLowerCase();
  if (!target) return null;
  return tags.find((tag) => tag.id !== excludeId && tag.name.toLowerCase() === target) ?? null;
}

/** 合并目标候选：合并到自己没有意义，其余按名次原样保留。 */
export function mergeTargets(tags: TagWithCount[], tagId: string): TagWithCount[] {
  return tags.filter((tag) => tag.id !== tagId);
}
