import { useCallback, useEffect, useState } from "react";
import { isTauri } from "@tauri-apps/api/core";
import { getCurrentWindow } from "@tauri-apps/api/window";

import { Badge, Button, Row } from "../components/ui";
import ChatPage from "../features/agent/ChatPage";
import CapturesPage from "../features/captures/CapturesPage";
import DigestPage from "../features/digest/DigestPage";
import InboxPage from "../features/inbox/InboxPage";
import RepoDetail from "../features/repos/RepoDetail";
import ReposPage from "../features/repos/ReposPage";
import SearchPage from "../features/search/SearchPage";
import SettingsPage from "../features/settings/SettingsPage";
import type { SettingsCategory } from "../features/settings/categories";
import TasksPage from "../features/tasks/TasksPage";
import UpdateToast from "../features/update/UpdateToast";
import {
  countCaptures,
  countInboxMessages,
  countTasks,
  getMigrationNotice,
  openCapture,
  type CaptureCounts,
  type InboxCounts,
  type MigrationNotice,
  type TaskCounts,
} from "../lib/api";
import { appEnvironment } from "../lib/env";
import { onCapturesChanged, onInboxChanged, onTasksChanged } from "../lib/events";
import { ConfirmProvider } from "./ConfirmProvider";
import { parseInitialNavigation, viewOf, type View } from "./navigation";
import { NavigationProvider } from "./NavigationProvider";
import { ToolbarProvider } from "./toolbar";
import { TopBar } from "./TopBar";
import { useNavigation } from "./useNavigation";

const emptyCounts: CaptureCounts = { all: 0, active: 0, archived: 0 };
const emptyTaskCounts: TaskCounts = { open: 0, done: 0, cancelled: 0, all: 0 };
const emptyInboxCounts: InboxCounts = {
  all: 0,
  pending: 0,
  task: 0,
  dismissed: 0,
  unread: 0,
};

const navItems: Array<{ id: View; label: string }> = [
  { id: "inbox", label: "收件箱" },
  { id: "tasks", label: "待办" },
  { id: "captures", label: "随记" },
  { id: "repos", label: "仓库" },
  { id: "search", label: "搜索" },
  { id: "agent", label: "对话" },
  { id: "digest", label: "朝闻夕拾" },
  { id: "settings", label: "设置" },
];

/**
 * 外壳只做一件事：把 URL 展开成初始历史，交给导航栈托管。
 * `?view=captures&repo=<id>&thread=<id>&tag=<id>` 只用于逐页走查与分享定位，
 * 缺省是收件箱；`tag` 是随记子栏的初始筛选。旧链接 `?view=tags` 不再命中导航项。
 */
function AppShell() {
  const [initial] = useState(() => parseInitialNavigation(window.location.search));
  return (
    <NavigationProvider initial={initial.state}>
      {/* 确认弹层放在导航栈里面：守卫的 `await confirm(...)` 需要它就在上层，且不受页面卸载影响。 */}
      <ConfirmProvider>
        <Shell initialTagIds={initial.initialTagIds} />
      </ConfirmProvider>
    </NavigationProvider>
  );
}

