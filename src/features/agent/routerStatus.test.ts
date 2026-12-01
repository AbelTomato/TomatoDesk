import { describe, expect, it } from "vitest";

import type { AgentGatewayReport, AgentProviderHealth, AgentRouterStatus } from "../../lib/api";
import { describeProviders, describeRouter } from "./routerStatus";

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

function provider(overrides: Partial<AgentProviderHealth> = {}): AgentProviderHealth {
  return {
    id: "openai",
    wireApi: "responses",
    breaker: "closed",
    inflight: 0,
    queueDepth: 0,
    lastError: null,
    ...overrides,
  };
}

function report(overrides: Partial<AgentGatewayReport> = {}): AgentGatewayReport {
  return {
    status: status(),
    source: "managed",
    providers: [],
    desktopNeedsConfig: false,
    ...overrides,
  };
}

describe("describeRouter", () => {
  it("就绪时显示版本与模型数", () => {
    const badge = describeRouter(report({ status: status({ models: ["a", "b", "c"] }) }));
    expect(badge.label).toBe("网关 0.2.0 · 3 模型");
    expect(badge.tone).toBe("outline");
    expect(badge.action).toBeNull();
  });

  it("就绪但没有模型时只显示版本", () => {
    expect(describeRouter(report()).label).toBe("网关 0.2.0");
  });

  it("附着在别人的实例上时标明外部", () => {
    const badge = describeRouter(report({ source: "attached" }));
    expect(badge.label).toBe("外部 · 网关 0.2.0");
  });

  it("没人监听时提示启动，并给出启动动作", () => {
    const badge = describeRouter(
      report({ status: status({ mode: "absent", version: null, detail: null }), source: "none" }),
    );
    expect(badge.label).toBe("网关未启动");
    expect(badge.tone).toBe("warning");
    expect(badge.hint).toContain("127.0.0.1:8787");
    expect(badge.action).toBe("start");
  });

  it("版本过老与未启动是两件事", () => {
    const badge = describeRouter(
      report({
        status: status({ mode: "too_old", detail: "features 不含 chat" }),
        source: "attached",
      }),
    );
    expect(badge.label).toBe("网关需升级");
    expect(badge.hint).toBe("features 不含 chat");
    // 版本过老时不该给「启动」按钮：再起一个也是旧版本。
    expect(badge.action).toBeNull();
  });

  it("需要令牌时给出填令牌的提示", () => {
    expect(describeRouter(report({ status: status({ mode: "token_required" }) })).label).toBe(
      "网关需令牌",
    );
  });

  it("端口被别的进程占用时用危险色", () => {
    const badge = describeRouter(report({ status: status({ mode: "foreign" }) }));
    expect(badge.label).toBe("端口被占用");
    expect(badge.tone).toBe("destructive");
  });

  it("退到随机端口时提示 Desktop 需改配置", () => {
    const badge = describeRouter(
      report({ status: status({ port: 18787 }), desktopNeedsConfig: true }),
    );
    // 只写进悬停等于没写：端口号必须摆在标签上才看得见。
    expect(badge.label).toContain("端口 18787");
    expect(badge.hint).toContain("Codex Desktop 需改配置");
  });
});

describe("describeProviders", () => {
  it("全部健康时不占位置", () => {
    expect(
      describeProviders(report({ providers: [provider(), provider({ id: "b" })] })),
    ).toBeNull();
  });

  it("没有后端列表时也不占位置", () => {
    expect(describeProviders(report())).toBeNull();
  });

  it("有熔断时用危险色并带上最后一条错误", () => {
    const badge = describeProviders(
      report({
        providers: [
          provider({ breaker: "open", lastError: "401 invalid api key", queueDepth: 3 }),
          provider({ id: "b" }),
        ],
      }),
    );
    expect(badge?.label).toBe("1 后端熔断");
    expect(badge?.tone).toBe("destructive");
    expect(badge?.hint).toContain("401 invalid api key");
    expect(badge?.hint).toContain("排队 3");
  });

  it("只有半开时用警告色：正在恢复，不用用户动手", () => {
    const badge = describeProviders(report({ providers: [provider({ breaker: "half_open" })] }));
    expect(badge?.label).toBe("1 后端恢复中");
    expect(badge?.tone).toBe("warning");
  });
});
