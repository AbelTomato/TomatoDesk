import { useCallback, useEffect, useMemo, useState } from "react";
import { openPath } from "@tauri-apps/plugin-opener";

import { Badge, Button, Input, Select, Textarea } from "../../components/ui";
import {
  ensureAgentGateway,
  getAgentRouterConfig,
  getAgentRouterStatus,
  saveAgentRouterConfig,
  saveAgentRouterKey,
  stopAgentGateway,
  type AgentGatewayReport,
  type RouterConfig,
  type RouterProviderConfig,
  type RouterRouteConfig,
  type RouterServerConfig,
  type RouterWireApi,
} from "../../lib/api";
import { Field } from "./Field";

/**
 * 网关配置表单。
 *
 * 四条约束决定了这里的形状：
 * 1. **真源是 `router.toml`。** 表单只是它的一个视图，路径直接显示出来；
 *    保存前由 Router 自己的 `--check` 判定，非法配置不落盘。
 * 2. **密钥不进文件。** 密钥随一次「保存」写入 Credential Manager，配置文件里
 *    只有变量名——而且这个名字也不再让人填：后端按 provider id 派生。
 * 3. **一次保存 = 一个动作。** 密钥、id 改名后的凭据迁移、配置落盘都在同一次
 *    提交里完成，避免「密钥存了但配置没保存」和「改了 id 密钥失联」。
 * 4. **外部改过的文件不覆盖。** 打开时记指纹，保存时带回；对不上就停下并提示重新加载。
 */

interface ModelRow {
  rowId: string;
  client: string;
  upstream: string;
}

type ProviderDraft = Omit<RouterProviderConfig, "models"> & {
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
};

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

function unknownFields(provider: RouterProviderConfig): Record<string, unknown> {
  const extra: Record<string, unknown> = {};
  for (const [key, value] of Object.entries(provider)) {
    if (!PROVIDER_FIELDS.has(key)) extra[key] = value;
  }
  return extra;
}

interface RouteDraft extends RouterRouteConfig {
  rowId: string;
}

interface Draft {
  server: RouterServerConfig;
  providers: ProviderDraft[];
  routes: RouteDraft[];
}

let nextRowId = 0;
function rowId(): string {
  nextRowId += 1;
  return `row-${nextRowId}`;
}

const WIRE_APIS: { value: RouterWireApi; label: string }[] = [
  { value: "chat", label: "chat · OpenAI 兼容" },
  { value: "responses", label: "responses · Codex" },
  { value: "messages", label: "messages · Anthropic" },
];

