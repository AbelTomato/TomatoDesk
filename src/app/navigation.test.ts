import { describe, expect, it } from "vitest";

import {
  navigationReducer,
  parseInitialNavigation,
  routeLabel,
  runNavGuards,
  sameRoute,
  viewOf,
  type NavigationState,
  type Route,
} from "./navigation";

const captures: Route = { kind: "view", view: "captures" };
const inbox: Route = { kind: "view", view: "inbox" };
const tasks: Route = { kind: "view", view: "tasks" };
const search: Route = { kind: "view", view: "search" };
const captureA: Route = { kind: "capture", captureId: "a" };
const captureB: Route = { kind: "capture", captureId: "b" };
const repo: Route = { kind: "repo", repoId: "r1" };
const thread: Route = { kind: "thread", repoId: "r1", threadId: "t1" };

const start = (entries: Route[], index = entries.length - 1): NavigationState => ({
  entries,
  index,
});

describe("navigationReducer", () => {
  it("push 加一层，后退回到原处", () => {
    const pushed = navigationReducer(start([captures]), { type: "push", route: captureA });
    expect(pushed.entries).toEqual([captures, captureA]);
    expect(pushed.index).toBe(1);

    const popped = navigationReducer(pushed, { type: "back" });
    expect(popped.index).toBe(0);
    expect(popped.entries).toEqual([captures, captureA]);
  });

  it("push 同一个条目只保留一层", () => {
    const state = start([captures, captureA]);
    expect(navigationReducer(state, { type: "push", route: { ...captureA } })).toBe(state);
  });

  it("在历史中间 push 会截断后面的前进条目", () => {
    const state = start([captures, captureA, thread], 1);
    const next = navigationReducer(state, { type: "push", route: repo });
    expect(next.entries).toEqual([captures, captureA, repo]);
    expect(next.index).toBe(2);
  });

  it("replace 只改写栈顶，栈深不变", () => {
    const state = start([captures, captureA]);
    const next = navigationReducer(state, { type: "replace", route: tasks });
    expect(next).toEqual({ entries: [captures, tasks], index: 1 });
  });

  it("replace 成当前条目时不产生新状态", () => {
    const state = start([captures]);
    expect(navigationReducer(state, { type: "replace", route: { ...captures } })).toBe(state);
  });

  it("连续侧边栏切换不累积历史：后退一次就回到进入详情之前", () => {
    let state = start([captures]);
    state = navigationReducer(state, { type: "push", route: captureA });
    for (const view of ["tasks", "repos", "search", "settings", "inbox"] as const) {
      state = navigationReducer(state, { type: "replace", route: { kind: "view", view } });
    }
    expect(state.entries).toHaveLength(2);
    state = navigationReducer(state, { type: "back" });
    expect(state.entries[state.index]).toEqual(captures);
  });

  it("back / forward 到边界时停住", () => {
    const only = start([captures]);
    expect(navigationReducer(only, { type: "back" })).toBe(only);
    expect(navigationReducer(only, { type: "forward" })).toBe(only);

    const middle = start([captures, captureA], 0);
    const forward = navigationReducer(middle, { type: "forward" });
    expect(forward.index).toBe(1);
  });

  it("jump 跳到指定层级，越界时不动", () => {
    const state = start([captures, repo, thread]);
    expect(navigationReducer(state, { type: "jump", index: 0 }).index).toBe(0);
    expect(navigationReducer(state, { type: "jump", index: 9 })).toBe(state);
    expect(navigationReducer(state, { type: "jump", index: 2 })).toBe(state);
  });

  it("reset 清成单条历史", () => {
    const state = start([search, captureB]);
    expect(navigationReducer(state, { type: "reset", route: tasks })).toEqual({
      entries: [tasks],
      index: 0,
    });
  });
});

