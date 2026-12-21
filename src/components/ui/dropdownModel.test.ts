import { describe, expect, it } from "vitest";

import {
  initialActiveIndex,
  moveActiveIndex,
  selectedOption,
  type DropdownOption,
} from "./dropdownModel";

const OPTIONS: DropdownOption[] = [
  { value: "a", label: "A" },
  { value: "b", label: "B" },
  { value: "c", label: "C" },
];

const WITH_DISABLED: DropdownOption[] = [
  { value: "a", label: "A" },
  { value: "b", label: "B", disabled: true },
  { value: "c", label: "C" },
];

describe("selectedOption", () => {
  it("返回当前值对应的选项", () => {
    expect(selectedOption(OPTIONS, "b")?.label).toBe("B");
  });

  it("值不在列表里时返回 undefined", () => {
    expect(selectedOption(OPTIONS, "missing")).toBeUndefined();
  });
});

describe("initialActiveIndex", () => {
  it("优先高亮当前值", () => {
    expect(initialActiveIndex(OPTIONS, "c")).toBe(2);
  });

  it("当前值缺失时落到第一个可用项", () => {
    expect(initialActiveIndex(OPTIONS, "")).toBe(0);
  });

  it("当前值被禁用时跳过它", () => {
    expect(initialActiveIndex(WITH_DISABLED, "b")).toBe(0);
  });

  it("列表为空或全部禁用时返回 -1", () => {
    expect(initialActiveIndex([], "a")).toBe(-1);
    expect(initialActiveIndex([{ value: "a", label: "A", disabled: true }], "a")).toBe(-1);
  });
});

describe("moveActiveIndex", () => {
  it("上下移动并首尾循环", () => {
    expect(moveActiveIndex(OPTIONS, 2, "ArrowDown")).toBe(0);
    expect(moveActiveIndex(OPTIONS, 0, "ArrowUp")).toBe(2);
  });

  it("Home / End 落到首尾可用项", () => {
    expect(moveActiveIndex(OPTIONS, 1, "Home")).toBe(0);
    expect(moveActiveIndex(OPTIONS, 1, "End")).toBe(2);
  });

  it("跳过禁用项", () => {
    expect(moveActiveIndex(WITH_DISABLED, 0, "ArrowDown")).toBe(2);
    expect(moveActiveIndex(WITH_DISABLED, 2, "ArrowUp")).toBe(0);
  });

  it("当前高亮失效时按方向落到边界可用项", () => {
    expect(moveActiveIndex(OPTIONS, -1, "ArrowDown")).toBe(0);
    expect(moveActiveIndex(OPTIONS, 99, "ArrowUp")).toBe(2);
  });

  it("没有可用项时返回 -1", () => {
    expect(moveActiveIndex([], 0, "ArrowDown")).toBe(-1);
    expect(moveActiveIndex([{ value: "a", label: "A", disabled: true }], 0, "End")).toBe(-1);
  });
});
