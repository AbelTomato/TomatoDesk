import { useCallback, useEffect, useState } from "react";
import { isTauri } from "@tauri-apps/api/core";
import { getCurrentWindow } from "@tauri-apps/api/window";

import {
  getGithubTokenStatus,
  getInboxReadBackStatus,
  listEmailAccounts,
  listGithubRepos,
  listGithubSyncRuns,
  type EmailAccountStatus,
  type GithubRepo,
  type GithubSyncRun,
  type InboxReadBackStatus,
} from "../../lib/api";

/**
 * 设置页各区块共用的数据。
 *
 * 仍然只保留**一个** `reload`：后台同步、邮箱回写队列、Token 变更都会让这几份数据
 * 同时过期，拆成每个区块各自加载，一次事件就要打一轮并发 IPC，还容易读到新旧混搭的状态。
 * 区块自己只持有「输入框里正在编辑什么」，业务数据都在这里。
 */
export interface SettingsData {
  repos: GithubRepo[];
  runs: GithubSyncRun[];
  tokenConfigured: boolean;
  readBack: InboxReadBackStatus;
  accounts: EmailAccountStatus[];
  error: string | null;
  notice: string | null;
  setError: (message: string | null) => void;
  setNotice: (message: string | null) => void;
  /** 删除邮箱账户时后端直接返回剩余列表，不必为一次删除再打一轮全量加载。 */
  setAccounts: (next: EmailAccountStatus[]) => void;
  setReadBack: (next: InboxReadBackStatus) => void;
  setTokenConfigured: (next: boolean) => void;
  reload: () => Promise<void>;
}

export function useSettingsData(): SettingsData {
  const [repos, setRepos] = useState<GithubRepo[]>([]);
  const [runs, setRuns] = useState<GithubSyncRun[]>([]);
  const [tokenConfigured, setTokenConfigured] = useState(false);
  const [readBack, setReadBack] = useState<InboxReadBackStatus>({
    pending: 0,
    blocked: 0,
    lastError: null,
  });
  const [accounts, setAccounts] = useState<EmailAccountStatus[]>([]);
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);

  const reload = useCallback(async () => {
    try {
      const [nextRepos, nextRuns, tokenStatus, nextReadBack, nextAccounts] = await Promise.all([
        listGithubRepos(),
        listGithubSyncRuns(),
        getGithubTokenStatus(),
        getInboxReadBackStatus(),
        listEmailAccounts(),
      ]);
      setRepos(nextRepos);
      setRuns(nextRuns);
      setTokenConfigured(tokenStatus.configured);
      setReadBack(nextReadBack);
      setAccounts(nextAccounts);
    } catch (loadError) {
      setError(loadError instanceof Error ? loadError.message : "加载设置失败。");
    }
  }, []);

  useEffect(() => {
    void reload();
    if (!isTauri()) return;
    let disposed = false;
    // 后台同步与回写队列都会改动这里的数据，几个事件都触发重载。
    const listener = Promise.all(
      ["github-sync-updated", "inbox-sync-updated", "inbox-read-back-updated"].map((event) =>
        getCurrentWindow().listen(event, () => {
          if (!disposed) void reload();
        }),
      ),
    );
    void listener.then((stops) => {
      if (disposed) stops.forEach((stop) => stop());
    });
    return () => {
      disposed = true;
      void listener.then((stops) => stops.forEach((stop) => stop())).catch(() => {});
    };
  }, [reload]);

  return {
    repos,
    runs,
    tokenConfigured,
    readBack,
    accounts,
    error,
    notice,
    setError,
    setNotice,
    setAccounts,
    setReadBack,
    setTokenConfigured,
    reload,
  };
}

export default useSettingsData;
