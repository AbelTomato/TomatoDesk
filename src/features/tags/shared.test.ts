import { describe, expect, it } from "vitest";

import type { TagWithCount } from "../../lib/api";
import { filterTags, findTagByName, mergeTargets } from "./shared";

const tags: TagWithCount[] = [
  { id: "tag-rust", name: "rust", count: 12 },
  { id: "tag-design", name: "设计", count: 5 },
  { id: "tag-Design", name: "Design", count: 1 },
];

describe("filterTags", () => {
  it("空关键词返回原列表，不改顺序", () => {
    expect(filterTags(tags, "   ")).toBe(tags);
    expect(filterTags(tags, "")).toBe(tags);
  });

  it("按名字包含匹配并忽略大小写", () => {
    expect(filterTags(tags, "RUS").map((tag) => tag.id)).toEqual(["tag-rust"]);
    expect(filterTags(tags, "design").map((tag) => tag.id)).toEqual(["tag-Design"]);
  });

  it("中文按原文包含匹配", () => {
    expect(filterTags(tags, "设").map((tag) => tag.id)).toEqual(["tag-design"]);
  });

  it("没有命中时返回空数组", () => {
    expect(filterTags(tags, "sqlite")).toEqual([]);
  });
});

describe("findTagByName", () => {
  it("撞名时找到另一个标签，忽略大小写与空格", () => {
    expect(findTagByName(tags, " DESIGN ", "tag-rust")?.id).toBe("tag-Design");
    expect(findTagByName(tags, "设计", "tag-Design")?.id).toBe("tag-design");
  });

  it("排除自己，改名成同一个名字不算冲突", () => {
    expect(findTagByName(tags, "rust", "tag-rust")).toBeNull();
  });

  it("空名字不触发合并引导", () => {
    expect(findTagByName(tags, "  ", "tag-rust")).toBeNull();
  });
});

describe("mergeTargets", () => {
  it("去掉自己，其余保持原有顺序", () => {
    expect(mergeTargets(tags, "tag-design").map((tag) => tag.id)).toEqual([
      "tag-rust",
      "tag-Design",
    ]);
  });
});
