import { describe, expect, it } from "vitest";

import type { AgentProvider } from "../../lib/api";
import { pickDefaultProvider, resolveCurrentProvider } from "./agentRuntimeChoice";

function provider(overrides: Partial<AgentProvider> = {}): AgentProvider {
  return {
    id: "ta",
    kind: "acp",
    harness: "tomato_agent",
    label: "TomatoAgent",
    command: "ta",
    args: [],
    cwd: "C:/tmp",
    env: [],
    endpoint: "chat",
    mcpInjection: "acp",
    readonly: true,
    enabled: true,
    probeStatus: "ok",
    lastError: null,
    createdAt: "",
    updatedAt: "",
    ...overrides,
  };
}

describe("pickDefaultProvider", () => {
  it("探测通过优先，其次按 harness 优先级与 id", () => {
    const providers = [
      provider({ id: "custom", harness: "custom", probeStatus: "ok" }),
      provider({ id: "codex", harness: "codex", probeStatus: "ok" }),
      provider({ id: "ta", harness: "tomato_agent", probeStatus: "ok" }),
    ];
    expect(pickDefaultProvider(providers)?.id).toBe("ta");
  });

  it("不可用状态排在可用项之后", () => {
    const providers = [
      provider({ id: "ta", harness: "tomato_agent", probeStatus: "missing" }),
      provider({ id: "codex", harness: "codex", probeStatus: "ok" }),
    ];
    expect(pickDefaultProvider(providers)?.id).toBe("codex");
  });

  it("没有启用的 harness 时返回 null", () => {
    expect(pickDefaultProvider([provider({ enabled: false })])).toBeNull();
    expect(pickDefaultProvider([])).toBeNull();
  });
});

describe("resolveCurrentProvider", () => {
  it("未保存过选择时高亮自动选中的那个并标记 auto", () => {
    const providers = [provider({ id: "codex", harness: "codex" }), provider()];
    const resolved = resolveCurrentProvider(providers, null);
    expect(resolved.current?.id).toBe("ta");
    expect(resolved.auto).toBe(true);
  });

  it("保存过选择时用选中的那个", () => {
    const providers = [provider({ id: "codex", harness: "codex" }), provider()];
    const resolved = resolveCurrentProvider(providers, "codex");
    expect(resolved.current?.id).toBe("codex");
    expect(resolved.auto).toBe(false);
  });

  it("选择已失效（被删或禁用）时回退到自动挑选", () => {
    const providers = [
      provider({ id: "codex", harness: "codex" }),
      provider({ id: "disabled", harness: "custom", enabled: false }),
    ];
    expect(resolveCurrentProvider(providers, "ghost").auto).toBe(true);
    expect(resolveCurrentProvider(providers, "ghost").current?.id).toBe("codex");

    const disabled = resolveCurrentProvider(providers, "disabled");
    expect(disabled.auto).toBe(true);
    expect(disabled.current?.id).toBe("codex");
  });
});
