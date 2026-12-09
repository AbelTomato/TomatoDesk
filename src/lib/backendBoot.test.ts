import { describe, expect, it, vi } from "vitest";

import { isBackendNotReady, retryWhileBooting } from "./backendBoot";

const noSleep = () => Promise.resolve();

describe("isBackendNotReady", () => {
  it("recognises the message Tauri returns before the state is managed", () => {
    expect(
      isBackendNotReady(
        "state not managed for field `database` on command `list_tags`. You must call `.manage()` before using this command",
      ),
    ).toBe(true);
    expect(isBackendNotReady({ message: "state not managed for field `agent`" })).toBe(true);
  });

  it("leaves every other failure alone", () => {
    expect(isBackendNotReady("database is locked")).toBe(false);
    expect(isBackendNotReady({ code: "internal", message: "写入失败" })).toBe(false);
    expect(isBackendNotReady(null)).toBe(false);
    expect(isBackendNotReady(undefined)).toBe(false);
  });
});

describe("retryWhileBooting", () => {
  const booting = "state not managed for field `database` on command `list_tags`";

  it("keeps trying while the backend is still booting", async () => {
    const run = vi
      .fn<() => Promise<string>>()
      .mockRejectedValueOnce(booting)
      .mockRejectedValueOnce(booting)
      .mockResolvedValueOnce("ok");

    await expect(retryWhileBooting(run, { sleep: noSleep })).resolves.toBe("ok");
    expect(run).toHaveBeenCalledTimes(3);
  });

  it("gives up after the budget and surfaces the original failure", async () => {
    const run = vi.fn<() => Promise<string>>().mockRejectedValue(booting);

    await expect(retryWhileBooting(run, { attempts: 3, sleep: noSleep })).rejects.toBe(booting);
    expect(run).toHaveBeenCalledTimes(3);
  });

  it("does not retry a real failure", async () => {
    const run = vi.fn<() => Promise<string>>().mockRejectedValue("database is locked");

    await expect(retryWhileBooting(run, { sleep: noSleep })).rejects.toBe("database is locked");
    expect(run).toHaveBeenCalledTimes(1);
  });
});
