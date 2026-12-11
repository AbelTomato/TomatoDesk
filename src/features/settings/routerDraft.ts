import type {
  RouterConfig,
  RouterProviderConfig,
  RouterRouteConfig,
  RouterServerConfig,
  RouterWireApi,
} from "../../lib/api";

/**
 * Router 配置表单的纯逻辑层。
 *
 * 这里只有「结构 ↔ 表单」的转换，没有 React、没有 IPC：
 * `AgentSection` 负责状态与副作用，本文件负责「表单里填的东西最后会变成什么」。
 */

export interface ModelRow {
  rowId: string;
  client: string;
  upstream: string;
}

export interface ProviderDraft extends Omit<RouterProviderConfig, "models"> {
  rowId: string;
  /** 打开表单时的 id。改名后靠它把 Credential Manager 里的条目搬过去。 */
  originalId: string;
  /** 本次输入的新密钥。空表示不动——删除要用 `keyClear` 明说。 */
  keyInput: string;
  /** 勾上就在保存时删掉已有密钥。 */
  keyClear: boolean;
  /** Desk 不认识的字段（`auth` / `headers` / `compat`…），原样带回，不解释。 */
  extra: Record<string, unknown>;
  modelRows: ModelRow[];
}

export interface RouteDraft extends RouterRouteConfig {
  rowId: string;
}

export interface Draft {
  server: RouterServerConfig;
  providers: ProviderDraft[];
  routes: RouteDraft[];
}

/** 一次保存要写进 Credential Manager 的动作。 */
export interface KeyMutation {
  providerId: string;
  previousId: string | null;
  key: string;
  clear: boolean;
}

/**
 * Desk 认识的 provider 字段。其余键一律进 `extra` 原样回传。
 *
 * 不带回的后果很具体：`[providers.auth] type = "none"` 一丢，Router 的
 * `has_auth()` 就默认成「要密钥」，无鉴权上游在请求阶段失败，界面只剩上游 502。
 */
const PROVIDER_FIELDS = new Set([
  "id",
  "name",
  "base_url",
  "wire_api",
  "api_key_env",
  "models",
  "max_concurrency",
  "max_queue",
  "queue_timeout_ms",
  "cooldown_ms",
  "failure_threshold",
]);

export function unknownFields(provider: RouterProviderConfig): Record<string, unknown> {
  const extra: Record<string, unknown> = {};
  for (const [key, value] of Object.entries(provider)) {
    if (!PROVIDER_FIELDS.has(key)) extra[key] = value;
  }
  return extra;
}

let nextRowId = 0;

/** React key 用；与 provider 的业务 id 无关，改名不会重置。 */
export function rowId(): string {
  nextRowId += 1;
  return `row-${nextRowId}`;
}

export const WIRE_APIS: { value: RouterWireApi; label: string }[] = [
  { value: "chat", label: "chat" },
  { value: "responses", label: "responses" },
  { value: "messages", label: "messages" },
];

/** 新建 provider 的默认值与 Router 的 `Default` 保持一致，不填就等于填默认。 */
export function emptyProvider(index: number): ProviderDraft {
  return {
    rowId: rowId(),
    id: `provider${index + 1}`,
    name: "",
    base_url: "",
    wire_api: "chat",
    api_key_env: "",
    max_concurrency: 4,
    max_queue: 0,
    queue_timeout_ms: 800,
    cooldown_ms: 30_000,
    failure_threshold: 3,
    originalId: "",
    keyInput: "",
    keyClear: false,
    extra: {},
    modelRows: [],
  };
}

export function toDraft(config: RouterConfig): Draft {
  return {
    server: config.server,
    providers: config.providers.map((provider) => ({
      ...provider,
      name: provider.name ?? "",
      api_key_env: provider.api_key_env ?? "",
      rowId: rowId(),
      originalId: provider.id,
      keyInput: "",
      keyClear: false,
      extra: unknownFields(provider),
      modelRows: Object.entries(provider.models).map(([client, upstream]) => ({
        rowId: rowId(),
        client,
        upstream,
      })),
    })),
    routes: config.routes.map((route) => ({ ...route, rowId: rowId(), chain: [...route.chain] })),
  };
}

