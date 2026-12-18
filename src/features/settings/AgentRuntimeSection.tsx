import { useCallback, useEffect, useMemo, useState } from "react";

import { Badge, Button, StatusIcon, cn, type StatusTone } from "../../components/ui";
import {
  getAgentPreferences,
  listAgentProviders,
  probeAgentProviders,
  setAgentProvider,
  type AgentHarness,
  type AgentPreferences,
  type AgentProbeStatus,
  type AgentProvider,
} from "../../lib/api";
import { HARNESS_PRIORITY, resolveCurrentProvider } from "./agentRuntimeChoice";
import Section from "./Section";

/**
 * 内置 Agent 运行时的状态与「当前 Agent」选择。
 *
 * 五条约束决定了这里的形状：
 * 1. **只选当前 Agent，不编辑描述符。** 命令、参数、环境变量都是 Desk 的实现细节：
 *    TomatoAgent 随包分发，Codex 由 `npx` 拉起。v1.0.1 起它们每次启动由后端重新解析，
 *    界面只报结果。旧版本把绝对路径存进库并展示出来，Node 或 target 目录一变就永远
 *    显示「命令缺失」。
 * 2. **探测是真起进程。** 结论分四档，每一种对应一个不同的下一步动作。
 * 3. **选择会持久化。** 选中的 harness 写进 `app_settings`，新对话由后端按它解析；
 *    未保存过选择（或选择已失效）时高亮自动挑出的那个并标「自动」。
 * 4. **默认项要标出来。** 不可用的内置项会被跳过，用户得知道对话页实际会用谁。
 * 5. **结论用图标说。** 每行只留「名字 + 状态图标 + 两字标签」，原来那句解释进
 *    `title`——状态是扫一眼的信息，不该占一整行。
 */

const HARNESS_LABELS: Record<AgentHarness, string> = {
  tomato_agent: "TomatoAgent",
  codex: "Codex",
  opencode: "OpenCode",
  custom: "自定义",
};

const PROBE_MARKS: Record<AgentProbeStatus, { tone: StatusTone; text: string; hint: string }> = {
  unknown: { tone: "neutral", text: "未探测", hint: "点「重新探测」确认它现在能不能起来。" },
  ok: { tone: "success", text: "可用", hint: "已握手成功，新建会话会用它。" },
  missing: {
    tone: "warning",
    text: "命令缺失",
    hint: "Desk 按安装位置自动定位命令，找不到说明文件不在了。",
  },
  not_installed: { tone: "warning", text: "未下载", hint: "首次使用要联网下载适配器。" },
  failed: { tone: "danger", text: "握手失败", hint: "进程起来了但没握手成功，常见是版本不兼容。" },
};

function describeError(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

function AgentRuntimeSection() {
  const [providers, setProviders] = useState<AgentProvider[]>([]);
  const [preferences, setPreferences] = useState<AgentPreferences | null>(null);
  const [probing, setProbing] = useState(false);
  const [savingId, setSavingId] = useState<string | null>(null);
  const [message, setMessage] = useState<string | null>(null);
  const [failed, setFailed] = useState(false);

  const load = useCallback(async () => {
    try {
      const [nextProviders, nextPreferences] = await Promise.all([
        listAgentProviders(),
        getAgentPreferences(),
      ]);
      setProviders(nextProviders);
      setPreferences(nextPreferences);
    } catch (error) {
      setFailed(true);
      setMessage(describeError(error));
    }
  }, []);

  useEffect(() => {
    void load();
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

  const { current, auto } = useMemo(
    () => resolveCurrentProvider(providers, preferences?.selectedProviderId ?? null),
    [providers, preferences],
  );

  const reprobe = useCallback(async () => {
    setProbing(true);
    setFailed(false);
    setMessage(null);
    try {
      setProviders(await probeAgentProviders());
      setMessage("探测完成");
    } catch (error) {
      setFailed(true);
      setMessage(describeError(error));
    } finally {
      setProbing(false);
    }
  }, []);

  const choose = useCallback(async (providerId: string) => {
    setSavingId(providerId);
    setFailed(false);
    setMessage(null);
    try {
      setPreferences(await setAgentProvider(providerId));
    } catch (error) {
      setFailed(true);
      setMessage(describeError(error));
    } finally {
      setSavingId(null);
    }
  }, []);

  return (
    <Section
      title="Agent Runtime"
      description="当前 Agent：新对话会使用选中的 harness；未选择时自动使用探测通过的优先项。"
      action={
        <Button size="sm" variant="outline" disabled={probing} onClick={() => void reprobe()}>
          {probing ? "探测中…" : "重新探测"}
        </Button>
      }
    >
      {message ? (
        <p
          className={`mb-2 text-xs leading-5 ${failed ? "text-destructive" : "text-muted-foreground"}`}
          role={failed ? "alert" : "status"}
        >
          {message}
        </p>
      ) : null}

      {ordered.length === 0 ? (
        <p className="text-sm text-muted-foreground">还没有可用的 Agent</p>
      ) : (
        <div
          className="divide-y divide-border border-y border-border"
          role="radiogroup"
          aria-label="当前 Agent"
        >
          {ordered.map((provider) => {
            const mark = PROBE_MARKS[provider.probeStatus];
            const selected = current?.id === provider.id;
            const locked = !provider.enabled || savingId !== null;
            return (
              <div key={provider.id} className="py-2.5">
                <label
                  className={cn(
                    "flex items-start gap-3",
                    locked ? "cursor-not-allowed" : "cursor-pointer",
                  )}
                >
                  <input
                    type="radio"
                    name="agent-provider"
                    className="mt-0.5 size-4 shrink-0 accent-primary disabled:cursor-not-allowed"
                    checked={selected}
                    disabled={locked}
                    aria-label={`当前 Agent：${provider.label}`}
                    onChange={() => void choose(provider.id)}
                  />
                  <span className="min-w-0 flex-1">
                    <span className="flex flex-wrap items-center justify-between gap-x-3 gap-y-1">
                      <span className="flex min-w-0 flex-wrap items-baseline gap-x-2 gap-y-1">
                        <span className="text-sm">{provider.label}</span>
                        <span className="text-xs text-muted-foreground">
                          {HARNESS_LABELS[provider.harness]}
                        </span>
                        {selected && auto ? <Badge tone="neutral">自动</Badge> : null}
                        {!provider.enabled ? <Badge tone="outline">已禁用</Badge> : null}
                      </span>
                      <StatusIcon tone={mark.tone} label={mark.text} title={mark.hint} />
                    </span>
                    {/* 只有真的出错才值得占一行：结论本身已经由图标说完。 */}
                    {provider.lastError ? (
                      <span className="mt-1 block text-xs leading-5 break-words text-warning">
                        {provider.lastError}
                      </span>
                    ) : null}
                  </span>
                </label>
              </div>
            );
          })}
        </div>
      )}
    </Section>
  );
}

export default AgentRuntimeSection;