describe("sameRoute", () => {
  it("同类且 id 相同才算同一条", () => {
    expect(sameRoute(captureA, { ...captureA })).toBe(true);
    expect(sameRoute(captureA, captureB)).toBe(false);
    expect(sameRoute(repo, { kind: "repo", repoId: "r2" })).toBe(false);
    expect(sameRoute(thread, { kind: "thread", repoId: "r1", threadId: "t2" })).toBe(false);
    expect(sameRoute({ kind: "inbox", messageId: "m" }, { kind: "inbox", messageId: "m" })).toBe(
      true,
    );
    // 不同 kind 但 id 一样，仍然是两条不同的历史。
    expect(sameRoute(captureA, { kind: "repo", repoId: "a" })).toBe(false);
  });
});

describe("viewOf / routeLabel", () => {
  it("详情条目落在它所属的视图上", () => {
    expect(viewOf(captures)).toBe("captures");
    expect(viewOf(captureA)).toBe("captures");
    expect(viewOf(repo)).toBe("repos");
    expect(viewOf(thread)).toBe("repos");
    expect(viewOf({ kind: "inbox", messageId: "m" })).toBe("inbox");
  });

  it("面包屑标签是短名字", () => {
    expect(routeLabel(captures)).toBe("随记");
    expect(routeLabel(thread)).toBe("内容详情");
  });
});

describe("parseInitialNavigation", () => {
  it("缺省落到收件箱页的单条历史", () => {
    const { state, initialTagIds } = parseInitialNavigation("");
    expect(state).toEqual({ entries: [inbox], index: 0 });
    expect(initialTagIds).toEqual([]);
  });

  it("未知视图按收件箱页处理", () => {
    expect(parseInitialNavigation("?view=tags").state.entries).toEqual([inbox]);
  });

  it("仓库深链接按层级展开成多条历史", () => {
    const { state } = parseInitialNavigation("?view=repos&repo=r1&thread=t1");
    expect(state.entries).toEqual([{ kind: "view", view: "repos" }, repo, thread]);
    expect(state.index).toBe(2);
  });

  it("线程参数缺仓库时忽略", () => {
    const { state } = parseInitialNavigation("?view=repos&thread=t1");
    expect(state.entries).toEqual([{ kind: "view", view: "repos" }]);
  });

  it("收件箱定位多一层，后退能回到收件箱", () => {
    const { state } = parseInitialNavigation("?view=inbox&message=m1");
    expect(state.entries).toEqual([
      { kind: "view", view: "inbox" },
      { kind: "inbox", messageId: "m1" },
    ]);
  });

  it("标签筛选只作为随记子栏初值", () => {
    expect(parseInitialNavigation("?view=captures&tag=tag-1").initialTagIds).toEqual(["tag-1"]);
    expect(parseInitialNavigation("?view=tasks&tag=tag-1").initialTagIds).toEqual([]);
  });

  it("朝闻夕拾可以作为初始视图", () => {
    const { state } = parseInitialNavigation("?view=digest");
    expect(state.entries).toEqual([{ kind: "view", view: "digest" }]);
    expect(routeLabel({ kind: "view", view: "digest" })).toBe("朝闻夕拾");
  });
});

describe("runNavGuards", () => {
  it("全部通过才允许移动", async () => {
    const calls: string[] = [];
    const allowed = await runNavGuards([
      () => {
        calls.push("a");
        return true;
      },
      async () => {
        calls.push("b");
        return true;
      },
    ]);
    expect(allowed).toBe(true);
    expect(calls).toEqual(["a", "b"]);
  });

  it("任一拦下就中止，后面的守卫不再跑", async () => {
    const calls: string[] = [];
    const allowed = await runNavGuards([
      async () => {
        calls.push("a");
        return false;
      },
      () => {
        calls.push("b");
        return true;
      },
    ]);
    expect(allowed).toBe(false);
    expect(calls).toEqual(["a"]);
  });

  it("异步守卫串行：前一个没 resolve 前不跑下一个", async () => {
    const calls: string[] = [];
    let release: ((value: boolean) => void) | null = null;
    const gate = new Promise<boolean>((resolve) => {
      release = resolve;
    });
    const pendingRun = runNavGuards([
      () => {
        calls.push("a");
        return gate;
      },
      () => {
        calls.push("b");
        return true;
      },
    ]);
    await Promise.resolve();
    expect(calls).toEqual(["a"]);
    release!(true);
    expect(await pendingRun).toBe(true);
    expect(calls).toEqual(["a", "b"]);
  });
});
