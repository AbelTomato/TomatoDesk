import { useCallback, useEffect, useMemo, useState } from "react";

import {
  Badge,
  Button,
  ConfirmDialog,
  Input,
  Select,
  Textarea,
  type BadgeTone,
} from "../../components/ui";
import {
  deleteAgentProvider,
  getAgentEnabled,
  listAgentProviders,
  probeAgentProviders,
  saveAgentProvider,
  type AgentHarness,
  type AgentProbeStatus,
  type AgentProvider,
} from "../../lib/api";
import { Field } from "./Field";

/**
 * harness 描述符管理：谁能被拉起来、怎么拉起来。
 *
 * 四条约束决定了这里的形状：
 * 1. **描述符里不存密钥。** 网关密钥在系统凭据里；后端写入时直接拒 `*_KEY` / `*_TOKEN`
 *    这类名字，这里提前拦一次并说清该去哪配——让用户点保存再吃一个错误没有意义。
 * 2. **改描述符只影响下一个会话。** 已经在跑的进程不会重启，界面上必须讲清楚，
 *    否则「改了没生效」会被当成 bug。
 * 3. **内置描述符删了会自己回来。** 启动时按安装位置重新播种（只补不覆盖），
 *    所以关掉它的正确做法是取消「启用」，不是删除。
 * 4. **探测是真的起进程。** 结论分四档：没探测过、可用、命令找不到、装了但握手失败。
 */

const BUILTIN_PROVIDER_ID = "tomato-agent";

const HARNESS_OPTIONS: { value: AgentHarness; text: string; hint: string }[] = [
  {
    value: "tomato_agent",
    text: "TomatoAgent · 内置",
    hint: "网关地址、密钥与模型由 Desk 按当前网关生成；这里写同名变量会被 Desk 的值覆盖。",
  },
  {
    value: "codex",
    text: "Codex · codex-acp",
    hint: "用你已装的 npx 拉起 codex-acp；网关地址与密钥写进按会话隔离的 CODEX_HOME，不碰 ~/.codex。",
  },
  {
    value: "custom",
    text: "自定义 ACP harness",
    hint: "原样透传下面列出的环境变量，不做任何投影——harness 自己要能读到网关地址。",
  },
];

const HARNESS_LABELS: Record<AgentHarness, string> = {
  tomato_agent: "TomatoAgent",
  codex: "Codex",
  opencode: "OpenCode",
  custom: "自定义",
};

const HARNESS_PRIORITY: Record<AgentHarness, number> = {
  tomato_agent: 0,
  codex: 1,
  opencode: 2,
  custom: 3,
};

const PROBE_BADGES: Record<AgentProbeStatus, { tone: BadgeTone; text: string }> = {
  unknown: { tone: "outline", text: "未探测" },
  ok: { tone: "success", text: "可用" },
  missing: { tone: "warning", text: "命令缺失" },
  not_installed: { tone: "warning", text: "未下载" },
  failed: { tone: "destructive", text: "握手失败" },
};

const SECRET_SUFFIXES = ["_KEY", "_TOKEN", "_SECRET", "_PASSWORD"];
const SECRET_NAMES = ["KEY", "TOKEN", "SECRET", "PASSWORD"];

/**
 * 与后端 `Provider::validate()` 同名规则的前端副本。
 *
 * 重复一份是有意的：后端拒了只能给一句话，而这里能定位到具体那一行输入框。
 * 规则一旦变化，两边都要改——后端是唯一真源，这里只是提前拦。
 */
function envIssue(name: string): string | null {
  const trimmed = name.trim();
  if (!trimmed) return "环境变量名不能为空";
  if (!/^[A-Za-z_][A-Za-z0-9_]*$/.test(trimmed)) {
    return `${trimmed}：只能用字母、数字与下划线，且不能以数字开头`;
  }
  const upper = trimmed.toUpperCase();
  if (SECRET_NAMES.includes(upper) || SECRET_SUFFIXES.some((suffix) => upper.endsWith(suffix))) {
    return `${trimmed} 看起来是密钥：密钥不能存进描述符，请到上面的网关配置里保存`;
  }
  return null;
}

