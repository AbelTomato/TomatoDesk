import { useCallback, useEffect, useMemo, useState, type FormEvent } from "react";
import { Trash2 } from "lucide-react";

import {
  Badge,
  Button,
  IconButton,
  Input,
  Select,
  StatusIcon,
  Textarea,
} from "../../../components/ui";
import { useConfirm } from "../../../app/confirm";
import {
  deleteDigestSource,
  getAgentRouterStatus,
  getDigestDetail,
  getDigestSettings,
  listDigestSources,
  listDigests,
  saveDigestSettings,
  saveDigestSource,
  type DigestDomain,
  type DigestSettings,
  type DigestSource,
  type DigestSourceRun,
} from "../../../lib/api";
import { Field } from "../Field";
import { Section } from "../Section";
import { domainLabels, formatDuration } from "../../digest/shared";

const DOMAINS: DigestDomain[] = ["politics", "tech"];
const PREFERENCES_MAX = 4000;

function describeError(error: unknown, fallback: string): string {
  return error instanceof Error ? error.message : fallback;
}

function sameSettings(left: DigestSettings, right: DigestSettings): boolean {
  return (
    left.enabled === right.enabled &&
    left.scheduleTime === right.scheduleTime &&
    left.preferences === right.preferences &&
    (left.model ?? "") === (right.model ?? "")
  );
}

/**
 * 朝闻夕拾设置：定时与偏好、总结模型、信源开关与自定义 RSS。
 *
 * 设置表单与信源列表各自保存、各自提示：改一个信源开关不会让偏好草稿跟着提交。
 */
