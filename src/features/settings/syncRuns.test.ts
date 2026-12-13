import { describe, expect, it } from "vitest";

import type { GithubSyncRun } from "../../lib/api";
import { sortRuns, summarizeRuns } from "./syncRuns";

let seq = 0;

/** 造一条记录：`at` 用分钟偏移，越早越小。 */
const run = (
  at: number,
  status: GithubSyncRun["status"] = "succeeded",
  id = `run-${String(++seq).padStart(2, "0")}`,
): GithubSyncRun => ({
  id,
  source: "github",
  startedAt: new Date(Date.UTC(2026, 11, 13, 10, at)).toISOString(),
  finishedAt:
    status === "running" ? null : new Date(Date.UTC(2026, 11, 13, 10, at + 1)).toISOString(),
  status,
  error: status === "failed" ? "401 Bad credentials" : null,
});

describe("summarizeRuns", () => {
  it("handles an empty history", () => {
    expect(summarizeRuns([])).toEqual({
      latest: null,
      total: 0,
      visible: [],
      hidden: [],
      hiddenCount: 0,
      failed: false,
    });
  });

  it("keeps the three newest runs when everything succeeded", () => {
    const summary = summarizeRuns([run(1), run(2), run(3), run(4), run(5)]);

    expect(summary.latest?.startedAt).toBe(run(5).startedAt);
    expect(summary.total).toBe(5);
    expect(summary.visible.map((item) => item.startedAt)).toEqual([
      run(5).startedAt,
      run(4).startedAt,
      run(3).startedAt,
    ]);
    expect(summary.hiddenCount).toBe(2);
    expect(summary.failed).toBe(false);
  });

  it("keeps a failure visible even when it is older than the successes", () => {
    const failed = run(2, "failed");
    const summary = summarizeRuns([run(5), run(4), run(3), failed]);

    expect(summary.failed).toBe(true);
    expect(summary.visible.map((item) => item.id)).toContain(failed.id);
    // 失败记录先占名额，只剩两个位置给成功记录。
    expect(summary.visible).toHaveLength(3);
    expect(summary.visible.filter((item) => item.status === "succeeded")).toHaveLength(2);
    // 展示顺序仍按时间倒序，不因为「优先」把失败顶到最前。
    expect(summary.visible[0].startedAt).toBe(run(5).startedAt);
  });

  it("never shows more than the limit when everything failed", () => {
    const runs = Array.from({ length: 6 }, (_, index) => run(index + 1, "failed"));
    const summary = summarizeRuns(runs);

    expect(summary.visible).toHaveLength(3);
    expect(summary.hiddenCount).toBe(3);
    expect(summary.visible.every((item) => item.status === "failed")).toBe(true);
  });

  it("counts the full history but only lists the limit", () => {
    const runs = Array.from({ length: 20 }, (_, index) => run(index + 1));
    const summary = summarizeRuns(runs);

    expect(summary.total).toBe(20);
    expect(summary.visible).toHaveLength(3);
    expect(summary.hiddenCount).toBe(17);
    expect(summary.visible.length + summary.hidden.length).toBe(20);
  });

  it("honours a custom limit", () => {
    const summary = summarizeRuns([run(1), run(2), run(3), run(4)], 1);

    expect(summary.visible).toHaveLength(1);
    expect(summary.visible[0].startedAt).toBe(run(4).startedAt);
    expect(summary.hiddenCount).toBe(3);
  });
});

describe("sortRuns", () => {
  it("breaks timestamp ties by id so the order is stable", () => {
    const a = run(5, "succeeded", "run-a");
    const b = run(5, "succeeded", "run-b");
    const c = run(5, "succeeded", "run-c");

    expect(sortRuns([a, b, c]).map((item) => item.id)).toEqual(["run-c", "run-b", "run-a"]);
    expect(sortRuns([c, a, b]).map((item) => item.id)).toEqual(["run-c", "run-b", "run-a"]);
  });

  it("puts unparseable timestamps last", () => {
    const broken: GithubSyncRun = { ...run(1), startedAt: "not-a-date" };
    const summary = summarizeRuns([broken, run(9)]);

    expect(summary.latest?.startedAt).toBe(run(9).startedAt);
    expect(summary.visible[summary.visible.length - 1].id).toBe(broken.id);
  });
});
