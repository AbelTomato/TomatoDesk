import { useCallback, useEffect, useMemo, useState } from "react";
import { openPath } from "@tauri-apps/plugin-opener";

import { useConfirm } from "../../app/confirm";
import { AddButton, Button, StatusIcon, Textarea, cn } from "../../components/ui";
import {
  deleteRouterProvider,
  ensureAgentGateway,
  getAgentRouterConfig,
  getAgentRouterStatus,
  reloadAgentGateway,
  saveRouterProvider,
  saveRouterRoutes,
  stopAgentGateway,
  type AgentGatewayReport,
} from "../../lib/api";
import { routerModeLabel } from "../agent/routerStatus";
import ProviderCard from "./ProviderCard";
import RouteChainEditor from "./RouteChainEditor";
import Section from "./Section";
import {
  emptyProvider,
  isProviderDirty,
  rowId,
  routesDirty,
  toDraft,
  toProviderConfig,
  toRouteConfigs,
  toTomlPreview,
  type Draft,
  type ProviderDraft,
  type RouteDraft,
} from "./routerDraft";

/**
 * 网关配置表单。
 *
 * 五条约束决定了这里的形状：
 * 1. **真源是 `router.toml`。** 表单只是它的一个视图，路径直接显示出来。
 * 2. **保存只做形状校验。** v1.0.1 起不再起 `--check` 子进程：那条链路是全流程
 *    唯一没有超时的 await，对端不退出就会让按钮一直转圈。语义错误留给网关在
 *    重载时用原话拒绝。
 * 3. **保存与重载分开。** 保存落盘即返回；重载在后台跑，失败只提示，不回滚。
 * 4. **密钥不进文件。** 密钥随 provider 卡片这一次保存写入 Credential Manager，
 *    配置文件里只有变量名——而且这个名字也不再让人填：后端按 provider id 派生。
 * 5. **按卡片独立保存。** 每张 provider 卡片与 Router Chain 面板各自保存 / 放弃；
 *    保存一张卡片不会覆盖其他未保存的草稿。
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

function clockNow(): string {
  return new Date().toLocaleTimeString("zh-CN", { hour12: false });
}

function AgentSection() {
  const confirm = useConfirm();
  /** 磁盘上的基线配置：判断脏状态、路由链可选项、放弃修改的还原目标。 */
  const [saved, setSaved] = useState<Draft | null>(null);
  /** 正在编辑的 provider 卡片（含尚未保存的新建项）。 */
  const [providers, setProviders] = useState<ProviderDraft[]>([]);
  /** 正在编辑的路由链草稿。 */
  const [routes, setRoutes] = useState<RouteDraft[]>([]);
  const [path, setPath] = useState("");
  const [hash, setHash] = useState<string | null>(null);
  const [keyProviders, setKeyProviders] = useState<string[]>([]);
  const [gateway, setGateway] = useState<AgentGatewayReport | null>(null);
  const [busy, setBusy] = useState(false);
  const [savingProvider, setSavingProvider] = useState<string | null>(null);
  const [savingRoutes, setSavingRoutes] = useState(false);
  const [message, setMessage] = useState<string | null>(null);
  const [failed, setFailed] = useState(false);
  /** 文件不是合法 TOML：表单只读，保存一律拒绝。 */
  const [parseError, setParseError] = useState<string | null>(null);
  /** 本次会话里各 provider 最后一次保存成功的时刻，按落盘 id 记。 */
  const [providerSavedAt, setProviderSavedAt] = useState<Record<string, string>>({});
  const [routesSavedAt, setRoutesSavedAt] = useState<string | null>(null);

  const load = useCallback(async () => {
    const [view, report] = await Promise.all([
      getAgentRouterConfig(),
      getAgentRouterStatus().catch(() => null),
    ]);
    const baseline = toDraft(view.config);
    const working = toDraft(view.config);
    setSaved(baseline);
    setProviders(working.providers);
    setRoutes(working.routes);
    setPath(view.path);
    setHash(view.hash);
    setKeyProviders(view.keyProviders);
    setGateway(report);
    setMessage(null);
    setFailed(false);
    setParseError(view.parseError);
    setProviderSavedAt({});
    setRoutesSavedAt(null);
  }, []);

  useEffect(() => {
    void load().catch((error: unknown) => {
      setFailed(true);
      setMessage(error instanceof Error ? error.message : String(error));
    });
  }, [load]);

  /** 保存成功后只刷新磁盘基线，不覆盖其他卡片与路由草稿里未保存的修改。 */
  const refreshBaseline = useCallback(async () => {
    const view = await getAgentRouterConfig();
    const baseline = toDraft(view.config);
    setSaved(baseline);
    setPath(view.path);
    setHash(view.hash);
    setKeyProviders(view.keyProviders);
    setParseError(view.parseError);
    return baseline;
  }, []);

  const locked = parseError !== null;

  /** 已经落盘的 provider id：路由链只能引用这些。 */
  const savedProviderIds = useMemo(
    () => saved?.providers.map((provider) => provider.id) ?? [],
    [saved],
  );

  const isDirty = useCallback(
    (provider: ProviderDraft) =>
      isProviderDirty(
        provider,
        provider.originalId
          ? saved?.providers.find((item) => item.id === provider.originalId)
          : undefined,
      ),
    [saved],
  );

  const chainDirty = useMemo(
    () => (saved ? routesDirty(routes, saved.routes) : false),
    [routes, saved],
  );

  /**
   * 没被任何路由引用的已保存 provider。不是错误（备用上游也是合法配置），
   * 但「配完发现对话页没模型」多半就是它，所以要在 Router Chain 面板里说一声。
   */
  const orphanProviders = useMemo(() => {
    const referenced = new Set(toRouteConfigs(routes).flatMap((route) => route.chain));
    return savedProviderIds.filter((id) => id && !referenced.has(id));
  }, [routes, savedProviderIds]);

  const patchProvider = useCallback((targetRowId: string, patch: Partial<ProviderDraft>) => {
    setProviders((current) =>
      current.map((provider) =>
        provider.rowId === targetRowId ? { ...provider, ...patch } : provider,
      ),
    );
  }, []);

  const addProvider = useCallback(() => {
    setProviders((current) => [...current, emptyProvider(current.length)]);
  }, []);

  /** 放弃单张卡片的修改：已保存的还原到基线，新建未保存的整张移除。 */
  const discardProvider = useCallback(
    (targetRowId: string) => {
      setProviders((current) => {
        const target = current.find((provider) => provider.rowId === targetRowId);
        if (!target) return current;
        if (!target.originalId) {
          return current.filter((provider) => provider.rowId !== targetRowId);
        }
        const baseline = saved?.providers.find((provider) => provider.id === target.originalId);
        if (!baseline) {
          return current.filter((provider) => provider.rowId !== targetRowId);
        }
        return current.map((provider) =>
          provider.rowId === targetRowId ? { ...baseline, rowId: provider.rowId } : provider,
        );
      });
    },
    [saved],
  );

  const addRoute = useCallback(() => {
    setRoutes((current) => [
      ...current,
      { rowId: rowId(), model: "*", chain: savedProviderIds.slice(0, 1) },
    ]);
  }, [savedProviderIds]);

  const changeRoute = useCallback((targetRowId: string, patch: Partial<RouteDraft>) => {
    setRoutes((current) =>
      current.map((route) => (route.rowId === targetRowId ? { ...route, ...patch } : route)),
    );
  }, []);

  const removeRoute = useCallback((targetRowId: string) => {
    setRoutes((current) => current.filter((route) => route.rowId !== targetRowId));
  }, []);

  const discardRoutes = useCallback(() => {
    if (!saved) return;
    setRoutes(saved.routes.map((route) => ({ ...route, rowId: rowId(), chain: [...route.chain] })));
  }, [saved]);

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
        setMessage((current) => (current ? `${current}。${reloaded.message}` : reloaded.message));
        return;
      }
      const report = await ensureAgentGateway();
      setGateway(report);
      const detail =
        report.status.mode === "ready" ? "网关已启动" : (report.status.detail ?? "网关未启动");
      setMessage((current) => (current ? `${current}。${detail}` : detail));
    } catch (error) {
      const detail = `网关同步失败：${error instanceof Error ? error.message : String(error)}`;
      setMessage((current) => (current ? `${current}。${detail}` : detail));
    }
  }, []);

  /** 保存单张 provider 卡片：凭据与配置由后端一次合并落盘。 */
  const saveProvider = useCallback(
    async (targetRowId: string) => {
      const target = providers.find((provider) => provider.rowId === targetRowId);
      if (!target) return;
      setBusy(true);
      setSavingProvider(targetRowId);
      setMessage(null);
      setFailed(false);
      try {
        const outcome = await withTimeout(
          saveRouterProvider({
            provider: toProviderConfig(target),
            originalId: target.originalId || null,
            key: target.keyInput,
            clearKey: target.keyClear,
            expectedHash: hash,
          }),
          15_000,
          "保存超时：没有在 15 秒内收到结果，请确认后再重试",
        );
        if (!outcome.saved) {
          setFailed(true);
          setMessage(outcome.message);
          return;
        }
        const savedId = target.id.trim();
        const oldId = target.originalId;
        const baseline = await refreshBaseline();
        const savedProvider = baseline.providers.find((provider) => provider.id === savedId);
        // 只把这张卡片标成已保存；其他未保存卡片与路由草稿保持原样。
        setProviders((current) =>
          current.map((provider) => {
            if (provider.rowId !== targetRowId) return provider;
            return {
              ...provider,
              id: savedProvider?.id ?? savedId,
              name: savedProvider ? (savedProvider.name ?? "") : provider.name,
              base_url: savedProvider?.base_url ?? provider.base_url,
              api_key_env: savedProvider?.api_key_env ?? "",
              originalId: savedProvider?.id ?? savedId,
              keyInput: "",
              keyClear: false,
            };
          }),
        );
        // 改名后后端已经改写了路由链引用，工作区里的草稿也要跟着改。
        if (oldId && oldId !== savedId) {
          setRoutes((current) =>
            current.map((route) => ({
              ...route,
              chain: route.chain.map((id) => (id === oldId ? savedId : id)),
            })),
          );
          setProviderSavedAt((current) => {
            const next = { ...current };
            delete next[oldId];
            next[savedId] = clockNow();
            return next;
          });
        } else {
          setProviderSavedAt((current) => ({ ...current, [savedId]: clockNow() }));
        }
        setMessage(outcome.stale ? outcome.message : null);
        void syncGateway();
      } catch (error) {
        setFailed(true);
        setMessage(error instanceof Error ? error.message : String(error));
      } finally {
        setBusy(false);
        setSavingProvider(null);
      }
    },
    [providers, hash, refreshBaseline, syncGateway],
  );

  /** 删除 provider：新建未保存的本地移除；已保存的交给后端并从链里摘掉引用。 */
  const removeProvider = useCallback(
    async (targetRowId: string) => {
      const target = providers.find((provider) => provider.rowId === targetRowId);
      if (!target) return;
      if (!target.originalId) {
        setProviders((current) => current.filter((provider) => provider.rowId !== targetRowId));
        return;
      }
      const providerId = target.originalId;
      const referencedInDraft = toRouteConfigs(routes).filter((route) =>
        route.chain.includes(providerId),
      );
      const referencedOnDisk = toRouteConfigs(saved?.routes ?? []).filter((route) =>
        route.chain.includes(providerId),
      );
      const referencing = referencedInDraft.length > 0 ? referencedInDraft : referencedOnDisk;
      if (referencing.length > 0) {
        const confirmed = await confirm({
          title: `删除 provider「${providerId}」？`,
          description: `路由 ${referencing
            .map((route) => `「${route.model}」`)
            .join(
              "、",
            )} 引用了它，删除后会从这些链里自动移除；如果某条链会因此变空，删除会被拒绝。该 provider 的密钥也会一并删除。`,
          confirmLabel: "删除",
          tone: "destructive",
        });
        if (!confirmed) return;
      }
      setBusy(true);
      setSavingProvider(targetRowId);
      setMessage(null);
      setFailed(false);
      try {
        const outcome = await withTimeout(
          deleteRouterProvider({ providerId, expectedHash: hash }),
          15_000,
          "删除超时：没有在 15 秒内收到结果，请重新加载确认",
        );
        if (!outcome.saved) {
          setFailed(true);
          setMessage(outcome.message);
          return;
        }
        await refreshBaseline();
        setProviders((current) => current.filter((provider) => provider.rowId !== targetRowId));
        setRoutes((current) =>
          current.map((route) => ({
            ...route,
            chain: route.chain.filter((id) => id !== providerId),
          })),
        );
        setProviderSavedAt((current) => {
          const next = { ...current };
          delete next[providerId];
          return next;
        });
        setMessage(outcome.stale ? outcome.message : null);
        void syncGateway();
      } catch (error) {
        setFailed(true);
        setMessage(error instanceof Error ? error.message : String(error));
      } finally {
        setBusy(false);
        setSavingProvider(null);
      }
    },
    [providers, routes, saved, hash, confirm, refreshBaseline, syncGateway],
  );

  /** 整块保存路由链。 */
  const saveRoutes = useCallback(async () => {
    setBusy(true);
    setSavingRoutes(true);
    setMessage(null);
    setFailed(false);
    try {
      const outcome = await withTimeout(
        saveRouterRoutes({ routes: toRouteConfigs(routes), expectedHash: hash }),
        15_000,
        "保存超时：没有在 15 秒内收到结果，请确认后再重试",
      );
      if (!outcome.saved) {
        setFailed(true);
        setMessage(outcome.message);
        return;
      }
      await refreshBaseline();
      // 回填归一化后的值（去首尾空白），保留行 id 避免输入框重挂。
      setRoutes((current) =>
        current.map((route) => ({
          ...route,
          model: route.model.trim(),
          chain: route.chain.map((id) => id.trim()).filter(Boolean),
        })),
      );
      setRoutesSavedAt(clockNow());
      setMessage(outcome.stale ? outcome.message : null);
      void syncGateway();
    } catch (error) {
      setFailed(true);
      setMessage(error instanceof Error ? error.message : String(error));
    } finally {
      setBusy(false);
      setSavingRoutes(false);
    }
  }, [routes, hash, refreshBaseline, syncGateway]);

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

  function providerStatus(provider: ProviderDraft, dirty: boolean): string {
    if (dirty) return "未保存";
    const savedAt = providerSavedAt[provider.originalId || provider.id.trim()];
    return savedAt ? `已保存 ${savedAt}` : "已保存";
  }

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

      {saved ? (
        <>
          {/* 两块描边面板把「上游」与「路由」分开：各自独立保存，互不覆盖草稿。 */}
          <div className="mt-5 space-y-3">
            <Section
              title="Provider"
              description="上游地址与密钥，一个 provider 暴露一组模型"
              count={`${providers.length} 个`}
              action={
                <AddButton
                  title="添加 provider"
                  variant="outline"
                  disabled={locked}
                  onClick={addProvider}
                />
              }
              bordered
            >
              {providers.length === 0 ? (
                <p className="text-xs text-muted-foreground">还没有 provider</p>
              ) : (
                <div className="space-y-3">
                  {providers.map((provider) => {
                    const dirty = isDirty(provider);
                    return (
                      <ProviderCard
                        key={provider.rowId}
                        provider={provider}
                        // 改过 id 也要认得出「这个 provider 有密钥」：凭据还挂在旧 id 上，
                        // 但保存时会被搬过来，界面不该在这期间显示成「没有密钥」。
                        hasKey={
                          keyProviders.includes(provider.id) ||
                          (provider.originalId !== "" && keyProviders.includes(provider.originalId))
                        }
                        dirty={dirty}
                        statusText={providerStatus(provider, dirty)}
                        saving={savingProvider === provider.rowId}
                        locked={locked}
                        onPatch={(patch) => patchProvider(provider.rowId, patch)}
                        onSave={() => void saveProvider(provider.rowId)}
                        onDiscard={() => discardProvider(provider.rowId)}
                        onRemove={() => void removeProvider(provider.rowId)}
                      />
                    );
                  })}
                </div>
              )}
            </Section>

            <Section
              title="Router Chain"
              description="模型名 → provider 链，按顺序尝试；只能引用已保存的 provider"
              count={`${routes.length} 条路由`}
              action={
                <AddButton
                  title="加一条路由"
                  variant="outline"
                  disabled={locked}
                  onClick={addRoute}
                />
              }
              bordered
            >
              <RouteChainEditor
                routes={routes}
                providerIds={savedProviderIds}
                onChangeRoute={changeRoute}
                onRemoveRoute={removeRoute}
              />

              <div className="mt-3 flex flex-wrap items-center justify-between gap-2 border-t border-border pt-3">
                <span
                  className={cn("text-xs", chainDirty ? "text-warning" : "text-muted-foreground")}
                >
                  {chainDirty ? "未保存" : routesSavedAt ? `已保存 ${routesSavedAt}` : "已保存"}
                </span>
                <div className="flex items-center gap-1.5">
                  <Button
                    size="sm"
                    variant="ghost"
                    disabled={!chainDirty || busy || locked}
                    onClick={discardRoutes}
                  >
                    放弃
                  </Button>
                  <Button
                    size="sm"
                    variant="outline"
                    disabled={!chainDirty || busy || locked}
                    onClick={() => void saveRoutes()}
                  >
                    {savingRoutes ? "保存中…" : "保存"}
                  </Button>
                </div>
              </div>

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
            <Button variant="ghost" onClick={() => void openConfigFile()} disabled={!path}>
              打开配置文件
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
              value={toTomlPreview({ server: saved.server, providers, routes })}
            />
          </details>
        </>
      ) : null}
    </section>
  );
}

export default AgentSection;
