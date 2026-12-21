import { describe, expect, it } from "vitest";

import { modelChoices, modelPlaceholder } from "./modelChoices";

describe("modelChoices", () => {
  it("当前模型不在列表时补到最前", () => {
    expect(modelChoices("offline-model", ["a", "b"])).toEqual(["offline-model", "a", "b"]);
  });

  it("当前模型已在列表时不重复", () => {
    expect(modelChoices("a", ["a", "b"])).toEqual(["a", "b"]);
  });

  it("空值不补进列表", () => {
    expect(modelChoices("", ["a", "b"])).toEqual(["a", "b"]);
  });
});

describe("modelPlaceholder", () => {
  it("没有模型时说未配置", () => {
    expect(modelPlaceholder([])).toBe("未配置模型");
  });

  it("有模型时空值代表默认", () => {
    expect(modelPlaceholder(["a"])).toBe("默认模型");
  });
});
