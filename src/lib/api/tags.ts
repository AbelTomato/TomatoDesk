/**
 * 标签：改名 / 合并 / 删除，以及「随手记 ↔ 标签」的绑定。
 */

import { call, preview } from "./client";

export interface Tag {
  id: string;
  name: string;
  color: string | null;
  createdAt: string;
}

/** 列表行上的标签：只带 id 与名字，颜色不参与展示。 */
export interface TagRef {
  id: string;
  name: string;
}

/** 标签导航页的一行。 */
export interface TagWithCount {
  id: string;
  name: string;
  count: number;
}

export interface CreateTagInput {
  name: string;
  color: string | null;
}

export async function listTags(): Promise<Tag[]> {
  const mocked = await preview((data) => data.tags);
  return mocked ?? call("list_tags");
}

/** 标签导航页：带使用次数，按次数降序。 */
export async function listTagsWithCounts(): Promise<TagWithCount[]> {
  const mocked = await preview((data) => data.tagCountsFor());
  return mocked ?? call("list_tags_with_counts");
}

/**
 * 标签页的主交互是改名 / 合并 / 删除，预览模式接一份就地更新的 mock，
 * 否则 `?preview` 下只能看卡片墙，任何操作都会报错。
 */
export async function renameTag(id: string, name: string): Promise<Tag> {
  const mocked = await preview((data) => data.renameTagFor(id, name));
  return mocked ?? call("rename_tag", { input: { id, name } });
}

/** 合并成功后直接返回新的计数列表，省一次往返。 */
export async function mergeTags(fromId: string, toId: string): Promise<TagWithCount[]> {
  const mocked = await preview((data) => data.mergeTagsFor(fromId, toId));
  return mocked ?? call("merge_tags", { input: { fromId, toId } });
}

export async function deleteTag(id: string): Promise<TagWithCount[]> {
  const mocked = await preview((data) => data.deleteTagFor(id));
  return mocked ?? call("delete_tag", { input: { id } });
}

export function createTag(input: CreateTagInput): Promise<Tag> {
  return call("create_tag", { input });
}

export function setCaptureTags(captureId: string, tagIds: string[]): Promise<Tag[]> {
  return call("set_capture_tags", { input: { captureId, tagIds } });
}

export async function getCaptureTags(captureId: string): Promise<Tag[]> {
  const mocked = await preview((data) => data.captureTags[captureId] ?? []);
  return mocked ?? call("get_capture_tags", { input: { captureId } });
}
