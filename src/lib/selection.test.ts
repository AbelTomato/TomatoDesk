import { describe, expect, it } from "vitest";

import { nextAfterRemoval } from "./selection";

describe("nextAfterRemoval", () => {
  it("lands on the row that took the removed row's place", () => {
    expect(nextAfterRemoval(["a", "b", "c"], 1)).toBe("b");
    expect(nextAfterRemoval(["a", "b"], 0)).toBe("a");
  });

  it("falls back to the last row when the tail was removed", () => {
    expect(nextAfterRemoval(["a", "b"], 2)).toBe("b");
    expect(nextAfterRemoval(["a"], 5)).toBe("a");
  });

  it("returns null once the list is empty and clamps negative indexes", () => {
    expect(nextAfterRemoval([], 3)).toBeNull();
    expect(nextAfterRemoval(["a", "b"], -1)).toBe("a");
  });
});
