import { useCallback, useEffect, useMemo, useState } from "react";

import { Badge, Button, type BadgeTone } from "../../components/ui";
import {
  getAgentDataScopes,
  listAgentProviders,
  probeAgentProviders,
  saveAgentDataScopes,
  type AgentDataScopes,
  type AgentProbeStatus,
  type AgentProvider,
} from "../../lib/api";

/**
 * 数据面开关。
 *
 * 三个约束决定了这里的形状：
 * 1. **保存是显式的。** 没有乐观更新：每个开关只改草稿，点保存才落库，
 *    失败就把草稿退回上一次保存成功的值，界面不会停在「看着改过了」的假状态。
 * 2. **只描述 Agent 能看到什么，不描述它怎么用。** 每个开关都标出对应的工具名，
 *    用户才知道关掉之后哪几个工具会消失。
 * 3. **生效时机要写清楚。** 开关是每次 `tools/list` / `tools/call` 现读的，
 *    所以立即生效；但会话开始时的快照不会重算，要下一个新会话。
 */

interface ScopeRow {
  key: keyof AgentDataScopes;
  label: string;
  tools: string;
  hint: string;
  /** 收件箱关掉后这项读不到任何东西：值保留，只是不生效。 */
  needsInbox?: boolean;
}

const SCOPE_ROWS: ScopeRow[] = [
  {
    key: "captures",
    label: "随记",
    tools: "list_captures · get_capture",
    hint: "标题、标签、归档状态与正文；正文按单条上限截断。",
  },
  {
    key: "tasks",
    label: "待办",
    tools: "list_tasks",
    hint: "任务标题、状态与时间，不含任务描述全文。",
  },
  {
    key: "inbox",
    label: "收件箱",
    tools: "list_inbox · get_inbox_message",
    hint: "来源、标题、摘要与链接；通知正文默认不展开。",
  },
  {
    key: "repos",
    label: "仓库",
    tools: "list_repos · get_thread",
    hint: "PR、Issue 与最近 20 条评论，不含 README 全文。",
  },
  {
    key: "emailBody",
    label: "邮件正文",
    tools: "get_inbox_message",
    hint: "只影响邮件正文这一项；标题、摘要与链接不受影响。",
    needsInbox: true,
  },
];

const PROBE_BADGES: Record<AgentProbeStatus, { tone: BadgeTone; text: string }> = {
  unknown: { tone: "outline", text: "未探测" },
  ok: { tone: "success", text: "可用" },
  missing: { tone: "warning", text: "命令缺失" },
  failed: { tone: "destructive", text: "握手失败" },
};

