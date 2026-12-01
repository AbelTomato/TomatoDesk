/**
 * 订阅后端 `agent-stream` 事件。
 *
 * 一批事件里既有拼好的增量（`parts`）也有语义事件（`events`），
 * 一次性交给 store 灌入——前端不做节流，节流已经在 Rust 侧按 16ms 做完了。
 */

import { useEffect } from "react";
import { listen } from "@tauri-apps/api/event";
import { isTauri } from "@tauri-apps/api/core";

import { AGENT_STREAM_EVENT, type AgentStreamBatch } from "../../lib/api";
import { agentStore } from "./agentStore";

export function useAgentStream(): void {
  useEffect(() => {
    if (!isTauri()) return;
    let disposed = false;
    let stop: (() => void) | null = null;

    void listen<AgentStreamBatch>(AGENT_STREAM_EVENT, (event) => {
      agentStore.applyBatch(event.payload);
    }).then((unlisten) => {
      if (disposed) unlisten();
      else stop = unlisten;
    });

    return () => {
      disposed = true;
      stop?.();
    };
  }, []);
}