interface EnvRow {
  rowId: string;
  name: string;
  value: string;
}

interface ProviderDraft {
  id: string;
  harness: AgentHarness;
  label: string;
  command: string;
  argsText: string;
  env: EnvRow[];
  enabled: boolean;
}

let nextRowId = 0;
function envRow(name = "", value = ""): EnvRow {
  nextRowId += 1;
  return { rowId: `env-${nextRowId}`, name, value };
}

/** 新增时的空草稿：默认走自定义，避免一不小心改掉内置那条的行为。 */
function emptyDraft(): ProviderDraft {
  return {
    id: "",
    harness: "custom",
    label: "",
    command: "",
    argsText: "",
    env: [],
    enabled: true,
  };
}

function toDraft(provider: AgentProvider): ProviderDraft {
  return {
    id: provider.id,
    harness: provider.harness,
    label: provider.label,
    command: provider.command,
    // 一行一个参数：路径带空格时，空格分隔会把它拆坏。
    argsText: provider.args.join("\n"),
    env: provider.env.map((item) => envRow(item.name, item.value)),
    enabled: provider.enabled,
  };
}

function describeError(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

/**
 * 与后端 `pick_default_provider` 同一条规则：启用项里「探测通过」优先，
 * 其次按 harness 优先级，最后按 id 稳定排序。
 *
 * 前端算一遍只是为了标「默认」徽标和解释「对话页会用哪个」；真源在后端，
 * 规则变化时两处都要改，否则徽标指的和实际起的不一致。
 */
function pickDefault(list: AgentProvider[]): AgentProvider | null {
  const candidates = list.filter((provider) => provider.enabled);
  if (candidates.length === 0) return null;
  return [...candidates].sort(
    (left, right) =>
      Number(left.probeStatus !== "ok") - Number(right.probeStatus !== "ok") ||
      HARNESS_PRIORITY[left.harness] - HARNESS_PRIORITY[right.harness] ||
      left.id.localeCompare(right.id),
  )[0];
}

function HarnessSection() {
  const [providers, setProviders] = useState<AgentProvider[]>([]);
  /** 正在编辑的描述符；`null` 表示没有展开的表单。 */
  const [editingId, setEditingId] = useState<string | null>(null);
  const [draft, setDraft] = useState<ProviderDraft | null>(null);
  const [pendingDelete, setPendingDelete] = useState<AgentProvider | null>(null);
  const [saving, setSaving] = useState(false);
  const [probing, setProbing] = useState(false);
  const [deleting, setDeleting] = useState(false);
  const [message, setMessage] = useState<string | null>(null);
  const [failed, setFailed] = useState(false);
  /** 总开关关着时探测是空操作：这里提前把按钮禁掉，免得点了没反应像坏了。 */
  const [agentEnabled, setAgentEnabled] = useState(true);

  const load = useCallback(async () => {
    try {
      setProviders(await listAgentProviders());
    } catch (error) {
      setFailed(true);
      setMessage(describeError(error));
    }
  }, []);

  useEffect(() => {
    void load();
    void getAgentEnabled()
      .then(setAgentEnabled)
      .catch(() => undefined);
  }, [load]);

  const ordered = useMemo(
    () =>
      [...providers].sort(
        (left, right) =>
          HARNESS_PRIORITY[left.harness] - HARNESS_PRIORITY[right.harness] ||
          left.label.localeCompare(right.label),
      ),
    [providers],
  );

  const defaultProvider = useMemo(() => pickDefault(providers), [providers]);

  const startEdit = useCallback((provider: AgentProvider) => {
    setEditingId(provider.id);
    setDraft(toDraft(provider));
    setMessage(null);
    setFailed(false);
  }, []);

  const startCreate = useCallback(() => {
    setEditingId("new");
    setDraft(emptyDraft());
    setMessage(null);
    setFailed(false);
  }, []);

  const cancelEdit = useCallback(() => {
    setEditingId(null);
    setDraft(null);
    setMessage(null);
    setFailed(false);
  }, []);

  const patchDraft = useCallback((patch: Partial<ProviderDraft>) => {
    setDraft((current) => (current ? { ...current, ...patch } : current));
  }, []);

  const patchEnv = useCallback((rowId: string, patch: Partial<Omit<EnvRow, "rowId">>) => {
    setDraft((current) =>
      current
        ? {
            ...current,
            env: current.env.map((row) => (row.rowId === rowId ? { ...row, ...patch } : row)),
          }
        : current,
    );
  }, []);

  const submit = useCallback(async () => {
    if (!draft) return;
    // 先在前端拦一遍，错误能落到具体那一行；后端还会再校验一次。
    for (const row of draft.env) {
      const issue = row.name.trim() ? envIssue(row.name) : null;
      if (issue) {
        setFailed(true);
        setMessage(issue);
        return;
      }
    }
    if (!draft.command.trim()) {
      setFailed(true);
      setMessage("命令不能为空：填可执行文件名（走 PATH）或绝对路径");
      return;
    }

    setSaving(true);
    setFailed(false);
    try {
      const saved = await saveAgentProvider({
        id: draft.id,
        harness: draft.harness,
        label: draft.label,
        command: draft.command,
        args: draft.argsText.split("\n"),
        env: draft.env
          .filter((row) => row.name.trim())
          .map((row) => ({ name: row.name.trim(), value: row.value })),
        enabled: draft.enabled,
      });
      const next = [...providers.filter((item) => item.id !== saved.id), saved];
      setProviders(next);
      setEditingId(null);
      setDraft(null);
      if (!saved.enabled) {
        // 禁用掉的可能正是当前默认项：说清楚对话页会落到谁身上，比「已保存」有用。
        const fallback = pickDefault(next);
        setMessage(
          fallback
            ? `已禁用「${saved.label}」。对话页会改用「${fallback.label}」。`
            : `已禁用「${saved.label}」，且没有其它启用的 harness：新建对话会失败，请先启用一个。`,
        );
      } else {
        setMessage("已保存。点「探测」确认它能起来；改动从下一个新会话生效。");
      }
    } catch (error) {
      setFailed(true);
      setMessage(describeError(error));
    } finally {
      setSaving(false);
    }
  }, [draft, providers]);

  const reprobe = useCallback(async () => {
    setProbing(true);
    setFailed(false);
    setMessage(null);
    try {
      setProviders(await probeAgentProviders());
      setMessage("探测完成：会真的起一次进程并握手，不改任何配置。");
    } catch (error) {
      setFailed(true);
      setMessage(describeError(error));
    } finally {
      setProbing(false);
    }
  }, []);

  const confirmDelete = useCallback(async () => {
    if (!pendingDelete) return;
    setDeleting(true);
    setFailed(false);
    try {
      await deleteAgentProvider(pendingDelete.id);
      const next = providers.filter((item) => item.id !== pendingDelete.id);
      setProviders(next);
      if (editingId === pendingDelete.id) {
        setEditingId(null);
        setDraft(null);
      }
      const fallback = pickDefault(next);
      setMessage(
        fallback
          ? `已删除「${pendingDelete.label}」。对话页会改用「${fallback.label}」。`
          : `已删除「${pendingDelete.label}」，现在没有启用的 harness：新建对话会失败。`,
      );
      setPendingDelete(null);
    } catch (error) {
      // 被会话引用时后端拒绝：把原话带给用户，比「删除失败」有用。
      setFailed(true);
      setMessage(describeError(error));
      setPendingDelete(null);
    } finally {
      setDeleting(false);
    }
  }, [editingId, pendingDelete, providers]);

  const renderEditor = () => {
    if (!draft) return null;
    const option = HARNESS_OPTIONS.find((item) => item.value === draft.harness);
    return (
      <div className="mt-3 rounded-lg border border-border p-3">
        <div className="grid gap-3 md:grid-cols-2">
          <Field label="harness" hint={option?.hint}>
            <Select
              value={draft.harness}
              onChange={(event) => patchDraft({ harness: event.target.value as AgentHarness })}
            >
              {HARNESS_OPTIONS.map((item) => (
                <option key={item.value} value={item.value}>
                  {item.text}
                </option>
              ))}
              {/* 库里可能有更早版本写入的名字：显示出来，避免下拉静默回落到第一项。 */}
              {option ? null : (
                <option value={draft.harness}>{HARNESS_LABELS[draft.harness]}</option>
              )}
            </Select>
          </Field>
          <Field label="显示名" hint="留空时用 id 顶替。">
            <Input
              placeholder="TomatoAgent"
              value={draft.label}
              onChange={(event) => patchDraft({ label: event.target.value })}
            />
          </Field>
          <div className="md:col-span-2">
            <Field
              label="命令"
              hint="可执行文件名（走 PATH）或绝对路径。Windows 上的 .cmd / .bat 会自动经 shell 拉起。"
            >
              <Input
                placeholder="tomato-agent.exe"
                value={draft.command}
                onChange={(event) => patchDraft({ command: event.target.value })}
              />
            </Field>
          </div>
          <div className="md:col-span-2">
            <Field label="参数" hint="一行一个。路径带空格时不要写成一行。">
              <Textarea
                placeholder="acp"
                value={draft.argsText}
                onChange={(event) => patchDraft({ argsText: event.target.value })}
              />
            </Field>
          </div>
        </div>

        <div className="mt-4">
          <div className="flex items-center justify-between">
            <span className="text-xs font-medium text-muted-foreground">环境变量</span>
            <Button
              size="sm"
              variant="ghost"
              onClick={() => patchDraft({ env: [...draft.env, envRow()] })}
            >
              加一行
            </Button>
          </div>
          {draft.env.length === 0 ? (
            <p className="mt-1 text-xs leading-5 text-muted-foreground">
              没有额外变量。
              {option?.value === "tomato_agent"
                ? "TomatoAgent 需要的四个变量由 Desk 生成。"
                : "自定义 harness 只拿到这里列出的变量。"}
            </p>
          ) : (
            <div className="mt-1 space-y-1">
              {draft.env.map((row) => {
                const issue = row.name.trim() ? envIssue(row.name) : null;
                return (
                  <div key={row.rowId}>
                    <div className="flex items-center gap-1">
                      <Input
                        className="w-56 shrink-0 font-mono"
                        placeholder="TOMATODESK_LOG_LEVEL"
                        value={row.name}
                        onChange={(event) => patchEnv(row.rowId, { name: event.target.value })}
                      />
                      <Input
                        placeholder="info"
                        value={row.value}
                        onChange={(event) => patchEnv(row.rowId, { value: event.target.value })}
                      />
                      <Button
                        size="sm"
                        variant="ghost"
                        onClick={() =>
                          patchDraft({ env: draft.env.filter((item) => item.rowId !== row.rowId) })
                        }
                      >
                        移除
                      </Button>
                    </div>
                    {issue ? <p className="mt-0.5 text-xs text-warning">{issue}</p> : null}
                  </div>
                );
              })}
            </div>
          )}
        </div>

        <div className="mt-4 flex flex-wrap items-center justify-between gap-2">
          <label className="flex items-center gap-2 text-sm">
            <input
              className="size-4 accent-primary"
              type="checkbox"
              checked={draft.enabled}
              onChange={(event) => patchDraft({ enabled: event.target.checked })}
            />
            启用（关闭后不会被自动选为默认 harness）
          </label>
          <div className="flex items-center gap-2">
            <Button size="sm" variant="outline" disabled={saving} onClick={cancelEdit}>
              取消
            </Button>
            <Button size="sm" disabled={saving} onClick={() => void submit()}>
              {saving ? "保存中…" : "保存"}
            </Button>
          </div>
        </div>
      </div>
    );
  };

  return (
    <section className="py-6">
      <div className="flex flex-wrap items-start justify-between gap-3">
        <div className="min-w-0 flex-1">
          <h3 className="text-sm font-bold tracking-tight">Agent Harness</h3>
          <p className="mt-1 text-sm leading-6 text-muted-foreground">
            对话由这些 harness 执行。Desk 负责把它们需要的网关地址与密钥投影成环境变量，
            描述符里只存命令、参数与非密配置。改动只影响下一个新会话——已经在跑的进程不会重启。
          </p>
          {agentEnabled ? null : (
            <p className="mt-1 text-xs leading-5 text-warning">
              对话 Agent 总开关已关闭：探测只会读回现有状态，不会起进程。
            </p>
          )}
        </div>
        <div className="flex shrink-0 items-center gap-2">
          <Button
            size="sm"
            variant="outline"
            disabled={probing || !agentEnabled}
            title={agentEnabled ? undefined : "总开关已关闭"}
            onClick={() => void reprobe()}
          >
            {probing ? "探测中…" : "探测"}
          </Button>
          <Button size="sm" disabled={editingId !== null} onClick={startCreate}>
            添加 harness
          </Button>
        </div>
      </div>

      {message ? (
        <p
          className={`mt-3 text-xs leading-5 ${failed ? "text-destructive" : "text-muted-foreground"}`}
          role={failed ? "alert" : "status"}
        >
          {message}
        </p>
      ) : null}

      {ordered.length === 0 ? (
        <p className="mt-3 text-sm text-muted-foreground">
          还没有描述符。启动时应自动写入内置的 TomatoAgent；没写进来就点「添加 harness」手工加一条。
        </p>
      ) : (
        <div className="mt-3 divide-y divide-border border-y border-border">
          {ordered.map((provider) => {
            const badge = PROBE_BADGES[provider.probeStatus];
            const editing = editingId === provider.id;
            return (
              <div key={provider.id} className="py-3">
                <div className="flex flex-wrap items-start justify-between gap-3">
                  <div className="min-w-0 flex-1">
                    <div className="flex flex-wrap items-baseline gap-x-2 gap-y-1">
                      <span className="text-sm">{provider.label}</span>
                      <span className="text-xs text-muted-foreground">
                        {HARNESS_LABELS[provider.harness]}
                      </span>
                      {provider.id === BUILTIN_PROVIDER_ID ? (
                        <span className="text-xs text-muted-foreground">内置</span>
                      ) : null}
                      {defaultProvider?.id === provider.id ? (
                        <Badge tone="neutral">默认</Badge>
                      ) : null}
                      {provider.enabled ? null : <Badge tone="outline">已禁用</Badge>}
                      <Badge tone={badge.tone}>{badge.text}</Badge>
                    </div>
                    <p className="mt-0.5 truncate font-mono text-xs text-muted-foreground">
                      {provider.command}
                      {provider.args.length > 0 ? ` ${provider.args.join(" ")}` : ""}
                    </p>
                    <p className="mt-0.5 truncate font-mono text-xs text-muted-foreground">
                      {provider.env.length > 0
                        ? provider.env.map((item) => item.name).join(" · ")
                        : "无额外环境变量"}
                    </p>
                    {provider.lastError ? (
                      <p className="mt-0.5 text-xs leading-5 break-words text-warning">
                        {provider.lastError}
                      </p>
                    ) : null}
                  </div>
                  <div className="flex shrink-0 items-center gap-2">
                    <Button
                      size="sm"
                      variant="outline"
                      disabled={editingId !== null}
                      onClick={() => startEdit(provider)}
                    >
                      编辑
                    </Button>
                    <Button
                      size="sm"
                      variant="destructive"
                      onClick={() => setPendingDelete(provider)}
                    >
                      删除
                    </Button>
                  </div>
                </div>
                {editing ? renderEditor() : null}
              </div>
            );
          })}
        </div>
      )}

      {editingId === "new" ? renderEditor() : null}

      {pendingDelete ? (
        <ConfirmDialog
          title={`删除 harness「${pendingDelete.label}」？`}
          description={
            pendingDelete.id === BUILTIN_PROVIDER_ID
              ? "这是内置描述符：删掉后下次启动会按安装位置重新写回来。想停用它，请编辑并取消「启用」。"
              : "描述符会被移除。还有会话在用它时后端会拒绝——那时只能改为禁用。"
          }
          details={[pendingDelete.command, pendingDelete.id]}
          confirmLabel="删除"
          tone="destructive"
          busy={deleting}
          onCancel={() => setPendingDelete(null)}
          onConfirm={() => void confirmDelete()}
        />
      ) : null}
    </section>
  );
}

export default HarnessSection;
