import { useCallback, useEffect, useMemo, useState } from "react";
import { isTauri } from "@tauri-apps/api/core";
import { getCurrentWindow } from "@tauri-apps/api/window";

import { Button, ListItem, ListItemMeta, ListItemTitle, StatusIcon } from "../../components/ui";
import {
  DIGEST_UPDATED_EVENT,
  generateDigestNow,
  getDigestDetail,
  getDigestSettings,
  listDigestSources,
  listDigests,
  type DigestDetail,
  type DigestSettings,
  type DigestSource,
  type DigestSummary,
} from "../../lib/api";
import { useToolbarSlot } from "../../app/useToolbar";
import DigestDetailPane from "./DigestDetailPane";
import {
  formatClock,
  generateLabel,
  statusMeta,
  todayString,
  type DigestRowStatus,
} from "./shared";

interface DigestRow {
  date: string;
  status: DigestRowStatus;
  attempt: number;
  finishedAt: string | null;
}

function describeError(error: unknown, fallback: string): string {
  return error instanceof Error ? error.message : fallback;
}

/** 朝闻夕拾：左侧日期列表，右侧当天简报与抓取详情。 */
function DigestPage({ onOpenSettings }: { onOpenSettings: () => void }) {
  const [rows, setRows] = useState<DigestSummary[]>([]);
  const [sources, setSources] = useState<DigestSource[]>([]);
  const [settings, setSettings] = useState<DigestSettings | null>(null);
  const [selectedDate, setSelectedDate] = useState<string>(() => todayString());
  const [detail, setDetail] = useState<DigestDetail | null>(null);
  const [listLoading, setListLoading] = useState(true);
  const [detailLoading, setDetailLoading] = useState(true);
  const [listError, setListError] = useState<string | null>(null);
  const [detailError, setDetailError] = useState<string | null>(null);
  const [actionError, setActionError] = useState<string | null>(null);
  const [generating, setGenerating] = useState(false);
  const [detailTick, setDetailTick] = useState(0);

  const today = todayString();

  const refreshList = useCallback(async () => {
    try {
      const [list, nextSources, nextSettings] = await Promise.all([
        listDigests(60),
        listDigestSources(),
        getDigestSettings(),
      ]);
      setRows(list);
      setSources(nextSources);
      setSettings(nextSettings);
      setListError(null);
    } catch (error) {
      setListError(describeError(error, "加载简报历史失败，请重试。"));
    } finally {
      setListLoading(false);
    }
  }, []);

  useEffect(() => {
    void refreshList();
  }, [refreshList]);

  useEffect(() => {
    let cancelled = false;
    setDetailLoading(true);
    getDigestDetail(selectedDate)
      .then((next) => {
        if (cancelled) return;
        setDetail(next);
        setDetailError(null);
      })
      .catch((error: unknown) => {
        if (cancelled) return;
        setDetail(null);
        setDetailError(describeError(error, "加载简报失败，请重试。"));
      })
      .finally(() => {
        if (!cancelled) setDetailLoading(false);
      });
    return () => {
      cancelled = true;
    };
  }, [selectedDate, detailTick]);

  // 后台调度生成完成时发出事件；页面跟着刷新列表与当前详情。
  useEffect(() => {
    if (!isTauri()) return;
    let disposed = false;
    const listener = getCurrentWindow().listen(DIGEST_UPDATED_EVENT, () => {
      if (disposed) return;
      void refreshList();
      setDetailTick((tick) => tick + 1);
    });
    return () => {
      disposed = true;
      void listener.then((stop) => stop()).catch(() => {});
    };
  }, [refreshList]);

  // 生成中（包括启动补跑）时轮询，直到状态落定。
  const running = generating || detail?.digest?.status === "running";
  useEffect(() => {
    if (!running) return;
    const timer = window.setInterval(() => {
      void refreshList();
      setDetailTick((tick) => tick + 1);
    }, 2500);
    return () => window.clearInterval(timer);
  }, [running, refreshList]);

  const displayRows = useMemo<DigestRow[]>(() => {
    const mapped: DigestRow[] = rows.map((row) => ({
      date: row.date,
      status: row.status,
      attempt: row.attempt,
      finishedAt: row.finishedAt,
    }));
    if (!mapped.some((row) => row.date === today)) {
      mapped.unshift({ date: today, status: "none", attempt: 0, finishedAt: null });
    }
    return mapped;
  }, [rows, today]);

  const selectedRow = displayRows.find((row) => row.date === selectedDate) ?? null;
  const status: DigestRowStatus = selectedRow?.status ?? "none";

  const generate = useCallback(async () => {
    if (generating) return;
    setGenerating(true);
    setActionError(null);
    try {
      const digest = await generateDigestNow();
      setSelectedDate(digest.date);
      await refreshList();
      setDetailTick((tick) => tick + 1);
    } catch (error) {
      setActionError(describeError(error, "生成失败，请稍后重试。"));
      await refreshList();
      setDetailTick((tick) => tick + 1);
    } finally {
      setGenerating(false);
    }
  }, [generating, refreshList]);

  const actions = useMemo(
    () => (
      <div className="flex items-center gap-2">
        <Button size="sm" variant="outline" onClick={onOpenSettings}>
          设置
        </Button>
        <Button
          size="sm"
          disabled={generating || status === "running"}
          onClick={() => void generate()}
        >
          {generating || status === "running" ? "生成中…" : generateLabel(status)}
        </Button>
      </div>
    ),
    [generating, status, generate, onOpenSettings],
  );

  useToolbarSlot({ title: "朝闻夕拾", actions });

  return (
    <div className="flex min-h-0 flex-1 flex-col lg:flex-row">
      <aside
        className="max-h-64 shrink-0 overflow-y-auto border-b border-border lg:max-h-none lg:w-64 lg:border-r lg:border-b-0"
        aria-label="简报历史"
        aria-busy={listLoading}
      >
        {listError ? (
          <div className="m-3 callout callout-error px-3 py-2 text-sm text-destructive">
            <p>{listError}</p>
            <button
              className="mt-2 text-xs font-medium underline"
              type="button"
              onClick={() => void refreshList()}
            >
              重新加载
            </button>
          </div>
        ) : null}
        {!listError ? (
          <div className="divide-y divide-border">
            {displayRows.map((row) => {
              const metaInfo = statusMeta[row.status];
              return (
                <ListItem
                  key={row.date}
                  active={row.date === selectedDate}
                  flush
                  className="px-4 py-3"
                  aria-current={row.date === selectedDate ? "true" : undefined}
                  onClick={() => setSelectedDate(row.date)}
                >
                  <span className="flex items-start justify-between gap-2">
                    <ListItemTitle clamp={1}>
                      {row.date === today ? `今天 · ${row.date}` : row.date}
                    </ListItemTitle>
                    <StatusIcon
                      className="mt-0.5"
                      tone={metaInfo.tone}
                      label={metaInfo.label}
                      title={metaInfo.hint}
                    />
                  </span>
                  <ListItemMeta>
                    {row.status === "failed" && row.attempt > 0 ? (
                      <span>第 {row.attempt} 次</span>
                    ) : null}
                    {row.status === "success" && row.finishedAt ? (
                      <span>{formatClock(row.finishedAt)} 生成</span>
                    ) : null}
                    {row.status === "none" ? <span>尚未生成</span> : null}
                  </ListItemMeta>
                </ListItem>
              );
            })}
          </div>
        ) : null}
      </aside>

      <section className="min-h-0 min-w-0 flex-1 overflow-y-auto" aria-label="简报内容">
        <DigestDetailPane
          date={selectedDate}
          detail={detail}
          loading={detailLoading && detail === null}
          error={detailError}
          generating={generating}
          sources={sources}
          scheduleEnabled={settings?.enabled ?? true}
          scheduleTime={settings?.scheduleTime ?? "08:00"}
          onGenerate={() => void generate()}
        />
        {actionError ? (
          <div className="mx-5 mb-5 callout callout-error px-3 py-2 text-sm text-destructive sm:mx-7">
            {actionError}
          </div>
        ) : null}
      </section>
    </div>
  );
}

export default DigestPage;