function describeError(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

function AgentDataPlaneSection() {
  /** 最后一次保存成功的值，也是失败回滚的目标。 */
  const [saved, setSaved] = useState<AgentDataScopes | null>(null);
  const [draft, setDraft] = useState<AgentDataScopes | null>(null);
  const [providers, setProviders] = useState<AgentProvider[]>([]);
  const [busy, setBusy] = useState(false);
  const [probing, setProbing] = useState(false);
  const [message, setMessage] = useState<string | null>(null);
  const [failed, setFailed] = useState(false);

  useEffect(() => {
    let cancelled = false;
    void (async () => {
      try {
        const [scopes, list] = await Promise.all([getAgentDataScopes(), listAgentProviders()]);
        if (cancelled) return;
        setSaved(scopes);
        setDraft(scopes);
        setProviders(list);
      } catch (error) {
        if (cancelled) return;
        setFailed(true);
        setMessage(describeError(error));
      }
    })();
    return () => {
      cancelled = true;
    };
  }, []);

  const dirty = useMemo(
    () =>
      saved !== null && draft !== null && SCOPE_ROWS.some(({ key }) => saved[key] !== draft[key]),
    [saved, draft],
  );

  const enabledCount = draft ? SCOPE_ROWS.filter(({ key }) => draft[key]).length : 0;

  const toggle = useCallback((key: keyof AgentDataScopes, value: boolean) => {
    setDraft((current) => (current ? { ...current, [key]: value } : current));
    setMessage(null);
  }, []);

  const save = useCallback(async () => {
    if (!draft) return;
    setBusy(true);
    setFailed(false);
    try {
      const next = await saveAgentDataScopes(draft);
      setSaved(next);
      setDraft(next);
      setMessage("已保存。下一次工具调用就按新开关裁剪；工作站快照要新会话才重算。");
    } catch (error) {
      // 退回上次保存成功的值：草稿留在屏幕上会让人以为已经生效。
      setDraft(saved);
      setFailed(true);
      setMessage(describeError(error));
    } finally {
      setBusy(false);
    }
  }, [draft, saved]);

  const reprobe = useCallback(async () => {
    setProbing(true);
    setFailed(false);
    setMessage(null);
    try {
      setProviders(await probeAgentProviders());
    } catch (error) {
      setFailed(true);
      setMessage(describeError(error));
    } finally {
      setProbing(false);
    }
  }, []);

  return (
    <section className="py-6">
      <div className="flex flex-wrap items-start justify-between gap-3">
        <div className="min-w-0 flex-1">
          <h3 className="text-sm font-bold tracking-tight">Agent 数据面</h3>
          <p className="mt-1 text-sm leading-6 text-muted-foreground">
            这些开关决定 Agent 能从工作站读到哪些数据。关掉的域，对应工具既不会出现在工具列表里，
            调用也会被拒绝。开关保存后立即生效；会话开始时的速览要下一个新会话才按新设置重新生成。
          </p>
        </div>
        <div className="flex shrink-0 items-center gap-2">
          <Badge
            tone={draft === null || enabledCount === SCOPE_ROWS.length ? "outline" : "warning"}
          >
            {draft === null
              ? failed
                ? "未读取"
                : "读取中"
              : `${enabledCount} / ${SCOPE_ROWS.length} 开启`}
          </Badge>
          <Button size="sm" disabled={busy || !dirty} onClick={() => void save()}>
            {dirty ? "保存开关" : "已保存"}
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

      <div className="mt-3 divide-y divide-border border-y border-border">
        {SCOPE_ROWS.map((row) => {
          const checked = draft?.[row.key] ?? true;
          const inert = row.needsInbox === true && draft !== null && !draft.inbox;
          return (
            <label
              key={row.key}
              className={`flex cursor-pointer items-start gap-3 py-2.5 ${
                inert ? "opacity-50" : ""
              }`}
            >
              <input
                className="mt-1 size-4 accent-primary"
                type="checkbox"
                checked={checked}
                disabled={draft === null || inert}
                onChange={(event) => toggle(row.key, event.target.checked)}
              />
              <span className="min-w-0 flex-1">
                <span className="flex flex-wrap items-baseline gap-x-2">
                  <span className="text-sm">{row.label}</span>
                  <span className="font-mono text-xs text-muted-foreground">{row.tools}</span>
                  {inert ? (
                    <span className="text-xs text-warning">收件箱已关闭，此项不生效</span>
                  ) : null}
                </span>
                <span className="mt-0.5 block text-xs leading-5 text-muted-foreground">
                  {row.hint}
                </span>
              </span>
            </label>
          );
        })}
      </div>

      <div className="mt-5 flex flex-wrap items-center justify-between gap-2">
        <div className="min-w-0">
          <h4 className="text-sm font-medium">可用的 Agent</h4>
          <p className="mt-0.5 text-xs leading-5 text-muted-foreground">
            数据面通过 MCP 交给下面的 harness。探测会真的起进程握手，只读不改配置。
          </p>
        </div>
        <Button size="sm" variant="outline" disabled={probing} onClick={() => void reprobe()}>
          {probing ? "探测中…" : "重新探测"}
        </Button>
      </div>

      {providers.length === 0 ? (
        <p className="mt-2 text-xs text-muted-foreground">还没有可用的 harness。</p>
      ) : (
        <div className="mt-2 divide-y divide-border border-t border-border">
          {providers.map((provider) => {
            const badge = PROBE_BADGES[provider.probeStatus];
            return (
              <div
                key={provider.id}
                className="flex flex-wrap items-center justify-between gap-2 py-2"
              >
                <div className="min-w-0">
                  <p className="flex items-baseline gap-2 text-sm">
                    {provider.label}
                    {provider.readonly ? (
                      <span className="font-mono text-xs text-muted-foreground">内置</span>
                    ) : null}
                  </p>
                  <p className="mt-0.5 truncate font-mono text-xs text-muted-foreground">
                    {provider.command}
                    {provider.args.length > 0 ? ` ${provider.args.join(" ")}` : ""}
                  </p>
                  {provider.lastError ? (
                    <p className="mt-0.5 text-xs leading-5 break-words text-warning">
                      {provider.lastError}
                    </p>
                  ) : null}
                </div>
                <Badge tone={badge.tone}>{badge.text}</Badge>
              </div>
            );
          })}
        </div>
      )}
    </section>
  );
}

export default AgentDataPlaneSection;