/** 表单 → `router.toml` 结构。空值统一收敛成省略，避免生成无意义的 diff。 */
export function toConfig(draft: Draft): RouterConfig {
  return {
    server: draft.server,
    providers: draft.providers.map((provider) => {
      const models: Record<string, string> = {};
      for (const row of provider.modelRows) {
        const client = row.client.trim();
        if (!client) continue;
        models[client] = row.upstream.trim();
      }
      return {
        // 不认识的字段放前面：显式字段同名时以表单为准。
        ...provider.extra,
        id: provider.id.trim(),
        name: provider.name?.trim() ? provider.name.trim() : null,
        base_url: provider.base_url.trim(),
        wire_api: provider.wire_api,
        // 不在这里编名字：已有值原样带回（手工配过的名字和凭据条目是配对的），
        // 空值留给后端——它知道这个 provider 到底有没有密钥。
        api_key_env: provider.api_key_env?.trim() ? provider.api_key_env.trim() : null,
        models,
        max_concurrency: provider.max_concurrency,
        max_queue: provider.max_queue,
        queue_timeout_ms: provider.queue_timeout_ms,
        cooldown_ms: provider.cooldown_ms,
        failure_threshold: provider.failure_threshold,
      };
    }),
    routes: draft.routes.map((route) => ({
      model: route.model.trim(),
      chain: route.chain,
    })),
  };
}

/**
 * 一次保存要先写哪些凭据。
 *
 * 顺序有意义：先写（含把改名前的凭据搬到新 id）再删除，配置落盘时网关才可能重载，
 * 那时密钥必须已经就位。没输入、没勾删除、也没改名的 provider 一概不碰。
 */
export function collectKeyMutations(draft: Draft, removedIds: string[]): KeyMutation[] {
  const mutations: KeyMutation[] = [];
  for (const provider of draft.providers) {
    const providerId = provider.id.trim();
    if (!providerId) continue;
    const renamed = provider.originalId !== "" && provider.originalId !== providerId;
    if (!provider.keyInput.trim() && !provider.keyClear && !renamed) continue;
    mutations.push({
      providerId,
      previousId: provider.originalId || null,
      key: provider.keyInput,
      clear: provider.keyClear,
    });
  }
  for (const providerId of removedIds) {
    mutations.push({ providerId, previousId: null, key: "", clear: true });
  }
  return mutations;
}

/**
 * 只读预览，不是“保存时会写什么”的权威：真正的 TOML 由 Rust 侧 `toml` 序列化。
 * 这里只做 `[[providers]]` 的最小投影，够用户在保存前确认结构。
 */
export function toTomlPreview(draft: Draft): string {
  const lines: string[] = ["# 预览：保存时由 Rust 侧重新序列化"];
  for (const provider of draft.providers) {
    lines.push("", "[[providers]]");
    lines.push(`id = ${JSON.stringify(provider.id)}`);
    lines.push(`base_url = ${JSON.stringify(provider.base_url)}`);
    lines.push(`wire_api = ${JSON.stringify(provider.wire_api)}`);
    if (provider.api_key_env) {
      lines.push(`api_key_env = ${JSON.stringify(provider.api_key_env)}`);
    } else {
      lines.push(`# api_key_env 由 Desk 在保存时按 id 派生（TOMATO_UPSTREAM_…）`);
    }
    for (const key of Object.keys(provider.extra)) {
      lines.push(`# ${key} 由 Desk 原样保留`);
    }
    for (const row of provider.modelRows) {
      if (row.client.trim()) {
        lines.push(`# models.${row.client} = ${row.upstream}`);
      }
    }
  }
  for (const route of draft.routes) {
    lines.push("", "[[routes]]");
    lines.push(`model = ${JSON.stringify(route.model)}`);
    lines.push(`chain = ${JSON.stringify(route.chain)}`);
  }
  return lines.join("\n");
}
