/**
 * 导航历史：一条自建的内存栈，不接管 `window.history`。
 *
 * 用自建栈的唯一硬理由是「后退前能同步跑守卫」：`pushState` 产生的回退拦不住，
 * 等事件到手时页面已经切走、详情里的未保存草稿已经没了。代价是 URL 不随导航变化，
 * 刷新后回到 `?view=` 指定的初始路由。
 *
 * 这里只有纯数据与纯函数，React 相关的包装在 `useNavigation` / `NavigationProvider`。
 */

/** 侧边栏的一等视图；详情类路由都挂在它们下面。 */
export type View =
  "inbox" | "tasks" | "captures" | "repos" | "search" | "agent" | "digest" | "settings";

export const VIEW_IDS: View[] = [
  "inbox",
  "tasks",
  "captures",
  "repos",
  "search",
  "agent",
  "digest",
  "settings",
];

export const viewLabels: Record<View, string> = {
  inbox: "收件箱",
  tasks: "待办",
  captures: "随记",
  repos: "仓库",
  search: "搜索",
  agent: "对话",
  digest: "朝闻夕拾",
  settings: "设置",
};

/**
 * 一条历史条目。详情类条目自带 id，前进 / 后退才能原样还原那一屏；
 * 收件箱定位单独成一种，因为它要带消息 id 才能在回到收件箱时落到那一条。
 */
export type Route =
  | { kind: "view"; view: View }
  | { kind: "capture"; captureId: string }
  | { kind: "repo"; repoId: string }
  | { kind: "thread"; repoId: string; threadId: string }
  | { kind: "inbox"; messageId: string | null };

export interface NavigationState {
  /** 至少一项；`index` 指向当前的栈顶位置。 */
  entries: Route[];
  index: number;
}

export type NavigationAction =
  | { type: "push"; route: Route }
  | { type: "replace"; route: Route }
  | { type: "back" }
  | { type: "forward" }
  | { type: "jump"; index: number }
  | { type: "reset"; route: Route };

/**
 * 离场守卫：回答「现在能不能走」。返回 `false`（或 resolve 成 `false`）就拦下这次移动。
 * 异步的那一半是给自绘确认弹层留的——弹层要等用户点完才知道答案。
 */
export type NavigationGuard = () => boolean | Promise<boolean>;

/**
 * 依次跑守卫，串行等待：前一个弹层没回答完就不该弹第二个。
 * 任一返回 `false` 立即中止，后面的守卫看不到这次移动。
 */
export async function runNavGuards(guards: Iterable<NavigationGuard>): Promise<boolean> {
  for (const guard of guards) {
    if (!(await guard())) return false;
  }
  return true;
}

export function sameRoute(a: Route, b: Route): boolean {
  switch (a.kind) {
    case "view":
      return b.kind === "view" && a.view === b.view;
    case "capture":
      return b.kind === "capture" && a.captureId === b.captureId;
    case "repo":
      return b.kind === "repo" && a.repoId === b.repoId;
    case "thread":
      return b.kind === "thread" && a.repoId === b.repoId && a.threadId === b.threadId;
    case "inbox":
      return b.kind === "inbox" && a.messageId === b.messageId;
  }
}

export function navigationReducer(
  state: NavigationState,
  action: NavigationAction,
): NavigationState {
  const current = state.entries[state.index];
  switch (action.type) {
    case "push": {
      // 连点同一条不再叠一层：栈深要反映「层级」，不是点击次数。
      if (sameRoute(current, action.route)) return state;
      // 在历史中间 push 会丢掉后面的前进条目，与浏览器一致。
      const entries = [...state.entries.slice(0, state.index + 1), action.route];
      return { entries, index: entries.length - 1 };
    }
    case "replace": {
      if (sameRoute(current, action.route)) return state;
      const entries = state.entries.slice();
      entries[state.index] = action.route;
      return { entries, index: state.index };
    }
    case "back":
      return state.index === 0 ? state : { entries: state.entries, index: state.index - 1 };
    case "forward":
      return state.index + 1 >= state.entries.length
        ? state
        : { entries: state.entries, index: state.index + 1 };
    case "jump":
      if (action.index < 0 || action.index >= state.entries.length) return state;
      if (action.index === state.index) return state;
      return { entries: state.entries, index: action.index };
    case "reset":
      return { entries: [action.route], index: 0 };
  }
}

/** 某个条目实际渲染哪个视图；详情类条目落在它所属的视图上。 */
export function viewOf(route: Route): View {
  switch (route.kind) {
    case "view":
      return route.view;
    case "capture":
      return "captures";
    case "repo":
    case "thread":
      return "repos";
    case "inbox":
      return "inbox";
  }
}

/** 面包屑里用的短标签；当前页有页面注册的标题时以那个为准。 */
export function routeLabel(route: Route): string {
  switch (route.kind) {
    case "view":
      return viewLabels[route.view];
    case "capture":
      return "随记详情";
    case "repo":
      return "仓库详情";
    case "thread":
      return "内容详情";
    case "inbox":
      return "收件箱";
  }
}

export function isViewId(value: string | null): value is View {
  return value !== null && (VIEW_IDS as string[]).includes(value);
}

export interface InitialNavigation {
  state: NavigationState;
  /** `?view=captures&tag=<id>` 带进来的初始筛选，只作子栏初值。 */
  initialTagIds: string[];
}

/**
 * `?view=captures&repo=<id>&thread=<id>&tag=<id>&message=<id>` 只用于逐页走查与分享定位。
 * 深链接按层级展开成多条历史，后退能一层层退回去，而不是一步跳回列表。
 */
export function parseInitialNavigation(search: string): InitialNavigation {
  const params = new URLSearchParams(search);
  const requested = params.get("view");
  // 启动应用默认落在收件箱；`?view=` 只用于逐页走查与分享定位。
  const view: View = isViewId(requested) ? requested : "inbox";
  const entries: Route[] = [{ kind: "view", view }];
  let initialTagIds: string[] = [];

  if (view === "captures") {
    const tagId = params.get("tag");
    if (tagId) initialTagIds = [tagId];
  }
  if (view === "repos") {
    const repoId = params.get("repo");
    if (repoId) {
      entries.push({ kind: "repo", repoId });
      const threadId = params.get("thread");
      if (threadId) entries.push({ kind: "thread", repoId, threadId });
    }
  }
  if (view === "inbox") {
    const messageId = params.get("message");
    if (messageId) entries.push({ kind: "inbox", messageId });
  }

  return { state: { entries, index: entries.length - 1 }, initialTagIds };
}
