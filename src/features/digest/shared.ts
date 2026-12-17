/**
 * 朝闻夕拾页面的纯展示逻辑：日期格式化、状态文案与时长。
 *
 * 抽出来单独放，是因为列表、详情与设置页三处都要用同一套文案；
 * 也让这些不依赖 DOM 的规则可以直接跑单元测试。
 */

import type { StatusTone } from "../../components/ui";
import type { DigestDomain, DigestStatus } from "../../lib/api";

/** 列表里「今天还没有记录」的占位状态。 */
export type DigestRowStatus = DigestStatus | "none";

export const MAX_ATTEMPTS = 3;

export const domainLabels: Record<DigestDomain, string> = {
  politics: "时政",
  tech: "技术",
};

export const statusMeta: Record<
  DigestRowStatus,
  { label: string; tone: StatusTone; hint: string }
> = {
  success: { label: "已生成", tone: "success", hint: "当天的简报已生成完成。" },
  running: { label: "生成中", tone: "warning", hint: "正在抓取信源并总结，请稍候。" },
  failed: { label: "失败", tone: "danger", hint: "当天生成失败，可手动重试。" },
  none: { label: "未生成", tone: "neutral", hint: "今天还没有生成简报。" },
};

/** 本地时区的 `YYYY-MM-DD`；不能用 `toISOString()`，那是 UTC 日期。 */
export function todayString(now: Date = new Date()): string {
  const year = now.getFullYear();
  const month = String(now.getMonth() + 1).padStart(2, "0");
  const day = String(now.getDate()).padStart(2, "0");
  return `${year}-${month}-${day}`;
}

const WEEKDAYS = ["日", "一", "二", "三", "四", "五", "六"];

function parseDate(date: string): Date | null {
  const match = /^(\d{4})-(\d{2})-(\d{2})$/.exec(date);
  if (!match) return null;
  const parsed = new Date(Number(match[1]), Number(match[2]) - 1, Number(match[3]));
  return Number.isNaN(parsed.getTime()) ? null : parsed;
}

/** 列表行用：`12月17日 周四`；无法解析时原样返回。 */
export function formatDigestDate(date: string): string {
  const parsed = parseDate(date);
  if (!parsed) return date;
  return `${parsed.getMonth() + 1}月${parsed.getDate()}日 周${WEEKDAYS[parsed.getDay()]}`;
}

/** 详情标题用：`2026年12月17日 周四`。 */
export function formatDigestDateLong(date: string): string {
  const parsed = parseDate(date);
  if (!parsed) return date;
  return `${parsed.getFullYear()}年${parsed.getMonth() + 1}月${parsed.getDate()}日 周${WEEKDAYS[parsed.getDay()]}`;
}

/** 本地时间 `HH:mm`；空值或非法时间返回 `—`。 */
export function formatClock(value: string | null): string {
  if (!value) return "—";
  const date = new Date(value);
  if (Number.isNaN(date.getTime())) return "—";
  return `${String(date.getHours()).padStart(2, "0")}:${String(date.getMinutes()).padStart(2, "0")}`;
}

export function formatDuration(ms: number): string {
  if (!Number.isFinite(ms) || ms < 0) return "—";
  if (ms < 1000) return `${Math.round(ms)}ms`;
  return `${(ms / 1000).toFixed(1)}s`;
}

/** 失败后是否还会自动重试：用尽 3 次后停下来等手动触发。 */
export function canAutoRetry(attempt: number): boolean {
  return attempt < MAX_ATTEMPTS;
}

/** 手动生成按钮的文案。 */
export function generateLabel(status: DigestRowStatus | null): string {
  if (status === "success") return "重新生成";
  if (status === "failed") return "重试";
  if (status === "running") return "生成中…";
  return "立即生成";
}