function Shell({ initialTagIds }: { initialTagIds: string[] }) {
  const { route, push, replace } = useNavigation();
  const view = viewOf(route);
  const repoId =
    route.kind === "repo" ? route.repoId : route.kind === "thread" ? route.repoId : null;
  const threadId = route.kind === "thread" ? route.threadId : null;
  const inboxMessageId = route.kind === "inbox" ? route.messageId : null;
  const [counts, setCounts] = useState<CaptureCounts>(emptyCounts);
  const [taskCounts, setTaskCounts] = useState<TaskCounts>(emptyTaskCounts);
  const [inboxCounts, setInboxCounts] = useState<InboxCounts>(emptyInboxCounts);
  const [notice, setNotice] = useState<MigrationNotice | null>(null);
  const [noticeDismissed, setNoticeDismissed] = useState(false);
  const [settingsCategory, setSettingsCategory] = useState<SettingsCategory>("account");

  // 三个角标互不影响：任意一个失败时保留上一次的数字。
  const refreshCounts = useCallback(async () => {
    const [captures, tasks, inbox] = await Promise.allSettled([
      countCaptures(),
      countTasks(),
      countInboxMessages(),
    ]);
    if (captures.status === "fulfilled") setCounts(captures.value);
    if (tasks.status === "fulfilled") setTaskCounts(tasks.value);
    if (inbox.status === "fulfilled") setInboxCounts(inbox.value);
  }, []);

  useEffect(() => {
    void refreshCounts();
    const stopCaptures = onCapturesChanged(() => void refreshCounts());
    const stopTasks = onTasksChanged(() => void refreshCounts());
    const stopInbox = onInboxChanged(() => void refreshCounts());
    return () => {
      stopCaptures();
      stopTasks();
      stopInbox();
    };
  }, [refreshCounts]);

  useEffect(() => {
    if (!isTauri()) return;
    void getMigrationNotice()
      .then(setNotice)
      .catch(() => setNotice(null));
  }, []);

  // 托盘与后台同步都会改动数据，统一在这里刷新角标。
  useEffect(() => {
    if (!isTauri()) return;
    let disposed = false;
    const currentWindow = getCurrentWindow();
    const stops: Array<() => void> = [];
    for (const event of [
      "github-sync-updated",
      "inbox-sync-updated",
      "quick-capture-completed",
      "tasks-updated",
    ]) {
      void currentWindow
        .listen(event, () => {
          if (!disposed) void refreshCounts();
        })
        .then((stop) => {
          if (disposed) stop();
          else stops.push(stop);
        });
    }
    return () => {
      disposed = true;
      stops.forEach((stop) => stop());
    };
  }, [refreshCounts]);

  /** 侧边栏：改写栈顶，不加深栈；连续点五次仍然只需要后退一次。 */
  function navigate(next: View) {
    // 从侧栏进设置时总是回到第一个分类，不沿用上次停留的分类。
    if (next === "settings") setSettingsCategory("account");
    replace({ kind: "view", view: next });
  }

  /** 从别的页面跳到设置时指定初始分类（例如朝闻夕拾页的「设置」）。 */
  function openSettings(category: SettingsCategory = "account") {
    setSettingsCategory(category);
    replace({ kind: "view", view: "settings" });
  }

  /** 收件箱里的通知命中本地线程时，直接落到仓库详情的线程页。 */
  function openThread(nextRepoId: string, nextThreadId: string) {
    push({ kind: "thread", repoId: nextRepoId, threadId: nextThreadId });
  }

  /** 待办「查看原消息」：回到收件箱并定位到那条消息。 */
  function openInboxMessage(id: string) {
    push({ kind: "inbox", messageId: id });
  }

  function openRepo(id: string) {
    push({ kind: "repo", repoId: id });
  }

  /** 仓库详情里再进线程：在仓库之上加一层，后退回到仓库，tab 状态原地保留。 */
  function openRepoThread(nextThreadId: string) {
    if (!repoId) return;
    push({ kind: "thread", repoId, threadId: nextThreadId });
  }

  const showMigrationNotice = Boolean(notice?.migratedTo) && !noticeDismissed;

  return (
    <main className="flex min-h-screen flex-col bg-background text-foreground lg:h-screen lg:overflow-hidden lg:flex-row">
      <aside className="flex w-full shrink-0 flex-col border-b border-border px-4 py-4 lg:h-full lg:w-60 lg:overflow-y-auto lg:border-r lg:border-b-0 lg:px-5 lg:py-6">
        <div className="flex items-center gap-2">
          <h1 className="text-base font-bold tracking-tight">TomatoDesk</h1>
          {appEnvironment === "development" ? <Badge tone="outline">DEV</Badge> : null}
        </div>

        <Button className="mt-5 w-full" onClick={() => void openCapture()}>
          新建随记
        </Button>

        <nav className="mt-5 grid grid-cols-2 gap-1 lg:grid-cols-1" aria-label="主导航">
          {navItems.map((item) => (
            <Row
              key={item.id}
              active={view === item.id}
              aria-current={view === item.id ? "page" : undefined}
              trailing={
                item.id === "inbox" ? (
                  <span className="font-mono text-xs text-muted-foreground">
                    {inboxCounts.pending}
                  </span>
                ) : item.id === "tasks" ? (
                  <span className="font-mono text-xs text-muted-foreground">{taskCounts.open}</span>
                ) : item.id === "captures" ? (
                  <span className="font-mono text-xs text-muted-foreground">{counts.active}</span>
                ) : null
              }
              onClick={() => navigate(item.id)}
            >
              {item.label}
            </Row>
          ))}
        </nav>

        <div className="mt-auto hidden border-t border-border pt-4 font-mono text-xs leading-5 text-muted-foreground lg:block">
          <p>Ctrl + K 聚焦搜索</p>
        </div>
      </aside>

      <section className="flex min-h-0 min-w-0 flex-1 flex-col lg:overflow-hidden">
        <ToolbarProvider>
          <TopBar />

          {showMigrationNotice && notice ? (
            <div className="flex flex-wrap items-start justify-between gap-3 callout callout-warning border-b border-border px-5 py-3 text-sm sm:px-7">
              <p className="min-w-0 leading-6">
                数据已更新到新版本，旧版本已自动备份。
                {notice.message ? <span className="ml-1">{notice.message}</span> : null}
              </p>
              <button
                className="shrink-0 text-xs font-medium text-muted-foreground underline hover:text-foreground"
                type="button"
                onClick={() => setNoticeDismissed(true)}
              >
                知道了
              </button>
            </div>
          ) : null}

          {/* key 只取视图名：进详情不换视图，列表因此不会被卸载。 */}
          <div key={view} className="flex min-h-0 flex-1 flex-col animate-view-in">
            {view === "inbox" ? (
              <InboxPage
                onOpenTasks={() => navigate("tasks")}
                onOpenThread={openThread}
                initialMessageId={inboxMessageId}
              />
            ) : null}
            {view === "tasks" ? <TasksPage onOpenMessage={openInboxMessage} /> : null}
            {view === "captures" ? <CapturesPage initialTagIds={initialTagIds} /> : null}
            {view === "repos" ? (
              repoId ? (
                <RepoDetail repoId={repoId} openThreadId={threadId} onOpenThread={openRepoThread} />
              ) : (
                <ReposPage onOpenRepo={openRepo} onOpenSettings={() => openSettings("account")} />
              )
            ) : null}
            {view === "search" ? <SearchPage /> : null}
            {view === "agent" ? <ChatPage /> : null}
            {view === "digest" ? (
              <DigestPage onOpenSettings={() => openSettings("digest")} />
            ) : null}
            {view === "settings" ? (
              <SettingsPage category={settingsCategory} onCategoryChange={setSettingsCategory} />
            ) : null}
          </div>
        </ToolbarProvider>
      </section>

      <UpdateToast />
    </main>
  );
}

export default AppShell;
