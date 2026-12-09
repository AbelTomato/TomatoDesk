import { useCallback, useEffect, useMemo, useState } from "react";

import { Badge, Button, type BadgeTone } from "../../components/ui";
import {
  listAgentProviders,
  probeAgentProviders,
  type AgentHarness,
  type AgentProbeStatus,
  type AgentProvider,
} from "../../lib/api";

/**
 * 内置 Agent 运行时的只读状态。
 *
 * 三条约束决定了这里的形状：
 * 1. **没有可编辑项。** 命令、参数、环境变量都是 Desk 的实现细节：TomatoAgent 随包
 *    分发，Codex 由 `npx` 拉起。v1.0.1 起它们每次启动由后端重新解析，界面只报结果。
 *    旧版本把绝对路径存进库并展示出来，Node 或 target 目录一变就永远显示「命令缺失」。
 * 2. **探测是真起进程。** 结论分四档，每一种对应一个不同的下一步动作。
 * 3. **默认项要标出来。** 不可用的内置项会被跳过，用户得知道对话页实际会用谁。
 */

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

/**
 * 与后端 `pick_default_provider` 同一条规则：先排除本机跑不起来的，
 * 再按「探测通过优先 → harness 优先级 → id」排序。
 *
 * 前端算一遍只为了标「默认」徽标；真源在后端，规则变化时两处都要改。
 */
function pickDefault(list: AgentProvider[]): AgentProvider | null {
  const candidates = list.filter((provider) => provider.enabled);
  if (candidates.length === 0) return null;
  return [...candidates].sort(
    (left, right) =>
      Number(isUnavailable(left.probeStatus)) - Number(isUnavailable(right.probeStatus)) ||
      Number(left.probeStatus !== "ok") - Number(right.probeStatus !== "ok") ||
      HARNESS_PRIORITY[left.harness] - HARNESS_PRIORITY[right.harness] ||
      left.id.localeCompare(right.id),
  )[0];
}

function isUnavailable(status: AgentProbeStatus): boolean {
  return status === "missing" || status === "not_installed";
}

function describeError(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

function AgentRuntimeSection() {
  const [providers, setProviders] = useState<AgentProvider[]>([]);
  const [probing, setProbing] = useState(false);
  const [message, setMessage] = useState<string | null>(null);
  const [failed, setFailed] = useState(false);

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

  return (
    <section className="py-6">
      <div className="flex flex-wrap items-start justify-between gap-3">
        <div className="min-w-0 flex-1">
          <h3 className="text-sm font-bold tracking-tight">Agent 运行时</h3>
          <p className="mt-1 text-sm leading-6 text-muted-foreground">
            内置的两条渠道，命令由 Desk 按安装位置自动定位，不需要手工填写。TomatoAgent
            随安装包提供；Codex 需要本机装有 Node.js，首次使用还要联网下载适配器。
            前面那条不可用时会自动改用后面可用的那条。
          </p>
        </div>
        <Button size="sm" variant="outline" disabled={probing} onClick={() => void reprobe()}>
          {probing ? "探测中…" : "重新探测"}
        </Button>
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
          还没有可用的 Agent：启动应用时会自动写入内置项，重新打开一次即可。
        </p>
      ) : (
        <div className="mt-3 divide-y divide-border border-y border-border">
          {ordered.map((provider) => {
            const badge = PROBE_BADGES[provider.probeStatus];
            return (
              <div
                key={provider.id}
                className="flex flex-wrap items-start justify-between gap-3 py-3"
              >
                <div className="min-w-0 flex-1">
                  <div className="flex flex-wrap items-baseline gap-x-2 gap-y-1">
                    <span className="text-sm">{provider.label}</span>
                    <span className="text-xs text-muted-foreground">
                      {HARNESS_LABELS[provider.harness]}
                    </span>
                    {defaultProvider?.id === provider.id ? (
                      <Badge tone="neutral">默认</Badge>
                    ) : null}
                    <Badge tone={badge.tone}>{badge.text}</Badge>
                  </div>
                  {provider.lastError ? (
                    <p className="mt-0.5 text-xs leading-5 break-words text-warning">
                      {provider.lastError}
                    </p>
                  ) : (
                    <p className="mt-0.5 text-xs leading-5 text-muted-foreground">
                      {provider.probeStatus === "ok"
                        ? "已握手成功，新建会话会用它。"
                        : "点「重新探测」确认它现在能起来。"}
                    </p>
                  )}
                </div>
              </div>
            );
          })}
        </div>
      )}

      <p className="mt-4 text-xs leading-5 text-muted-foreground">
        对话还需要网关就绪：模型与上游都在上一节「Agent 网关」里配置。
      </p>
    </section>
  );
}

export default AgentRuntimeSection;
