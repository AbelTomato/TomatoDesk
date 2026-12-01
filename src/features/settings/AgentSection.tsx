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

/**
 * 网关配置表单。
 *
 * 三条约束决定了这里的形状：
 * 1. **真源是 `router.toml`。** 表单只是它的一个视图，路径直接显示出来；
 *    保存前由 Router 自己的 `--check` 判定，非法配置不落盘。
 * 2. **密钥不进文件。** 每个 provider 单独一个「保存密钥」动作，写 Credential Manager；
 *    输入框永远是空的，只显示「已保存 / 未设置」。
 * 3. **外部改过的文件不覆盖。** 打开时记指纹，保存时带回；对不上就停下并提示重新加载。
 */

interface ModelRow {
  rowId: string;
  client: string;
  upstream: string;
}

type ProviderDraft = Omit<RouterProviderConfig, "models"> & {
  rowId: string;
  modelRows: ModelRow[];
};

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
        id: provider.id.trim(),
        name: provider.name?.trim() ? provider.name.trim() : null,
        base_url: provider.base_url.trim(),
        wire_api: provider.wire_api,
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

function Field({
  label,
  hint,
  children,
}: {
  label: string;
  hint?: string;
  children: React.ReactNode;
}) {
  return (
    <label className="block min-w-0">
      <span className="text-xs font-medium text-muted-foreground">{label}</span>
      {children}
      {hint ? <span className="mt-1 block text-xs text-muted-foreground">{hint}</span> : null}
    </label>
  );
}

function AgentSection() {
  const [draft, setDraft] = useState<Draft | null>(null);
  const [path, setPath] = useState("");
  const [hash, setHash] = useState<string | null>(null);
  const [keyProviders, setKeyProviders] = useState<string[]>([]);
  const [keyInputs, setKeyInputs] = useState<Record<string, string>>({});
  const [gateway, setGateway] = useState<AgentGatewayReport | null>(null);
  const [busy, setBusy] = useState(false);
  const [message, setMessage] = useState<string | null>(null);
  const [failed, setFailed] = useState(false);
  const [errors, setErrors] = useState<string[]>([]);
  const [stale, setStale] = useState(false);
  /** 文件不是合法 TOML：表单只读，保存一律拒绝。 */
  const [parseError, setParseError] = useState<string | null>(null);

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
  }, []);

  useEffect(() => {
    void load().catch((error: unknown) => {
      setFailed(true);
      setMessage(error instanceof Error ? error.message : String(error));
    });
  }, [load]);

  const providerIds = useMemo(() => draft?.providers.map((provider) => provider.id) ?? [], [draft]);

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
      return {
        ...current,
        providers: current.providers.filter((provider) => provider.rowId !== rowId),
        // 路由链里残留一个不存在的 provider，Router 会直接拒绝整份配置；
        // 顺手清掉，比让用户自己去找哪条链坏了友好。
        routes: current.routes.map((route) => ({
          ...route,
          chain: route.chain.filter((id) => id !== removed.id),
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

  const save = useCallback(async () => {
    if (!draft) return;
    setBusy(true);
    setErrors([]);
    setStale(false);
    try {
      const outcome = await saveAgentRouterConfig({ config: toConfig(draft), expectedHash: hash });
      setMessage(outcome.message);
      setFailed(!outcome.saved);
      setStale(outcome.stale);
      setErrors(outcome.report?.errors.map((error) => `${error.code}：${error.message}`) ?? []);
      if (outcome.saved) {
        setHash(outcome.hash);
        if (outcome.reload) setMessage(`${outcome.message}。${outcome.reload}`);
        setGateway(await getAgentRouterStatus().catch(() => null));
      }
    } catch (error) {
      setFailed(true);
      setMessage(error instanceof Error ? error.message : String(error));
    } finally {
      setBusy(false);
    }
  }, [draft, hash]);

  const saveKey = useCallback(
    async (providerId: string) => {
      const value = keyInputs[providerId] ?? "";
      try {
        const stored = await saveAgentRouterKey(providerId, value);
        setKeyProviders((current) =>
          stored
            ? [...new Set([...current, providerId])]
            : current.filter((id) => id !== providerId),
        );
        setKeyInputs((current) => ({ ...current, [providerId]: "" }));
        setFailed(false);
        setMessage(stored ? "密钥已保存到系统凭据管理" : "密钥已删除");
      } catch (error) {
        setFailed(true);
        setMessage(error instanceof Error ? error.message : String(error));
      }
    },
    [keyInputs],
  );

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
              const hasKey = keyProviders.includes(provider.id);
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
                      <Field label="密钥环境变量名" hint="文件里只写变量名；值保存在系统凭据管理">
                        <Input
                          placeholder="RELAY_API_KEY"
                          value={provider.api_key_env ?? ""}
                          onChange={(event) =>
                            patchProvider(provider.rowId, { api_key_env: event.target.value })
                          }
                        />
                      </Field>
                      <div className="mt-2 flex items-center gap-2">
                        <Input
                          type="password"
                          placeholder={hasKey ? "已保存，留空表示不修改" : "粘贴上游密钥"}
                          value={keyInputs[provider.id] ?? ""}
                          onChange={(event) =>
                            setKeyInputs((current) => ({
                              ...current,
                              [provider.id]: event.target.value,
                            }))
                          }
                        />
                        <Button
                          size="sm"
                          variant="outline"
                          onClick={() => void saveKey(provider.id)}
                          disabled={!provider.id.trim() || busy}
                        >
                          {hasKey ? "替换/删除" : "保存密钥"}
                        </Button>
                      </div>
                      <p className="mt-1 text-xs text-muted-foreground">
                        {hasKey
                          ? "该 provider 已保存密钥；输入框留空点按钮即删除。"
                          : "尚未保存密钥。"}
                      </p>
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

          <div className="mt-5 flex items-center gap-2">
            <Button onClick={() => void save()} disabled={busy || parseError !== null}>
              保存并校验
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