function DigestSettingsSection() {
  const confirm = useConfirm();
  const [saved, setSaved] = useState<DigestSettings | null>(null);
  const [draft, setDraft] = useState<DigestSettings | null>(null);
  const [sources, setSources] = useState<DigestSource[]>([]);
  const [runs, setRuns] = useState<DigestSourceRun[]>([]);
  const [runDate, setRunDate] = useState<string | null>(null);
  const [models, setModels] = useState<string[]>([]);
  const [loading, setLoading] = useState(true);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);
  const [settingsMessage, setSettingsMessage] = useState<{ text: string; error: boolean } | null>(
    null,
  );
  const [sourcesMessage, setSourcesMessage] = useState<{ text: string; error: boolean } | null>(
    null,
  );
  const [togglingId, setTogglingId] = useState<string | null>(null);
  const [deletingId, setDeletingId] = useState<string | null>(null);
  const [adding, setAdding] = useState(false);
  const [customName, setCustomName] = useState("");
  const [customUrl, setCustomUrl] = useState("");
  const [customDomain, setCustomDomain] = useState<DigestDomain>("tech");

  const loadSources = useCallback(async () => {
    const next = await listDigestSources();
    setSources(next);
  }, []);

  const load = useCallback(async () => {
    setLoading(true);
    try {
      const [nextSettings, nextSources] = await Promise.all([
        getDigestSettings(),
        listDigestSources(),
      ]);
      setSaved(nextSettings);
      setDraft(nextSettings);
      setSources(nextSources);
      setLoadError(null);
    } catch (error) {
      setLoadError(describeError(error, "加载朝闻夕拾设置失败。"));
    } finally {
      setLoading(false);
    }

    // 最近一次抓取结果与模型列表只作辅助信息，失败不影响表单。
    try {
      const [latest] = await listDigests(1);
      if (latest) {
        const detail = await getDigestDetail(latest.date);
        setRuns(detail.sourceRuns);
        setRunDate(latest.date);
      }
    } catch {
      setRuns([]);
    }
    try {
      const report = await getAgentRouterStatus();
      setModels(report.status.models);
    } catch {
      setModels([]);
    }
  }, []);

  useEffect(() => {
    void load();
  }, [load]);

  const runBySource = useMemo(() => {
    const map = new Map<string, DigestSourceRun>();
    for (const run of runs) map.set(run.sourceId, run);
    return map;
  }, [runs]);

  const modelOptions = useMemo(() => {
    const list = [...models];
    const current = draft?.model?.trim();
    if (current && !list.includes(current)) list.unshift(current);
    return list;
  }, [models, draft?.model]);

  const dirty = Boolean(saved && draft && !sameSettings(saved, draft));

  async function saveSettings(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (!draft || saving) return;
    setSaving(true);
    setSettingsMessage(null);
    try {
      const next = await saveDigestSettings({
        enabled: draft.enabled,
        scheduleTime: draft.scheduleTime,
        preferences: draft.preferences,
        model: draft.model?.trim() ? draft.model.trim() : null,
      });
      setSaved(next);
      setDraft(next);
      setSettingsMessage({ text: "已保存", error: false });
    } catch (error) {
      setSettingsMessage({ text: describeError(error, "保存失败，请重试。"), error: true });
    } finally {
      setSaving(false);
    }
  }

  async function toggleSource(source: DigestSource) {
    if (togglingId) return;
    setTogglingId(source.id);
    setSourcesMessage(null);
    try {
      const updated = await saveDigestSource({
        id: source.id,
        name: source.name,
        domain: source.domain,
        layer: source.layer,
        adapter: source.adapter,
        url: source.url,
        enabled: !source.enabled,
        maxItems: source.maxItems,
        weight: source.weight,
        options: source.options,
      });
      setSources((current) => current.map((item) => (item.id === updated.id ? updated : item)));
    } catch (error) {
      setSourcesMessage({ text: describeError(error, "保存信源失败，请重试。"), error: true });
    } finally {
      setTogglingId(null);
    }
  }

  async function removeSource(source: DigestSource) {
    if (deletingId) return;
    const ok = await confirm({
      title: "删除自定义信源",
      description: `确定删除「${source.name}」吗？已生成的简报不受影响。`,
      confirmLabel: "删除",
      tone: "destructive",
    });
    if (!ok) return;
    setDeletingId(source.id);
    setSourcesMessage(null);
    try {
      await deleteDigestSource(source.id);
      await loadSources();
    } catch (error) {
      setSourcesMessage({ text: describeError(error, "删除信源失败，请重试。"), error: true });
    } finally {
      setDeletingId(null);
    }
  }

  async function addCustomSource(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const name = customName.trim();
    const url = customUrl.trim();
    if (!name || !url || adding) return;
    setAdding(true);
    setSourcesMessage(null);
    try {
      await saveDigestSource({
        name,
        url,
        domain: customDomain,
        layer: "supplement",
        adapter: "rss",
        enabled: true,
        maxItems: 15,
        weight: 1,
        options: {},
      });
      setCustomName("");
      setCustomUrl("");
      await loadSources();
      setSourcesMessage({ text: "已添加自定义信源", error: false });
    } catch (error) {
      setSourcesMessage({ text: describeError(error, "添加信源失败，请重试。"), error: true });
    } finally {
      setAdding(false);
    }
  }

  if (loading) {
    return (
      <Section title="朝闻夕拾" description="每天定时抓取时政与技术热点，由 Agent 总结成简报。">
        <div className="space-y-3" role="status" aria-label="正在加载">
          <div className="h-4 w-1/2 animate-pulse rounded bg-muted" />
          <div className="h-8 w-full animate-pulse rounded bg-muted/70" />
          <div className="h-16 w-full animate-pulse rounded bg-muted/70" />
        </div>
      </Section>
    );
  }

  if (loadError || !draft) {
    return (
      <Section title="朝闻夕拾" description="每天定时抓取时政与技术热点，由 Agent 总结成简报。">
        <div className="callout callout-error px-3 py-2 text-sm text-destructive">
          <p>{loadError ?? "加载朝闻夕拾设置失败。"}</p>
          <button
            className="mt-2 text-xs font-medium underline"
            type="button"
            onClick={() => void load()}
          >
            重新加载
          </button>
        </div>
      </Section>
    );
  }

  const enabledCount = sources.filter((source) => source.enabled).length;

  return (
    <>
      <Section title="朝闻夕拾" description="每天定时抓取时政与技术热点，由 Agent 总结成简报。">
        <form className="space-y-4" onSubmit={(event) => void saveSettings(event)}>
          <label className="flex items-center gap-2 text-sm">
            <input
              type="checkbox"
              checked={draft.enabled}
              onChange={(event) => setDraft({ ...draft, enabled: event.target.checked })}
            />
            启用每日定时生成
          </label>

          <div className="grid gap-4 sm:grid-cols-2">
            <Field label="每日生成时间">
              <Input
                type="time"
                value={draft.scheduleTime}
                disabled={!draft.enabled}
                onChange={(event) => setDraft({ ...draft, scheduleTime: event.target.value })}
              />
            </Field>
            <Field label="总结模型">
              <Select
                value={draft.model ?? modelOptions[0] ?? ""}
                onChange={(event) => setDraft({ ...draft, model: event.target.value || null })}
              >
                {modelOptions.length === 0 ? (
                  <option value="" disabled>
                    暂无可用模型
                  </option>
                ) : null}
                {modelOptions.map((model) => (
                  <option key={model} value={model}>
                    {model}
                  </option>
                ))}
              </Select>
            </Field>
          </div>

          <Field label="内容偏好">
            <Textarea
              rows={4}
              maxLength={PREFERENCES_MAX}
              value={draft.preferences}
              placeholder="例如：重点关注 AI 基础设施、开源模型与开发者工具；时政只看与产业和科技政策相关的要闻；少看娱乐类热搜。"
              onChange={(event) => setDraft({ ...draft, preferences: event.target.value })}
            />
          </Field>
          <div className="flex items-start justify-between gap-3">
            <span className="shrink-0 font-mono text-xs text-muted-foreground">
              {draft.preferences.length}/{PREFERENCES_MAX}
            </span>
          </div>

          {settingsMessage ? (
            <p
              className={
                settingsMessage.error ? "text-sm text-destructive" : "text-sm text-success"
              }
            >
              {settingsMessage.text}
            </p>
          ) : null}

          <div className="flex justify-end">
            <Button size="sm" type="submit" disabled={saving || !dirty}>
              {saving ? "保存中…" : "保存设置"}
            </Button>
          </div>
        </form>
      </Section>

      <Section
        title="信源"
        description="控制每次生成时抓取哪些来源。内置信源只能停用，自定义信源目前只支持 RSS。"
        count={`${enabledCount}/${sources.length} 启用`}
      >
        {sourcesMessage ? (
          <p
            className={
              "mb-3 text-sm " + (sourcesMessage.error ? "text-destructive" : "text-success")
            }
          >
            {sourcesMessage.text}
          </p>
        ) : null}

        <div className="space-y-4">
          {DOMAINS.map((domain) => {
            const group = sources.filter((source) => source.domain === domain);
            if (group.length === 0) return null;
            return (
              <div key={domain}>
                <h4 className="text-xs font-medium text-muted-foreground">
                  {domainLabels[domain]}
                </h4>
                <ul className="mt-2 divide-y divide-border rounded-xl border border-border">
                  {group.map((source) => {
                    const run = runBySource.get(source.id);
                    return (
                      <li key={source.id} className="flex items-start gap-3 px-3 py-2.5">
                        <input
                          type="checkbox"
                          className="mt-1"
                          checked={source.enabled}
                          disabled={togglingId === source.id}
                          aria-label={`启用 ${source.name}`}
                          onChange={() => void toggleSource(source)}
                        />
                        <div className="min-w-0 flex-1">
                          <div className="flex flex-wrap items-center gap-1.5">
                            <span className="text-sm font-medium">{source.name}</span>
                            {!source.builtin ? <Badge tone="outline">自定义</Badge> : null}
                          </div>
                          <p className="mt-0.5 truncate font-mono text-xs text-muted-foreground">
                            {source.url}
                          </p>
                          {run?.error ? (
                            <p className="mt-0.5 text-xs leading-5 break-words text-destructive">
                              {run.error}
                            </p>
                          ) : null}
                        </div>
                        <div className="flex shrink-0 items-center gap-1.5">
                          {run ? (
                            <StatusIcon
                              tone={run.status === "ok" ? "success" : "danger"}
                              label={run.status === "ok" ? `${run.itemCount} 条` : "失败"}
                              title={
                                run.status === "ok"
                                  ? `最近一次抓取（${runDate ?? ""}）：${run.itemCount} 条，耗时 ${formatDuration(run.durationMs)}`
                                  : `最近一次抓取失败（${runDate ?? ""}）：${run.error ?? "未知错误"}`
                              }
                            />
                          ) : (
                            <span className="font-mono text-xs text-muted-foreground">未运行</span>
                          )}
                          {!source.builtin ? (
                            <IconButton
                              label={`删除 ${source.name}`}
                              tone="danger"
                              size="sm"
                              disabled={deletingId === source.id}
                              onClick={() => void removeSource(source)}
                            >
                              <Trash2 size={14} strokeWidth={1.75} aria-hidden />
                            </IconButton>
                          ) : null}
                        </div>
                      </li>
                    );
                  })}
                </ul>
              </div>
            );
          })}
        </div>

        <form
          className="mt-4 rounded-xl border border-border p-3"
          onSubmit={(event) => void addCustomSource(event)}
        >
          <p className="text-xs font-medium text-muted-foreground">添加自定义 RSS</p>
          <div className="mt-2 grid gap-3 sm:grid-cols-2">
            <Field label="名称">
              <Input
                value={customName}
                maxLength={80}
                placeholder="例如：少数派"
                onChange={(event) => setCustomName(event.target.value)}
              />
            </Field>
            <Field label="RSS 地址">
              <Input
                value={customUrl}
                maxLength={500}
                placeholder="https://example.com/feed.xml"
                onChange={(event) => setCustomUrl(event.target.value)}
              />
            </Field>
            <Field label="分类">
              <Select
                value={customDomain}
                onChange={(event) => setCustomDomain(event.target.value as DigestDomain)}
              >
                {DOMAINS.map((domain) => (
                  <option key={domain} value={domain}>
                    {domainLabels[domain]}
                  </option>
                ))}
              </Select>
            </Field>
          </div>
          <div className="mt-3 flex justify-end">
            <Button
              size="sm"
              type="submit"
              disabled={adding || !customName.trim() || !customUrl.trim()}
            >
              {adding ? "添加中…" : "添加信源"}
            </Button>
          </div>
        </form>
      </Section>
    </>
  );
}

export default DigestSettingsSection;
