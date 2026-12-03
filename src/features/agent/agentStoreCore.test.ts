import { describe, expect, it, vi } from "vitest";

import type {
  AgentConversationSummary,
  AgentMessage,
  AgentProvider,
  AgentStreamBatch,
} from "../../lib/api";
import { createAgentStore, hasUsableProvider, type AgentGateway } from "./agentStoreCore";

function message(overrides: Partial<AgentMessage> = {}): AgentMessage {
  return {
    id: "m1",
    conversationId: "c1",
    seq: 1,
    role: "assistant",
    content: "",
    status: "streaming",
    stopReason: null,
    errorCode: null,
    createdAt: "2026-12-01T00:00:00.000Z",
    parts: [],
    ...overrides,
  };
}

const conversation: AgentConversationSummary = {
  id: "c1",
  providerId: "fake",
  model: "",
  title: "新对话",
  lastMessageAt: null,
  createdAt: "2026-12-01T00:00:00.000Z",
};

function provider(probeStatus: AgentProvider["probeStatus"]): AgentProvider {
  return {
    id: "fake",
    kind: "acp",
    harness: "custom",
    label: "假 Agent",
    command: "fake-acp-agent",
    args: [],
    cwd: "C:/tmp",
    env: [],
    endpoint: "chat",
    mcpInjection: "acp",
    readonly: true,
    enabled: true,
    probeStatus,
    lastError: null,
    createdAt: "",
    updatedAt: "",
  };
}

function gateway(overrides: Partial<AgentGateway> = {}): AgentGateway {
  return {
    listConversations: async () => [conversation],
    createConversation: async () => ({ id: "c1" }),
    messages: async () => [message()],
    send: async () => message(),
    cancel: async () => {},
    deleteConversation: async () => {},
    probe: async () => [provider("ok")],
    ...overrides,
  };
}

function batch(overrides: Partial<AgentStreamBatch> = {}): AgentStreamBatch {
  return {
    conversationId: "c1",
    messageId: "m1",
    parts: [],
    events: [],
    ...overrides,
  };
}

describe("agentStore", () => {
  it("无变化时快照引用不变", async () => {
    const store = createAgentStore(gateway());
    await store.selectConversation("c1");

    const first = store.getSnapshot();
    expect(store.getSnapshot()).toBe(first);

    // 一次空批次不该改变引用：React 依赖这一点判断「没变」。
    store.applyBatch(batch());
    expect(store.getSnapshot()).toBe(first);
  });

  it("增量只通知对应消息的订阅者", async () => {
    const store = createAgentStore(
      gateway({ messages: async () => [message({ id: "m1" }), message({ id: "m2", seq: 2 })] }),
    );
    await store.selectConversation("c1");

    const first = vi.fn();
    const second = vi.fn();
    store.subscribeMessage("m1")(first);
    store.subscribeMessage("m2")(second);

    store.applyBatch(batch({ parts: [{ kind: "text", text: "你好" }] }));

    expect(first).toHaveBeenCalledTimes(1);
    expect(second).not.toHaveBeenCalled();
    expect(store.getMessage("m1")?.content).toBe("你好");
  });

  it("只处理当前会话的批次", async () => {
    const store = createAgentStore(gateway());
    await store.selectConversation("c1");

    store.applyBatch(
      batch({ conversationId: "other", parts: [{ kind: "text", text: "不该出现" }] }),
    );

    expect(store.getMessage("m1")?.content).toBe("");
  });

  it("收尾事件把状态收敛成 complete 或 interrupted", async () => {
    const store = createAgentStore(gateway());
    await store.selectConversation("c1");

    store.applyBatch(
      batch({
        events: [
          { type: "turn_completed", conversationId: "c1", messageId: "m1", stopReason: "end_turn" },
        ],
      }),
    );
    expect(store.getMessage("m1")?.status).toBe("complete");
    expect(store.getSnapshot().streamingId).toBeNull();

    const store2 = createAgentStore(gateway());
    await store2.selectConversation("c1");
    store2.applyBatch(
      batch({
        events: [
          {
            type: "turn_completed",
            conversationId: "c1",
            messageId: "m1",
            stopReason: "cancelled",
          },
        ],
      }),
    );
    expect(store2.getMessage("m1")?.status).toBe("interrupted");
  });

  it("失败事件记下错误码与文案", async () => {
    const store = createAgentStore(gateway());
    await store.selectConversation("c1");

    store.applyBatch(
      batch({
        events: [
          {
            type: "turn_failed",
            conversationId: "c1",
            messageId: "m1",
            errorCode: "harness_exited",
            message: "harness 进程已退出",
          },
        ],
      }),
    );

    expect(store.getMessage("m1")?.status).toBe("failed");
    expect(store.getMessage("m1")?.errorCode).toBe("harness_exited");
    expect(store.getSnapshot().error).toBe("harness 进程已退出");
  });

  it("发送后重新取消息并进入生成中", async () => {
    const messages = [message({ id: "u1", role: "user", content: "问题", seq: 1 })];
    const store = createAgentStore(
      gateway({
        messages: async () => messages,
        send: async () => message({ id: "a1", seq: 2 }),
      }),
    );
    await store.selectConversation("c1");
    await store.send("问题");

    expect(store.getSnapshot().streamingId).toBe("a1");
    expect(store.getSnapshot().messages).toHaveLength(1);
  });

  it("bootstrap 在 harness 不可用时不新建会话", async () => {
    const createConversation = vi.fn(async () => ({ id: "c1" }));
    const store = createAgentStore(
      gateway({ probe: async () => [provider("missing")], createConversation }),
    );

    await store.bootstrap();

    expect(createConversation).not.toHaveBeenCalled();
    expect(store.getSnapshot().loading).toBe(false);
  });

  it("hasUsableProvider 只认探测通过的描述符", () => {
    expect(hasUsableProvider([provider("ok")])).toBe(true);
    expect(hasUsableProvider([provider("missing"), provider("failed")])).toBe(false);
  });

  it("删除当前会话后自动选下一条", async () => {
    const second: AgentConversationSummary = { ...conversation, id: "c2", title: "第二条" };
    const listConversations = vi
      .fn<AgentGateway["listConversations"]>()
      .mockResolvedValueOnce([conversation, second])
      .mockResolvedValueOnce([second]);
    const remove = vi.fn(async () => {});
    const store = createAgentStore(gateway({ listConversations, deleteConversation: remove }));

    await store.bootstrap();
    await store.deleteConversation("c1");

    expect(remove).toHaveBeenCalledWith("c1");
    // 先断开再选：中途不能拿已经删掉的 id 去取消息。
    expect(store.getSnapshot().activeId).toBe("c2");
    expect(store.getSnapshot().conversations.map((item) => item.id)).toEqual(["c2"]);
  });

  it("删除非当前会话不动当前选择", async () => {
    const second: AgentConversationSummary = { ...conversation, id: "c2", title: "第二条" };
    const store = createAgentStore(
      gateway({ listConversations: async () => [conversation, second] }),
    );
    await store.selectConversation("c2");

    await store.deleteConversation("c1");

    expect(store.getSnapshot().activeId).toBe("c2");
  });
});
