import { describe, expect, it } from "vitest";

import {
  canAutoRetry,
  formatDigestDate,
  formatDigestDateLong,
  formatDuration,
  generateLabel,
  todayString,
} from "./shared";

describe("digest shared helpers", () => {
  it("todayString 使用本地日期而不是 UTC", () => {
    // 本地时间 2026-12-17 00:30，若按 UTC 在东八区会落到前一天。
    expect(todayString(new Date(2026, 11, 17, 0, 30))).toBe("2026-12-17");
    expect(todayString(new Date(2026, 0, 5, 23, 59))).toBe("2026-01-05");
  });

  it("日期按中文习惯展示并带星期", () => {
    expect(formatDigestDate("2026-12-17")).toBe("12月17日 周四");
    expect(formatDigestDateLong("2026-12-17")).toBe("2026年12月17日 周四");
    expect(formatDigestDate("bad")).toBe("bad");
  });

  it("时长在毫秒与秒之间切换", () => {
    expect(formatDuration(320)).toBe("320ms");
    expect(formatDuration(1250)).toBe("1.3s");
    expect(formatDuration(-1)).toBe("—");
  });

  it("自动重试最多 3 次", () => {
    expect(canAutoRetry(1)).toBe(true);
    expect(canAutoRetry(2)).toBe(true);
    expect(canAutoRetry(3)).toBe(false);
  });

  it("生成按钮文案随状态变化", () => {
    expect(generateLabel("none")).toBe("立即生成");
    expect(generateLabel(null)).toBe("立即生成");
    expect(generateLabel("success")).toBe("重新生成");
    expect(generateLabel("failed")).toBe("重试");
    expect(generateLabel("running")).toBe("生成中…");
  });
});
