import { useCallback, useEffect, useState } from "react";

import { Badge } from "../../components/ui";
import { getAgentEnabled, saveAgentEnabled } from "../../lib/api";

/**
 * 对话 Agent 的总开关。
 *
 * 四条约束决定了这里的形状：
 * 1. **一键生效，不设「保存」。** 这是出问题时的第一道降级开关，多一次点击就多一次
 *    犹豫；切换即落库，失败退回原值并在下面说明。
 * 2. **关掉不等于删数据。** 历史会话、描述符、网关配置、数据面开关全部保留，
 *    文案必须写清楚「历史仍在、只是发不出去」，否则用户会以为记录被清了。
 * 3. **说清关掉之后谁不再动作。** 启动不播种、不探测；新建会话与发送都停。
 *    网关是独立能力（Codex Desktop 也在用 8787），不跟着这个开关走。
 * 4. **重启后仍然保持。** 状态存在库里，不是内存标记。
 */

function describeError(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

function AgentToggleSection() {
  /** `null` 表示还没读出来：按钮先禁用，避免把「读取中」误当成关闭。 */
  const [enabled, setEnabled] = useState<boolean | null>(null);
  const [busy, setBusy] = useState(false);
  const [message, setMessage] = useState<string | null>(null);
  const [failed, setFailed] = useState(false);

  useEffect(() => {
    let cancelled = false;
    void (async () => {
      try {
        const value = await getAgentEnabled();
        if (!cancelled) setEnabled(value);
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

  const toggle = useCallback(async (next: boolean) => {
    setBusy(true);
    setFailed(false);
    setMessage(null);
    try {
      // 用后端返回的值，不用入参：落库失败时界面必须显示真实状态。
      const saved = await saveAgentEnabled(next);
      setEnabled(saved);
      setMessage(
        saved
          ? "已开启。内置 Agent 描述符已补齐，可以新建会话了。"
          : "已关闭。历史会话仍可查看，新建与发送已停止；网关与数据面设置都保留。",
      );
    } catch (error) {
      setFailed(true);
      setMessage(describeError(error));
    } finally {
      setBusy(false);
    }
  }, []);

  return (
    <section className="py-6">
      <div className="flex flex-wrap items-start justify-between gap-3">
        <div className="min-w-0 flex-1">
          <h3 className="text-sm font-bold tracking-tight">对话 Agent</h3>
          <p className="mt-1 text-sm leading-6 text-muted-foreground">
            整个对话能力的总开关，出问题时可以先关掉它。关闭后应用启动不再探测
            harness、也不写入内置描述符，新建会话与发送消息都会停下。
            <strong className="mx-1 font-medium text-foreground">历史会话仍可查看</strong>
            ，网关配置与数据面开关都保留，随时可以再打开。
          </p>
        </div>
        <Badge tone={enabled === null ? "outline" : enabled ? "success" : "warning"}>
          {enabled === null ? (failed ? "未读取" : "读取中") : enabled ? "已开启" : "已关闭"}
        </Badge>
      </div>

      <label className="mt-3 flex cursor-pointer items-start gap-3 border-y border-border py-2.5">
        <input
          className="mt-1 size-4 accent-primary"
          type="checkbox"
          checked={enabled ?? true}
          disabled={enabled === null || busy}
          onChange={(event) => void toggle(event.target.checked)}
        />
        <span className="min-w-0 flex-1">
          <span className="text-sm">启用对话 Agent</span>
          <span className="mt-0.5 block text-xs leading-5 text-muted-foreground">
            取消勾选即关闭，立即生效并写入数据库，重启后保持。网关是独立能力（Codex Desktop 也在用
            8787），不受这个开关影响。
          </span>
        </span>
      </label>

      {message ? (
        <p
          className={`mt-3 text-xs leading-5 ${failed ? "text-destructive" : "text-muted-foreground"}`}
          role={failed ? "alert" : "status"}
        >
          {message}
        </p>
      ) : null}
    </section>
  );
}

export default AgentToggleSection;
