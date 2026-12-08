import { describe, expect, it } from "vitest";

import { failureLabel, knownFailureCodes } from "./failureLabels";

/**
 * 后端会送给 UI 的全部 code。
 *
 * 三处真源：`infrastructure/agent/acp/error.rs`（AcpError::code）、
 * `application/agent/failure.rs`（classify 的覆盖码）、
 * `infrastructure/agent/drivers/mod.rs`（DriverError::code）。
 * 新增一个码却忘了配文案，用户就会看到 `gateway_not_ready` 这种裸字符串。
 */
const backendCodes = [
  "spawn_failed",
  "handshake_failed",
  "protocol_error",
  "timeout",
  "cancelled",
  "harness_exited",
  "harness_config_missing",
  "request_rejected",
  "llm_auth_failed",
  "llm_rate_limited",
  "llm_unreachable",
  "mcp_startup_failed",
  "invalid_provider",
  "gateway_not_ready",
  "missing_config",
  "unsupported_harness",
  "interrupted_by_restart",
  "invalid_request",
  "not_found",
  "database_error",
  "agent_disabled",
];

describe("failureLabel", () => {
  it("覆盖后端全部 code，不漏成裸字符串", () => {
    const missing = backendCodes.filter((code) => !knownFailureCodes.includes(code));
    expect(missing).toEqual([]);
  });

  it("每个 code 的文案互不相同：同一个失败不该有两种名字，两种失败也不该共用一个名字", () => {
    const texts = knownFailureCodes.map((code) => failureLabel(code));
    expect(new Set(texts).size).toBe(texts.length);
  });

  it("未知 code 原样透出，不吞信息", () => {
    expect(failureLabel("some_new_code")).toBe("some_new_code");
  });

  it("空 code 落到通用文案", () => {
    expect(failureLabel(null)).toBe("生成失败");
    expect(failureLabel(undefined)).toBe("生成失败");
  });

  it("关网关后是可读的中文，而不是 code", () => {
    expect(failureLabel("gateway_not_ready")).toContain("网关未就绪");
  });
});
