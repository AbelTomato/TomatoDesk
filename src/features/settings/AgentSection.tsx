import { useCallback, useEffect, useMemo, useState } from "react";
import { openPath } from "@tauri-apps/plugin-opener";

import { AddButton, Button, StatusIcon, Textarea } from "../../components/ui";
import {
  ensureAgentGateway,
  getAgentRouterConfig,
  getAgentRouterStatus,
  reloadAgentGateway,
  saveAgentRouterConfig,
  saveAgentRouterKey,
  stopAgentGateway,
  type AgentGatewayReport,
} from "../../lib/api";
import { routerModeLabel } from "../agent/routerStatus";
import ProviderCard from "./ProviderCard";
import RouteChainEditor from "./RouteChainEditor";
import Section from "./Section";
import {
  collectKeyMutations,
  emptyProvider,
  rowId,
  toConfig,
  toDraft,
  toTomlPreview,
  type Draft,
  type ProviderDraft,
  type RouteDraft,
} from "./routerDraft";

/**
 * 网关配置表单。
 *
 * 四条约束决定了这里的形状：
 * 1. **真源是 `router.toml`。** 表单只是它的一个视图，路径直接显示出来。
 * 2. **保存只做形状校验。** v1.0.1 起不再起 `--check` 子进程：那条链路是全流程
 *    唯一没有超时的 await，对端不退出就会让按钮一直转圈。语义错误留给网关在
 *    重载时用原话拒绝。
 * 3. **保存与重载分开。** 保存落盘即返回；重载在后台跑，失败只提示，不回滚。
 * 4. **密钥不进文件。** 密钥随一次「保存」写入 Credential Manager，配置文件里
 *    只有变量名——而且这个名字也不再让人填：后端按 provider id 派生。
 */

