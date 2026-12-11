import { describe, expect, it } from "vitest";

import type { RouterConfig } from "../../lib/api";
import {
  collectKeyMutations,
  emptyProvider,
  toConfig,
  toDraft,
  toTomlPreview,
  unknownFields,
} from "./routerDraft";

const config = (overrides: Partial<RouterConfig> = {}): RouterConfig => ({
  server: { listen: "127.0.0.1:8787", require_auth: true },
  providers: [
    {
      id: "relay",
      name: "Relay",
      base_url: "https://relay.example.com/v1",
      wire_api: "chat",
      api_key_env: "TOMATO_UPSTREAM_RELAY",
      models: { "gpt-6": "gpt-6-luna" },
      max_concurrency: 4,
      max_queue: 0,
      queue_timeout_ms: 800,
      cooldown_ms: 30_000,
      failure_threshold: 3,
    },
  ],
  routes: [{ model: "*", chain: ["relay"] }],
  ...overrides,
});

describe("unknownFields / toConfig", () => {
  it("round-trips fields Desk does not understand", () => {
    const raw = {
      ...config().providers[0],
      auth: { type: "none" },
      headers: { "x-org": "tomato" },
      compat: { drop_temperature: true },
    } as RouterConfig["providers"][number];

    expect(unknownFields(raw)).toEqual({
      auth: { type: "none" },
      headers: { "x-org": "tomato" },
      compat: { drop_temperature: true },
    });

    const out = toConfig(toDraft(config({ providers: [raw] })));
    expect(out.providers[0]).toMatchObject({
      auth: { type: "none" },
      headers: { "x-org": "tomato" },
      compat: { drop_temperature: true },
    });
  });

  it("keeps known fields authoritative over extra on name collision", () => {
    const draft = toDraft(config());
    draft.providers[0].extra = { base_url: "https://stale.example.com/v1" };
    draft.providers[0].base_url = "https://fresh.example.com/v1";
    expect(toConfig(draft).providers[0].base_url).toBe("https://fresh.example.com/v1");
  });
});

describe("toConfig", () => {
  it("collapses empty values instead of writing blank lines", () => {
    const draft = toDraft(config());
    draft.providers[0].name = "   ";
    draft.providers[0].api_key_env = "";
    draft.providers[0].base_url = "  https://relay.example.com/v1  ";
    draft.providers[0].modelRows = [
      { rowId: "a", client: " gpt-6 ", upstream: " gpt-6-luna " },
      { rowId: "b", client: "   ", upstream: "ignored" },
    ];
    draft.routes[0].model = "  *  ";

    const out = toConfig(draft);
    expect(out.providers[0].name).toBeNull();
    expect(out.providers[0].api_key_env).toBeNull();
    expect(out.providers[0].base_url).toBe("https://relay.example.com/v1");
    expect(out.providers[0].models).toEqual({ "gpt-6": "gpt-6-luna" });
    expect(out.routes[0]).toEqual({ model: "*", chain: ["relay"] });
  });

  it("keeps an existing api_key_env untouched", () => {
    expect(toConfig(toDraft(config())).providers[0].api_key_env).toBe("TOMATO_UPSTREAM_RELAY");
  });

  it("defaults a new provider to the Router defaults", () => {
    const draft = toDraft(config());
    draft.providers.push(emptyProvider(1));
    expect(toConfig(draft).providers[1]).toMatchObject({
      id: "provider2",
      name: null,
      wire_api: "chat",
      api_key_env: null,
      models: {},
      max_concurrency: 4,
      cooldown_ms: 30_000,
      failure_threshold: 3,
    });
  });
});

describe("collectKeyMutations", () => {
  const draftOf = () => toDraft(config());

  it("migrates the credential when a saved provider is renamed", () => {
    const draft = draftOf();
    draft.providers[0].id = "relay-2";
    expect(collectKeyMutations(draft, [])).toEqual([
      { providerId: "relay-2", previousId: "relay", key: "", clear: false },
    ]);
  });

  it("writes a new key and clears on demand", () => {
    const draft = draftOf();
    draft.providers[0].keyInput = "sk-new";
    expect(collectKeyMutations(draft, [])[0]).toMatchObject({ key: "sk-new", clear: false });

    draft.providers[0].keyInput = "";
    draft.providers[0].keyClear = true;
    expect(collectKeyMutations(draft, [])[0]).toMatchObject({ key: "", clear: true });
  });

  it("skips providers that were not touched", () => {
    expect(collectKeyMutations(draftOf(), [])).toEqual([]);

    const blank = draftOf();
    blank.providers[0].keyInput = "   ";
    expect(collectKeyMutations(blank, [])).toEqual([]);

    // 新建的 provider 没有旧 id，不会触发迁移。
    const added = draftOf();
    added.providers.push({ ...emptyProvider(1), keyInput: "sk-new" });
    expect(collectKeyMutations(added, [])).toEqual([
      { providerId: "provider2", previousId: null, key: "sk-new", clear: false },
    ]);
  });

  it("ignores providers whose id was emptied, and appends removals last", () => {
    const draft = draftOf();
    draft.providers[0].id = "   ";
    draft.providers[0].keyInput = "sk-new";
    expect(collectKeyMutations(draft, ["gone"])).toEqual([
      { providerId: "gone", previousId: null, key: "", clear: true },
    ]);
  });
});

describe("toDraft", () => {
  it("normalizes optional fields and indexes model rows", () => {
    const draft = toDraft(
      config({
        providers: [
          {
            ...config().providers[0],
            name: null,
            api_key_env: null,
            models: { a: "a-up", b: "b-up" },
          },
        ],
      }),
    );
    expect(draft.providers[0].name).toBe("");
    expect(draft.providers[0].api_key_env).toBe("");
    expect(draft.providers[0].originalId).toBe("relay");
    expect(draft.providers[0].modelRows.map((row) => row.client)).toEqual(["a", "b"]);
    // rowId 只服务 React key，同一份配置解析两次不能撞。
    expect(draft.providers[0].rowId).not.toBe(toDraft(config()).providers[0].rowId);
    expect(draft.providers[0].modelRows[0].rowId).not.toBe(draft.providers[0].rowId);
  });
});

describe("toTomlPreview", () => {
  it("projects providers and routes without claiming to be the file", () => {
    const text = toTomlPreview(toDraft(config()));
    expect(text.split("\n")[0]).toContain("Rust 侧重新序列化");
    expect(text).toContain("[[providers]]");
    expect(text).toContain('id = "relay"');
    expect(text).toContain('api_key_env = "TOMATO_UPSTREAM_RELAY"');
    expect(text).toContain("[[routes]]");
    expect(text).toContain('chain = ["relay"]');
  });
});
