/**
 * 同步记录的展示规则。
 *
 * 后端最多给 20 条，每条带一段错误文字，整块高度能到 1000px 以上，把下面的区块
 * 全推下去。这里只决定「默认看哪几条」：
 * - 非成功（`failed` / `running`）优先，失败记录始终可见；
 * - 其余名额用最近的成功记录补齐，默认总共 3 条；
 * - 剩下的收进 `<details>`，展开后列表自身限高滚动。
 *
 * 纯函数，不碰 DOM：排序、去重、截断都可以直接单测。
 */

import type { GithubSyncRun } from "../../lib/api";

export interface SyncRunsSummary {
  /** 最近一条记录，不论成功与否。 */
  latest: GithubSyncRun | null;
  /** 总条数，摘要行右侧显示。 */
  total: number;
  /** 默认渲染的记录：非成功优先，条数不超过 `limit`。 */
  visible: GithubSyncRun[];
  /** 收进 `<details>` 的其余记录，顺序与 `visible` 一致。 */
  hidden: GithubSyncRun[];
  hiddenCount: number;
  /** 是否存在失败记录：为真时非成功记录排在最前。 */
  failed: boolean;
}

/** 时间戳解析失败按最早处理，不让一条脏数据顶到列表最前。 */
function timeOf(run: GithubSyncRun): number {
  const value = Date.parse(run.startedAt);
  return Number.isNaN(value) ? 0 : value;
}

/**
 * 按时间倒序。同一时间戳用 id 倒序兜底：后端一次同步可能写入多条同一秒的记录，
 * 没有稳定的次级键时列表顺序会在每次渲染间抖动。
 */
export function sortRuns(runs: GithubSyncRun[]): GithubSyncRun[] {
  return [...runs].sort((a, b) => timeOf(b) - timeOf(a) || b.id.localeCompare(a.id));
}

export function summarizeRuns(runs: GithubSyncRun[], limit = 3): SyncRunsSummary {
  const sorted = sortRuns(runs);
  const size = Math.max(1, Math.floor(limit));

  // 先占名额的是非成功记录：失败与进行中比「又成功了一次」更值得看。
  const problems = sorted.filter((run) => run.status !== "succeeded").slice(0, size);
  const successes = sorted
    .filter((run) => run.status === "succeeded")
    .slice(0, size - problems.length);
  const visible = sortRuns([...problems, ...successes]);

  const shown = new Set(visible.map((run) => run.id));
  return {
    latest: sorted[0] ?? null,
    total: sorted.length,
    visible,
    hidden: sorted.filter((run) => !shown.has(run.id)),
    hiddenCount: sorted.length - visible.length,
    failed: sorted.some((run) => run.status === "failed"),
  };
}