/** 给一次 IPC 调用加兜底：后端出问题时按钮不能永远停在「保存中」。 */
function withTimeout<T>(promise: Promise<T>, ms: number, message: string): Promise<T> {
  return Promise.race([
    promise,
    new Promise<T>((_, reject) => {
      window.setTimeout(() => reject(new Error(message)), ms);
    }),
  ]);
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
  /** 文件不是合法 TOML：表单只读，保存一律拒绝。 */
  const [parseError, setParseError] = useState<string | null>(null);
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

  const changeRoute = useCallback((rowId: string, patch: Partial<RouteDraft>) => {
    setDraft((current) =>
      current
        ? {
            ...current,
            routes: current.routes.map((route) =>
              route.rowId === rowId ? { ...route, ...patch } : route,
            ),
          }
        : current,
    );
  }, []);

  const removeRoute = useCallback((rowId: string) => {
    setDraft((current) =>
      current
        ? { ...current, routes: current.routes.filter((route) => route.rowId !== rowId) }
        : current,
    );
  }, []);

  /**
   * 保存之后的网关同步：能重载就重载，没在跑就顺手拉起一次。
   *
   * 不阻塞保存结果，也不把失败当成保存失败——文件已经落盘，用户下一步要的是
   * 「能不能马上聊」，而不是一个需要自己再点一次的按钮。
   */
  const syncGateway = useCallback(async () => {
    try {
      const reloaded = await reloadAgentGateway();
      if (reloaded.reloaded) {
        setGateway(await getAgentRouterStatus().catch(() => null));
        setMessage((current) => `${current ?? "已保存"}。${reloaded.message}`);
        return;
      }
      const report = await ensureAgentGateway();
      setGateway(report);
      setMessage(
        (current) =>
          `${current ?? "已保存"}。${
            report.status.mode === "ready" ? "网关已启动" : (report.status.detail ?? "网关未启动")
          }`,
      );
    } catch (error) {
      setMessage(
        (current) =>
          `${current ?? "已保存"}。网关同步失败：${
            error instanceof Error ? error.message : String(error)
          }`,
      );
    }
  }, []);

  /**
   * 一次保存 = 写凭据（含改名迁移）→ 落配置 → 重新加载表单。
   *
   * 顺序不能反：配置一落盘网关就可能重载，那时密钥必须已经在 Credential Manager 里。
   * 保存本身只做形状校验与写盘，网关同步在 `syncGateway` 里后台跑。
   */
  const save = useCallback(async () => {
    if (!draft) return;
    setBusy(true);
    setMessage("保存中…");
    setFailed(false);
    try {
      // 凭据要赶在配置文件落盘前写好：写完配置，网关随时可能重载。
      for (const mutation of collectKeyMutations(draft, removedIds)) {
        await saveAgentRouterKey(mutation);
      }

      // 保存只做形状校验 + 落盘，不再等网关：后端同步返回，这里再加一层兜底，
      // 保证任何异常都不会让按钮停在「保存中」。
      const outcome = await withTimeout(
        saveAgentRouterConfig({ config: toConfig(draft), expectedHash: hash }),
        15_000,
        "保存超时：没有在 15 秒内收到结果，请点「放弃修改」重新加载确认",
      );
      if (!outcome.saved) {
        setFailed(true);
        setMessage(outcome.message);
        return;
      }
      // 重新读一遍：派生出来的变量名、改名后的「已有密钥」都要反映到界面上。
      await load();
      // 路径 + 时刻：用户要能确认「这次点下去确实写进去了」，而不是靠按钮状态猜。
      const savedAt = new Date().toLocaleTimeString("zh-CN", { hour12: false });
      setMessage(
        outcome.stale
          ? `${outcome.message}：${outcome.path}（${savedAt}）`
          : `已保存到 ${outcome.path}（${savedAt}）`,
      );
      // 重载与启动都在后台跑，失败只追加一句，不影响「已保存」的结论。
      void syncGateway();
    } catch (error) {
      setFailed(true);
      setMessage(error instanceof Error ? error.message : String(error));
    } finally {
      setBusy(false);
    }
  }, [draft, hash, load, removedIds, syncGateway]);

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
          <h3 className="text-sm font-bold tracking-tight">Router</h3>
        </div>
        <div className="flex shrink-0 gap-2">
          {/* 附着到外部实例时 Desk 不能启停它：不显示「启动」，否则点了不会有任何变化。 */}
          {gateway?.source !== "attached" ? (
            <Button
              size="sm"
              variant="outline"
              onClick={() => void toggleGateway()}
              disabled={busy}
            >
              {gateway?.source === "managed" ? "重启" : "启动"}
            </Button>
          ) : null}
          <Button
            size="sm"
            variant="ghost"
            onClick={() => void stopGateway()}
            disabled={busy || gateway?.source !== "managed"}
            title={
              gateway?.source === "attached"
                ? "外部实例不是 Desk 拉起的，请在外部自行停止"
                : undefined
            }
          >
            停止网关
          </Button>
        </div>
      </div>

      <div className="mt-3 flex flex-wrap items-center gap-2 text-xs text-muted-foreground">
        <StatusIcon
          tone={gateway ? (gateway.status.mode === "ready" ? "success" : "danger") : "neutral"}
          label={
            gateway ? `${routerModeLabel(gateway.status.mode)} · ${gateway.status.port}` : "未探测"
          }
          title={gateway?.status.detail ?? undefined}
        />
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

      {draft ? (
        <>
          {/* 两块描边面板把「上游」与「路由」分开：之前只靠一个 h4 分隔，看不出
              哪些东西属于哪一栏，保存又是全局的。 */}
          <div className="mt-5 space-y-3">
            <Section
              title="Provider"
              description="上游地址与密钥，一个 provider 暴露一组模型"
              count={`${draft.providers.length} 个`}
              action={
                <AddButton
                  title="添加 provider"
                  variant="outline"
                  onClick={() =>
                    setDraft((current) =>
                      current
                        ? {
                            ...current,
                            providers: [
                              ...current.providers,
                              emptyProvider(current.providers.length),
                            ],
                          }
                        : current,
                    )
                  }
                />
              }
              bordered
            >
              {draft.providers.length === 0 ? (
                <p className="text-xs text-muted-foreground">还没有 provider</p>
              ) : (
                <div className="space-y-3">
                  {draft.providers.map((provider) => (
                    <ProviderCard
                      key={provider.rowId}
                      provider={provider}
                      // 改过 id 也要认得出「这个 provider 有密钥」：凭据还挂在旧 id 上，
                      // 但保存时会被搬过来，界面不该在这期间显示成「没有密钥」。
                      hasKey={
                        keyProviders.includes(provider.id) ||
                        (provider.originalId !== "" && keyProviders.includes(provider.originalId))
                      }
                      onPatch={(patch) => patchProvider(provider.rowId, patch)}
                      onRemove={() => removeProvider(provider.rowId)}
                    />
                  ))}
                </div>
              )}
            </Section>

            <Section
              title="Router Chain"
              description="模型名 → provider 链，按顺序尝试"
              count={`${draft.routes.length} 条路由`}
              action={<AddButton title="加一条路由" variant="outline" onClick={addRoute} />}
              bordered
            >
              <RouteChainEditor
                routes={draft.routes}
                providerIds={providerIds}
                onChangeRoute={changeRoute}
                onRemoveRoute={removeRoute}
              />

              {/* orphan 提示留在 Router Chain 面板里：问题就是「没被任何链引用」，
                  修法也在这一栏，不该跨栏指路。 */}
              {orphanProviders.length > 0 ? (
                <div className="mt-3 rounded-lg border border-warning/40 bg-warning/10 p-3">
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
                    把这些 id 加进某条链即可生效；备用上游可以忽略这条。
                  </p>
                </div>
              ) : null}
            </Section>
          </div>

          <div className="mt-5 flex flex-wrap items-center gap-2">
            <Button onClick={() => void save()} disabled={busy || parseError !== null}>
              {busy ? "保存中…" : "保存"}
            </Button>
            <Button variant="ghost" onClick={() => void openConfigFile()} disabled={!path}>
              打开配置文件
            </Button>
            <Button variant="ghost" onClick={() => void load()} disabled={busy}>
              放弃修改
            </Button>
            {/* 分栏容易让人以为能分开存，这里说清楚是一次写两栏。 */}
            <span className="text-xs text-muted-foreground">一次保存同时写入两个面板</span>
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

export default AgentSection;
