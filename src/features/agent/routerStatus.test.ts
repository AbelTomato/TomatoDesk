import { describe, expect, it } from "vitest";

import type { AgentRouterStatus } from "../../lib/api";
import { describeRouter } from "./routerStatus";

function status(overrides: Partial<AgentRouterStatus> = {}): AgentRouterStatus {
  return {
    mode: "ready",
    port: 8787,
    version: "0.2.0",
    instanceId: "abc",
    pid: 1234,
    models: [],
    detail: null,
    ...overrides,
  };
}

describe("describeRouter", () => {
  it("就绪时显示版本与模型数", () => {
    const badge = describeRouter(status({ models: ["a", "b", "c"] }));
    expect(badge.label).toBe("网关 0.2.0 · 3 模型");
    expect(badge.tone).toBe("outline");
  });

  it("就绪但没有模型时只显示版本", () => {
    expect(describeRouter(status()).label).toBe("网关 0.2.0");
  });

  it("没人监听时提示启动", () => {
    const badge = describeRouter(status({ mode: "absent", version: null, detail: null }));
    expect(badge.label).toBe("网关未启动");
    expect(badge.tone).toBe("warning");
    expect(badge.hint).toContain("127.0.0.1:8787");
  });

  it("版本过老与未启动是两件事", () => {
    const badge = describeRouter(status({ mode: "too_old", detail: "features 不含 chat" }));
    expect(badge.label).toBe("网关需升级");
    expect(badge.hint).toBe("features 不含 chat");
  });

  it("需要令牌时给出填令牌的提示", () => {
    expect(describeRouter(status({ mode: "token_required" })).label).toBe("网关需令牌");
  });

  it("端口被别的进程占用时用危险色", () => {
    const badge = describeRouter(status({ mode: "foreign" }));
    expect(badge.label).toBe("端口被占用");
    expect(badge.tone).toBe("destructive");
  });
});
