/**
 * 订阅 store 的 hooks。
 *
 * `useSyncExternalStore` 要求 `getSnapshot` 返回稳定引用——store 内部已经缓存快照，
 * 这里只负责把订阅粒度交出去：整页用 `useAgentState`，单条消息用 `useAgentMessage`。
 */

import { useSyncExternalStore } from "react";

import { agentStore, type AgentMessageView, type AgentState } from "./agentStore";

export function useAgentState(): AgentState {
  return useSyncExternalStore(agentStore.subscribe, agentStore.getSnapshot, agentStore.getSnapshot);
}

/** 单条消息：只有这条消息变了才会重渲染，其余组件的 delta 与它无关。 */
export function useAgentMessage(id: string): AgentMessageView | undefined {
  return useSyncExternalStore(
    agentStore.subscribeMessage(id),
    () => agentStore.getMessage(id),
    () => agentStore.getMessage(id),
  );
}
