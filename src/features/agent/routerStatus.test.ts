import { describe, expect, it } from "vitest";

import type {
  AgentGatewayReport,
  AgentProviderHealth,
  AgentRouterStatus,
  RouterConfig,
} from "../../lib/api";
import {
  describeProviders,
  describeRouter,
  liveModelsFrom,
  modelOptionsFrom,
  modelsFromConfig,
  routerModeLabel,
} from "./routerStatus";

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

function config(overrides: Partial<RouterConfig> = {}): RouterConfig {
  return {
    server: { listen: "127.0.0.1:8787" },
    providers: [],
    routes: [],
    ...overrides,
  };
}

describe("describeRouter", () => {
  it("就绪时什么都不显示：版本、模型数、端口不该占对话页的位置", () => {
    expect(describeRouter(report({ status: status({ models: ["a", "b", "c"] }) }))).toBeNull();
  });

  it("退到随机端口也不在对话页提示：那只影响 Codex Desktop 共用", () => {
    expect(
      describeRouter(report({ status: status({ port: 18787 }), desktopNeedsConfig: true })),
    ).toBeNull();
  });

  it("没人监听时提示启动，并给出启动动作", () => {
    const badge = describeRouter(
      report({ status: status({ mode: "absent", version: null, detail: null }), source: "none" }),
    );
    expect(badge?.label).toBe("网关未启动");
    expect(badge?.tone).toBe("warning");
    expect(badge?.hint).toContain("127.0.0.1:8787");
    expect(badge?.action).toBe("start");
  });

  it("附着在别人的实例上但端口空着时不给启动按钮", () => {
    const badge = describeRouter(
      report({ status: status({ mode: "absent", detail: null }), source: "attached" }),
    );
    expect(badge?.action).toBeNull();
  });

  it("版本过老与未启动是两件事", () => {
    const badge = describeRouter(
      report({
        status: status({ mode: "too_old", detail: "features 不含 chat" }),
        source: "attached",
      }),
    );
    expect(badge?.label).toBe("网关需升级");
    expect(badge?.hint).toBe("features 不含 chat");
    // 版本过老时不该给「启动」按钮：再起一个也是旧版本。
    expect(badge?.action).toBeNull();
  });

  it("需要令牌时给出填令牌的提示", () => {
    expect(describeRouter(report({ status: status({ mode: "token_required" }) }))?.label).toBe(
      "网关需令牌",
    );
  });

  it("端口被别的进程占用时用危险色", () => {
    const badge = describeRouter(report({ status: status({ mode: "foreign" }) }));
    expect(badge?.label).toBe("端口被占用");
    expect(badge?.tone).toBe("destructive");
  });
});

describe("routerModeLabel", () => {
  it("五种状态都有中文标签，设置页不露英文枚举", () => {
    const modes = ["ready", "absent", "too_old", "token_required", "foreign"] as const;
    const labels = modes.map((mode) => routerModeLabel(mode));
    expect(labels).toEqual(["就绪", "网关未启动", "网关需升级", "网关需令牌", "端口被占用"]);
    expect(labels.every((label) => /[\u4e00-\u9fa5]/.test(label))).toBe(true);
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

describe("modelsFromConfig", () => {
  it("合并显式路由与 provider 的模型映射", () => {
    const models = modelsFromConfig(
      config({
        providers: [
          {
            id: "relay",
            base_url: "https://relay.example.com/v1",
            wire_api: "chat",
            models: { "gpt-6-luna": "gpt-6-luna", "deepseek-v4.1-flash": "deepseek-chat" },
            max_concurrency: 4,
            max_queue: 0,
            queue_timeout_ms: 800,
            cooldown_ms: 30000,
            failure_threshold: 3,
          },
        ],
        routes: [{ model: "claude-opus-5-5", chain: ["relay"] }],
      }),
    );
    expect(models).toEqual(["claude-opus-5-5", "deepseek-v4.1-flash", "gpt-6-luna"]);
  });

  it("通配路由不算模型名", () => {
    expect(modelsFromConfig(config({ routes: [{ model: "*", chain: ["relay"] }] }))).toEqual([]);
  });

  it("空配置返回空数组而不是抛错", () => {
    expect(modelsFromConfig(config())).toEqual([]);
  });
});

describe("liveModelsFrom", () => {
  it("网关就绪且模型列表非空时返回去空白后的列表", () => {
    expect(liveModelsFrom(report({ status: status({ models: [" m1 ", "", "m2"] }) }))).toEqual([
      "m1",
      "m2",
    ]);
  });

  it("网关未就绪时返回 null：不能拿配置模型去猜", () => {
    expect(liveModelsFrom(report({ status: status({ mode: "absent" }) }))).toBeNull();
    expect(liveModelsFrom(report({ status: status({ mode: "token_required" }) }))).toBeNull();
    expect(liveModelsFrom(null)).toBeNull();
  });

  it("网关就绪但模型列表为空时返回 null", () => {
    expect(liveModelsFrom(report({ status: status({ models: [] }) }))).toBeNull();
    expect(liveModelsFrom(report({ status: status({ models: ["  ", ""] }) }))).toBeNull();
  });
});

describe("modelOptionsFrom", () => {
  it("网关就绪且非空时用 /v1/models", () => {
    expect(modelOptionsFrom(report({ status: status({ models: ["m2", "m1"] }) }), ["cfg"])).toEqual(
      ["m2", "m1"],
    );
  });

  it("网关离线或列表为空时回落到配置模型", () => {
    expect(modelOptionsFrom(report({ status: status({ mode: "absent" }) }), ["cfg"])).toEqual([
      "cfg",
    ]);
    expect(modelOptionsFrom(report({ status: status({ models: [] }) }), ["cfg"])).toEqual(["cfg"]);
    expect(modelOptionsFrom(null, ["cfg"])).toEqual(["cfg"]);
  });
});