/** 新建 provider 的默认值与 Router 的 `Default` 保持一致，不填就等于填默认。 */
function emptyProvider(index: number): ProviderDraft {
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

function toDraft(config: RouterConfig): Draft {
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
function toConfig(draft: Draft): RouterConfig {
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

/** 前端预览用的派生名，规则与后端 `derive_api_key_env` 一致。 */
function previewEnvName(providerId: string): string {
  return `TOMATO_UPSTREAM_${providerId
    .trim()
    .replace(/[^A-Za-z0-9]/g, "_")
    .toUpperCase()}`;
}

function AgentSection() {
  const [draft, setDraft] = useState<Draft | null>(null);
  const [path, setPath] = useState("");
  const [hash, setHash] = useState<string | null>(null);
  const [keyProviders, setKeyProviders] = useState<string[]>([]);
  const [gateway, setGateway] = useState<AgentGatewayReport | null>(null);
  const [busy, setBusy] = useState(false);
  const [message, setMessage] = useState<string | null>(null);
  const [failed, setFailed] = useState(false);
  const [errors, setErrors] = useState<string[]>([]);
  const [stale, setStale] = useState(false);
  /** 文件不是合法 TOML：表单只读，保存一律拒绝。 */
  const [parseError, setParseError] = useState<string | null>(null);
  /** 点过一次「保存」但存在路段警告：第二次才真的写。 */
  const [acknowledged, setAcknowledged] = useState(false);
  /** 本次编辑里删掉的 provider id：保存时顺手清掉它们的凭据，别在凭据里留垃圾。 */
  const [removedIds, setRemovedIds] = useState<string[]>([]);

  const load = useCallback(async () => {
    const [view, report] = await Promise.all([
      getAgentRouterConfig(),
      getAgentRouterStatus().catch(() => null),
    ]);
    setDraft(toDraft(view.config));
    setPath(view.path);
    setHash(view.hash);
    setKeyProviders(view.keyProviders);
    setGateway(report);
    setStale(false);
    setErrors([]);
    setMessage(null);
    setParseError(view.parseError);
    setRemovedIds([]);
  }, []);

  useEffect(() => {
    void load().catch((error: unknown) => {
      setFailed(true);
      setMessage(error instanceof Error ? error.message : String(error));
    });
  }, [load]);

  const providerIds = useMemo(() => draft?.providers.map((provider) => provider.id) ?? [], [draft]);

  /**
   * 没被任何路由引用的 provider。不是错误（备用上游也是合法配置），
   * 但「配完发现对话页没模型」多半就是它，所以保存前必须说一声。
   */
  const orphanProviders = useMemo(() => {
    if (!draft) return [];
    const referenced = new Set(draft.routes.flatMap((route) => route.chain.map((id) => id.trim())));
    return draft.providers
      .map((provider) => provider.id.trim())
      .filter((id) => id && !referenced.has(id));
  }, [draft]);

  // 改了任何字段就撤销上一次的「仍要保存」：确认针对的是那一刻的配置。
  useEffect(() => {
    setAcknowledged(false);
  }, [draft]);

  const patchProvider = useCallback((rowId: string, patch: Partial<ProviderDraft>) => {
    setDraft((current) =>
      current
        ? {
            ...current,
            providers: current.providers.map((provider) =>
              provider.rowId === rowId ? { ...provider, ...patch } : provider,
            ),
          }
        : current,
    );
  }, []);

  const removeProvider = useCallback((rowId: string) => {
    setDraft((current) => {
      if (!current) return current;
      const removed = current.providers.find((provider) => provider.rowId === rowId);
      if (!removed) return current;
      // 已经保存过的 provider 才有凭据可清；新建又删掉的没有。
      if (removed.originalId) {
        setRemovedIds((ids) => [...new Set([...ids, removed.originalId])]);
      }
      return {
        ...current,
        providers: current.providers.filter((provider) => provider.rowId !== rowId),
        // 路由链里残留一个不存在的 provider，Router 会直接拒绝整份配置；
        // 顺手清掉，比让用户自己去找哪条链坏了友好。
        routes: current.routes.map((route) => ({
          ...route,
          chain: route.chain.filter((id) => id.trim() !== removed.id.trim()),
        })),
      };
    });
  }, []);

  const addRoute = useCallback(() => {
    setDraft((current) =>
      current
        ? {
            ...current,
            routes: [
              ...current.routes,
              { rowId: rowId(), model: "*", chain: providerIds.filter(Boolean).slice(0, 1) },
            ],
          }
        : current,
    );
  }, [providerIds]);

  const moveChain = useCallback((routeRowId: string, index: number, delta: number) => {
    setDraft((current) => {
      if (!current) return current;
      return {
        ...current,
        routes: current.routes.map((route) => {
          if (route.rowId !== routeRowId) return route;
          const target = index + delta;
          if (target < 0 || target >= route.chain.length) return route;
          const chain = [...route.chain];
          const [moved] = chain.splice(index, 1);
          chain.splice(target, 0, moved);
          return { ...route, chain };
        }),
      };
    });
  }, []);

  /**
   * 一次保存做完三件事：写凭据（含改名迁移）→ 落配置 → 重新加载。
   *
   * 顺序不能反：配置一落盘网关就会 reload，那时密钥必须已经在 Credential Manager 里。
   */
  const save = useCallback(async () => {
    if (!draft) return;
    if (orphanProviders.length > 0 && !acknowledged) {
      setAcknowledged(true);
      setFailed(false);
      setMessage("有 provider 没有被任何路由引用，确认后会照此保存。");
      return;
    }
    setBusy(true);
    setErrors([]);
    setStale(false);
    setAcknowledged(false);
    try {
      for (const provider of draft.providers) {
        const providerId = provider.id.trim();
        if (!providerId) continue;
        const renamed = provider.originalId !== "" && provider.originalId !== providerId;
        // 没输入、没勾删除、也没改名：这个 provider 的凭据不需要碰。
        if (!provider.keyInput.trim() && !provider.keyClear && !renamed) continue;
        await saveAgentRouterKey({
          providerId,
          previousId: provider.originalId || null,
          key: provider.keyInput,
          clear: provider.keyClear,
        });
      }
      for (const providerId of removedIds) {
        await saveAgentRouterKey({ providerId, clear: true });
      }

      const outcome = await saveAgentRouterConfig({ config: toConfig(draft), expectedHash: hash });
      setFailed(!outcome.saved);
      setStale(outcome.stale);
      setErrors(outcome.report?.errors.map((error) => `${error.code}：${error.message}`) ?? []);
      const text =
        outcome.saved && outcome.reload ? `${outcome.message}。${outcome.reload}` : outcome.message;
      if (outcome.saved) {
        // 重新读一遍：派生出来的变量名、改名后的「已有密钥」都要反映到界面上。
        await load();
      }
      setMessage(text);
    } catch (error) {
      setFailed(true);
      setMessage(error instanceof Error ? error.message : String(error));
    } finally {
      setBusy(false);
    }
  }, [draft, hash, load, orphanProviders.length, acknowledged, removedIds]);

  const toggleGateway = useCallback(async () => {
    setBusy(true);
    try {
      // 「重启」= 先停自己拉起的实例再重新判定；不是把所有实例都停掉。
      if (gateway?.source === "managed") {
        await stopAgentGateway();
      }
      const report = await ensureAgentGateway();
      setGateway(report);
      setMessage(report.status.detail ?? null);
      setFailed(report.source === "none");
    } catch (error) {
      setFailed(true);
      setMessage(error instanceof Error ? error.message : String(error));
    } finally {
      setBusy(false);
    }
  }, [gateway]);

  const stopGateway = useCallback(async () => {
    setBusy(true);
    try {
      await stopAgentGateway();
      setGateway(await getAgentRouterStatus().catch(() => null));
      setMessage("已停止 Desk 拉起的网关；用户自己启动的实例不受影响");
      setFailed(false);
    } catch (error) {
      setFailed(true);
      setMessage(error instanceof Error ? error.message : String(error));
    } finally {
      setBusy(false);
    }
  }, []);

  /** 打开真实文件；文件还不存在就打开所在目录，方便手工新建。 */
  const openConfigFile = useCallback(async () => {
    const folder = path.replace(/[\\/][^\\/]+$/, "");
    try {
      await openPath(path);
    } catch {
      try {
        await openPath(folder || ".");
      } catch (error) {
        setFailed(true);
        setMessage(error instanceof Error ? error.message : String(error));
      }
    }
  }, [path]);

  return (
    <section className="py-6">
      <div className="flex flex-wrap items-start justify-between gap-3">
        <div className="min-w-0 flex-1">
          <h3 className="text-sm font-bold tracking-tight">Agent 网关</h3>
          <p className="mt-1 text-sm leading-6 text-muted-foreground">
            对话页的模型来自这个网关。配置真源是下面这个文件；保存前会用 Router 自己的
            <code className="mx-1 rounded bg-muted px-1 py-0.5 text-xs">--check</code>
            校验，非法配置不会写入。
          </p>
        </div>
        <div className="flex shrink-0 gap-2">
          <Button size="sm" variant="outline" onClick={() => void toggleGateway()} disabled={busy}>
            {gateway?.source === "managed" ? "重启网关" : "启动网关"}
          </Button>
          <Button size="sm" variant="ghost" onClick={() => void stopGateway()} disabled={busy}>
            停止网关
          </Button>
        </div>
      </div>

      <div className="mt-3 flex flex-wrap items-center gap-2 text-xs text-muted-foreground">
        <Badge tone={gateway?.status.mode === "ready" ? "success" : "outline"}>
          {gateway
            ? gateway.status.mode === "ready"
              ? `就绪 · ${gateway.status.port}`
              : gateway.status.mode
            : "未探测"}
        </Badge>
        {gateway ? (
          <span className="min-w-0 break-all">
            {gateway.source === "attached" ? "使用外部实例 · " : ""}
            {gateway.status.detail ?? "—"}
          </span>
        ) : null}
        {/* 对话页只保留「需要用户动手」的提示；端口退化只影响 Codex Desktop 共用，
            放在这里说清楚就够了。 */}
        {gateway?.desktopNeedsConfig ? (
          <span className="min-w-0 break-all text-warning">
            非 8787 端口：Codex Desktop 需改配置才能共用这个实例
          </span>
        ) : null}
        <span className="min-w-0 break-all">{path}</span>
      </div>

      {message ? (
        <p className={`mt-3 text-sm ${failed ? "text-destructive" : "text-muted-foreground"}`}>
          {message}
        </p>
      ) : null}
      {parseError ? (
        <div className="mt-2 flex items-center gap-2">
          <span className="min-w-0 text-sm text-warning">{parseError}</span>
          <Button size="sm" variant="outline" onClick={() => void openConfigFile()}>
            打开文件
          </Button>
        </div>
      ) : null}
      {stale ? (
        <div className="mt-2 flex items-center gap-2">
          <span className="text-sm text-warning">文件被外部修改过，本次没有写入。</span>
          <Button size="sm" variant="outline" onClick={() => void load()}>
            重新加载
          </Button>
        </div>
      ) : null}
      {errors.length > 0 ? (
        <ul className="mt-2 space-y-1 text-sm text-destructive">
          {errors.map((error) => (
            <li key={error}>{error}</li>
          ))}
        </ul>
      ) : null}

      {draft ? (
        <>
          <div className="mt-5 space-y-3">
            {draft.providers.map((provider) => {
              // 改过 id 也要认得出「这个 provider 有密钥」：凭据还挂在旧 id 上，
              // 但保存时会被搬过来，界面不该在这期间显示成「没有密钥」。
              const hasKey =
                keyProviders.includes(provider.id) ||
                (provider.originalId !== "" && keyProviders.includes(provider.originalId));
              // 文件里写着 `auth.type = "none"`。贴了密钥后 Desk 会把这一段删掉，
              // 否则 Router 判定「不鉴权」，密钥永远发不出去。
              const authKind = (provider.extra.auth as { type?: unknown } | undefined)?.type;
              const markedKeyless =
                typeof authKind === "string" && authKind.toLowerCase() === "none";
              return (
                <div key={provider.rowId} className="rounded-lg border border-border p-3">
                  <div className="flex flex-wrap items-end gap-2">
                    <div className="w-40">
                      <Field label="id">
                        <Input
                          value={provider.id}
                          onChange={(event) =>
                            patchProvider(provider.rowId, { id: event.target.value })
                          }
                        />
                      </Field>
                    </div>
                    <div className="w-40">
                      <Field label="显示名">
                        <Input
                          value={provider.name ?? ""}
                          onChange={(event) =>
                            patchProvider(provider.rowId, { name: event.target.value })
                          }
                        />
                      </Field>
                    </div>
                    <div className="min-w-56 flex-1">
                      <Field
                        label="上游地址"
                        hint="OpenAI 兼容前缀，例如 https://relay.example.com/v1"
                      >
                        <Input
                          value={provider.base_url}
                          onChange={(event) =>
                            patchProvider(provider.rowId, { base_url: event.target.value })
                          }
                        />
                      </Field>
                    </div>
                    <div className="w-52">
                      <Field label="协议">
                        <Select
                          value={provider.wire_api}
                          onChange={(event) =>
                            patchProvider(provider.rowId, {
                              wire_api: event.target.value as RouterWireApi,
                            })
                          }
                        >
                          {WIRE_APIS.map((option) => (
                            <option key={option.value} value={option.value}>
                              {option.label}
                            </option>
                          ))}
                        </Select>
                      </Field>
                    </div>
                    <Button
                      size="sm"
                      variant="destructive"
                      onClick={() => removeProvider(provider.rowId)}
                    >
                      删除
                    </Button>
                  </div>

                  <div className="mt-3 grid gap-3 md:grid-cols-2">
                    <div>
                      <div className="flex items-center justify-between">
                        <span className="text-xs font-medium text-muted-foreground">模型映射</span>
                        <Button
                          size="sm"
                          variant="ghost"
                          onClick={() =>
                            patchProvider(provider.rowId, {
                              modelRows: [
                                ...provider.modelRows,
                                { rowId: rowId(), client: "", upstream: "" },
                              ],
                            })
                          }
                        >
                          加一行
                        </Button>
                      </div>
                      {provider.modelRows.length === 0 ? (
                        <p className="mt-1 text-xs text-muted-foreground">
                          不填表示不暴露任何模型，对话页会没有可选项。
                        </p>
                      ) : (
                        <div className="mt-1 space-y-1">
                          {provider.modelRows.map((row, index) => (
                            <div key={row.rowId} className="flex items-center gap-1">
                              <Input
                                placeholder="客户端模型名"
                                value={row.client}
                                onChange={(event) =>
                                  patchProvider(provider.rowId, {
                                    modelRows: provider.modelRows.map((item, itemIndex) =>
                                      itemIndex === index
                                        ? { ...item, client: event.target.value }
                                        : item,
                                    ),
                                  })
                                }
                              />
                              <span className="text-xs text-muted-foreground">→</span>
                              <Input
                                placeholder="上游模型名"
                                value={row.upstream}
                                onChange={(event) =>
                                  patchProvider(provider.rowId, {
                                    modelRows: provider.modelRows.map((item, itemIndex) =>
                                      itemIndex === index
                                        ? { ...item, upstream: event.target.value }
                                        : item,
                                    ),
                                  })
                                }
                              />
                              <Button
                                size="sm"
                                variant="ghost"
                                onClick={() =>
                                  patchProvider(provider.rowId, {
                                    modelRows: provider.modelRows.filter(
                                      (item) => item.rowId !== row.rowId,
                                    ),
                                  })
                                }
                              >
                                移除
                              </Button>
                            </div>
                          ))}
                        </div>
                      )}
                    </div>

                    <div>
                      <Field
                        label="上游密钥"
                        hint={
                          hasKey
                            ? "已存在系统凭据管理，不写进配置文件"
                            : "留空表示这个 provider 不需要鉴权"
                        }
                      >
                        <div className="flex items-center gap-2">
                          <Input
                            type="password"
                            placeholder={hasKey ? "已保存，留空表示不修改" : "粘贴上游密钥"}
                            value={provider.keyInput}
                            disabled={provider.keyClear}
                            onChange={(event) =>
                              patchProvider(provider.rowId, { keyInput: event.target.value })
                            }
                          />
                          {hasKey ? (
                            <label className="flex shrink-0 items-center gap-1 text-xs text-muted-foreground">
                              <input
                                type="checkbox"
                                checked={provider.keyClear}
                                onChange={(event) =>
                                  patchProvider(provider.rowId, {
                                    keyClear: event.target.checked,
                                    keyInput: event.target.checked ? "" : provider.keyInput,
                                  })
                                }
                              />
                              移除
                            </label>
                          ) : null}
                        </div>
                      </Field>
                      <p className="mt-1 text-xs text-muted-foreground">
                        环境变量名由 Desk 生成：
                        <code className="mx-1 rounded bg-muted px-1 py-0.5 text-xs">
                          {provider.api_key_env || previewEnvName(provider.id)}
                        </code>
                        {provider.api_key_env ? null : "（保存后写入）"}
                        {provider.originalId && provider.originalId !== provider.id.trim()
                          ? "；id 已改名，密钥会跟着迁移"
                          : ""}
                      </p>
                      {markedKeyless ? (
                        <p className="mt-1 text-xs text-warning">
                          该 provider 在文件里标记为「不鉴权」（auth.type =
                          none）。保存密钥后会删掉这一段，否则密钥发不出去。
                        </p>
                      ) : null}
                    </div>
                  </div>
                </div>
              );
            })}
            <Button
              size="sm"
              variant="outline"
              onClick={() =>
                setDraft((current) =>
                  current
                    ? {
                        ...current,
                        providers: [...current.providers, emptyProvider(current.providers.length)],
                      }
                    : current,
                )
              }
            >
              添加 provider
            </Button>
          </div>

          <div className="mt-6">
            <div className="flex items-center justify-between">
              <div>
                <h4 className="text-sm font-bold tracking-tight">路由链</h4>
                <p className="mt-1 text-xs text-muted-foreground">
                  一条链就是一个模型名到 provider 的尝试顺序；同一个模型可以有多条链。
                </p>
              </div>
              <Button size="sm" variant="ghost" onClick={addRoute}>
                加一条
              </Button>
            </div>
            {draft.routes.length === 0 ? (
              <p className="mt-2 text-xs text-muted-foreground">
                还没有路由：对话页拿不到任何模型。
              </p>
            ) : (
              <div className="mt-2 space-y-2">
                {draft.routes.map((route) => (
                  <div key={route.rowId} className="flex flex-wrap items-center gap-2">
                    <div className="w-48">
                      <Input
                        placeholder="模型名，例如 * 或 gpt-6-luna"
                        value={route.model}
                        onChange={(event) =>
                          setDraft((current) =>
                            current
                              ? {
                                  ...current,
                                  routes: current.routes.map((item) =>
                                    item.rowId === route.rowId
                                      ? { ...item, model: event.target.value }
                                      : item,
                                  ),
                                }
                              : current,
                          )
                        }
                      />
                    </div>
                    <div className="flex min-w-0 flex-1 flex-wrap items-center gap-1">
                      {route.chain.map((id, index) => (
                        <span
                          key={`${route.rowId}-${id}-${index}`}
                          className="inline-flex items-center gap-0.5 rounded border border-border px-1.5 py-0.5 text-xs"
                        >
                          <span className="font-mono">{id}</span>
                          <button
                            type="button"
                            className="px-0.5 text-muted-foreground hover:text-foreground"
                            onClick={() => moveChain(route.rowId, index, -1)}
                            aria-label="上移"
                          >
                            ↑
                          </button>
                          <button
                            type="button"
                            className="px-0.5 text-muted-foreground hover:text-foreground"
                            onClick={() => moveChain(route.rowId, index, 1)}
                            aria-label="下移"
                          >
                            ↓
                          </button>
                          <button
                            type="button"
                            className="px-0.5 text-muted-foreground hover:text-foreground"
                            onClick={() =>
                              setDraft((current) =>
                                current
                                  ? {
                                      ...current,
                                      routes: current.routes.map((item) =>
                                        item.rowId === route.rowId
                                          ? {
                                              ...item,
                                              chain: item.chain.filter((_, i) => i !== index),
                                            }
                                          : item,
                                      ),
                                    }
                                  : current,
                              )
                            }
                            aria-label="移除"
                          >
                            ×
                          </button>
                        </span>
                      ))}
                      <Select
                        aria-label="加入路由链"
                        className="w-32"
                        value=""
                        onChange={(event) => {
                          const id = event.target.value;
                          if (!id) return;
                          setDraft((current) =>
                            current
                              ? {
                                  ...current,
                                  routes: current.routes.map((item) =>
                                    item.rowId === route.rowId
                                      ? { ...item, chain: [...item.chain, id] }
                                      : item,
                                  ),
                                }
                              : current,
                          );
                        }}
                      >
                        <option value="">+ provider</option>
                        {providerIds
                          .filter((id) => id.trim() && !route.chain.includes(id))
                          .map((id) => (
                            <option key={id} value={id}>
                              {id}
                            </option>
                          ))}
                      </Select>
                    </div>
                    <Button
                      size="sm"
                      variant="ghost"
                      onClick={() =>
                        setDraft((current) =>
                          current
                            ? {
                                ...current,
                                routes: current.routes.filter((item) => item.rowId !== route.rowId),
                              }
                            : current,
                        )
                      }
                    >
                      移除
                    </Button>
                  </div>
                ))}
              </div>
            )}
          </div>

          {orphanProviders.length > 0 ? (
            <div className="mt-4 rounded-lg border border-warning/40 bg-warning/10 p-3">
              <p className="text-sm text-warning">
                这些 provider 没有被任何路由的链引用，它们的模型不会出现在对话页：
              </p>
              <ul className="mt-1 space-y-0.5 text-xs text-muted-foreground">
                {orphanProviders.map((id) => (
                  <li key={id} className="font-mono">
                    {id}
                  </li>
                ))}
              </ul>
              <p className="mt-1 text-xs text-muted-foreground">
                要让它生效，去上面的「路由链」把 id 加进某条链。备用上游可以忽略这条。
              </p>
            </div>
          ) : null}

          <div className="mt-5 flex items-center gap-2">
            <Button onClick={() => void save()} disabled={busy || parseError !== null}>
              {acknowledged && orphanProviders.length > 0 ? "仍要保存" : "保存并校验"}
            </Button>
            <Button variant="ghost" onClick={() => void openConfigFile()} disabled={!path}>
              打开配置文件
            </Button>
            <Button variant="ghost" onClick={() => void load()} disabled={busy}>
              放弃修改
            </Button>
            <span className="text-xs text-muted-foreground">
              {path ? (hash ? "已加载现有配置" : "将新建配置文件") : ""}
            </span>
          </div>

          <details className="mt-4">
            <summary className="cursor-pointer text-xs text-muted-foreground">
              原始 TOML（只读预览）
            </summary>
            <Textarea
              readOnly
              className="mt-2 min-h-40 font-mono text-xs"
              value={toTomlPreview(draft)}
            />
          </details>
        </>
      ) : null}
    </section>
  );
}

/**
 * 只读预览，不是“保存时会写什么”的权威：真正的 TOML 由 Rust 侧 `toml` 序列化。
 * 这里只做 `[[providers]]` 的最小投影，够用户在保存前确认结构。
 */
function toTomlPreview(draft: Draft): string {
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

export default AgentSection;
