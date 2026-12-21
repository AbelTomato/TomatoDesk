import { describe, expect, it, vi } from "vitest";

import type {
  AgentConversationSummary,
  AgentMessage,
  AgentPreferences,
  AgentProvider,
  AgentStreamBatch,
  ApprovalRequest,
} from "../../lib/api";
import {
  activeModelOf,
  createAgentStore,
  hasUsableProvider,
  type AgentGateway,
} from "./agentStoreCore";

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
  titleSource: "first_message",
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
    renameConversation: async (_id, title) => ({
      ...conversation,
      title,
      titleSource: "manual",
    }),
    regenerateTitle: async () => null,
    probe: async () => [provider("ok")],
    getPreferences: async () => ({ selectedProviderId: null, lastModel: null }),
    setLastModel: async (model) => ({ selectedProviderId: null, lastModel: model }),
    setConversationModel: async (conversationId, model) => ({
      ...conversation,
      id: conversationId,
      model,
    }),
    listPendingApprovals: async () => [],
    decideApproval: async (approvalId, approve) =>
      approval({
        id: approvalId,
        status: approve ? "approved" : "rejected",
      }),
    ...overrides,
  };
}

function approval(overrides: Partial<ApprovalRequest> = {}): ApprovalRequest {
  return {
    id: "a1",
    conversationId: "c1",
    sessionId: "s1",
    source: "mcp_tool",
    toolName: "create_task",
    title: "新建待办「整理周报」",
    argumentsJson: '{"title":"整理周报"}',
    sideEffect: "write",
    status: "pending",
    createdAt: "2026-12-01T00:00:00.000Z",
    resolvedAt: null,
    expiresAt: "2026-12-01T00:05:00.000Z",
    resultJson: null,
    ...overrides,
  };
}

function preferences(lastModel: string | null): AgentPreferences {
  return { selectedProviderId: null, lastModel };
}

/** 说过话的旧会话：模型切换只改会话自身，不写全局记忆。 */
const oldConversation: AgentConversationSummary = {
  ...conversation,
  id: "c-old",
  model: "m1",
  lastMessageAt: "2026-12-02T00:00:00.000Z",
};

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

  it("title_updated 对后台会话也生效", async () => {
    const second: AgentConversationSummary = { ...conversation, id: "c2", title: "旧标题" };
    const store = createAgentStore(
      gateway({ listConversations: async () => [conversation, second] }),
    );
    await store.bootstrap();

    store.applyBatch(
      batch({
        conversationId: "c2",
        messageId: null,
        events: [
          {
            type: "title_updated",
            conversationId: "c2",
            title: "自动生成的标题",
            titleSource: "generated",
          },
        ],
      }),
    );

    const updated = store.getSnapshot().conversations.find((item) => item.id === "c2");
    expect(updated?.title).toBe("自动生成的标题");
    expect(updated?.titleSource).toBe("generated");
  });

  it("后到的自动标题事件不覆盖本地手动标题", async () => {
    const store = createAgentStore(
      gateway({
        listConversations: async () => [
          { ...conversation, title: "手动标题", titleSource: "manual" },
        ],
      }),
    );
    await store.bootstrap();

    store.applyBatch(
      batch({
        events: [
          {
            type: "title_updated",
            conversationId: "c1",
            title: "自动标题",
            titleSource: "generated",
          },
        ],
      }),
    );

    expect(store.getSnapshot().conversations[0].title).toBe("手动标题");
    expect(store.getSnapshot().conversations[0].titleSource).toBe("manual");
  });

  it("手动重命名会去掉首尾空白并更新列表", async () => {
    const renameConversation = vi.fn(async (_id: string, title: string) => ({
      ...conversation,
      title,
      titleSource: "manual" as const,
    }));
    const store = createAgentStore(gateway({ renameConversation }));
    await store.bootstrap();

    await expect(store.renameConversation("c1", "  我的会话  ")).resolves.toBe(true);

    expect(renameConversation).toHaveBeenCalledWith("c1", "我的会话");
    expect(store.getSnapshot().conversations[0].title).toBe("我的会话");
    expect(store.getSnapshot().conversations[0].titleSource).toBe("manual");
  });

  it("重新生成标题期间标记会话并在完成后更新", async () => {
    let resolve!: (value: AgentConversationSummary | null) => void;
    const regenerateTitle = vi.fn(
      () =>
        new Promise<AgentConversationSummary | null>((next) => {
          resolve = next;
        }),
    );
    const store = createAgentStore(gateway({ regenerateTitle }));
    await store.bootstrap();

    const pending = store.regenerateTitle("c1");
    expect(store.getSnapshot().regeneratingId).toBe("c1");

    resolve({ ...conversation, title: "生成的标题", titleSource: "generated" });
    await expect(pending).resolves.toBe(true);

    expect(store.getSnapshot().regeneratingId).toBeNull();
    expect(store.getSnapshot().conversations[0].title).toBe("生成的标题");
    expect(store.getSnapshot().conversations[0].titleSource).toBe("generated");
  });

  it("重新生成失败时保留原标题并结束加载态", async () => {
    const store = createAgentStore(gateway({ regenerateTitle: async () => null }));
    await store.bootstrap();

    await expect(store.regenerateTitle("c1")).resolves.toBe(false);

    expect(store.getSnapshot().regeneratingId).toBeNull();
    expect(store.getSnapshot().conversations[0].title).toBe("新对话");
  });

  it("列表刷新不会把已生成的标题覆盖回旧标题", async () => {
    const listConversations = vi.fn(async () => [conversation]);
    const store = createAgentStore(gateway({ listConversations }));
    await store.bootstrap();

    store.applyBatch(
      batch({
        events: [
          {
            type: "title_updated",
            conversationId: "c1",
            title: "生成的标题",
            titleSource: "generated",
          },
        ],
      }),
    );
    await store.send("再问一句");
    await vi.waitFor(() => expect(listConversations).toHaveBeenCalledTimes(2));

    expect(store.getSnapshot().conversations[0].title).toBe("生成的标题");
    expect(store.getSnapshot().conversations[0].titleSource).toBe("generated");
  });

  it("列表刷新时同等级标题以服务端为准", async () => {
    const local: AgentConversationSummary = {
      ...conversation,
      title: "本地旧标题",
      titleSource: "generated",
    };
    const remote: AgentConversationSummary = {
      ...conversation,
      title: "服务端新标题",
      titleSource: "generated",
    };
    let calls = 0;
    const listConversations = vi.fn(async () => (calls++ === 0 ? [local] : [remote]));
    const store = createAgentStore(gateway({ listConversations }));
    await store.bootstrap();

    await store.send("再问一句");
    await vi.waitFor(() => expect(listConversations).toHaveBeenCalledTimes(2));

    expect(store.getSnapshot().conversations[0].title).toBe("服务端新标题");
    expect(store.getSnapshot().conversations[0].titleSource).toBe("generated");
  });

  it("重命名失败时保留原标题并写入错误", async () => {
    const renameConversation = vi.fn(async () => {
      throw new Error("标题不能为空");
    });
    const store = createAgentStore(gateway({ renameConversation }));
    await store.bootstrap();

    await expect(store.renameConversation("c1", "我的会话")).resolves.toBe(false);

    expect(store.getSnapshot().conversations[0].title).toBe("新对话");
    expect(store.getSnapshot().conversations[0].titleSource).toBe("first_message");
    expect(store.getSnapshot().error).toBe("标题不能为空");
  });

  it("重新生成抛错时保留原标题、结束加载态并写入错误", async () => {
    const regenerateTitle = vi.fn(async () => {
      throw new Error("网关未就绪");
    });
    const store = createAgentStore(gateway({ regenerateTitle }));
    await store.bootstrap();

    await expect(store.regenerateTitle("c1")).resolves.toBe(false);

    expect(store.getSnapshot().regeneratingId).toBeNull();
    expect(store.getSnapshot().conversations[0].title).toBe("新对话");
    expect(store.getSnapshot().error).toBe("网关未就绪");
  });

  it("旧对话切模型只更新会话自己的 model", async () => {
    const setConversationModel = vi.fn(async (id: string, model: string) => ({
      ...oldConversation,
      id,
      model,
    }));
    const setLastModel = vi.fn(async (model: string) => preferences(model));
    const store = createAgentStore(
      gateway({
        listConversations: async () => [oldConversation],
        setConversationModel,
        setLastModel,
      }),
    );
    await store.bootstrap();

    await expect(store.setModel("m2")).resolves.toBe(true);

    expect(setConversationModel).toHaveBeenCalledWith("c-old", "m2");
    expect(setLastModel).not.toHaveBeenCalled();
    expect(store.getSnapshot().conversations[0].model).toBe("m2");
    expect(store.getSnapshot().preferences.lastModel).toBeNull();
  });

  it("新对话切模型同时写入全局记忆", async () => {
    const setConversationModel = vi.fn(async (id: string, model: string) => ({
      ...conversation,
      id,
      model,
    }));
    const setLastModel = vi.fn(async (model: string) => preferences(model));
    const store = createAgentStore(gateway({ setConversationModel, setLastModel }));
    await store.bootstrap();

    await expect(store.setModel("m2")).resolves.toBe(true);

    expect(setConversationModel).toHaveBeenCalledWith("c1", "m2");
    expect(setLastModel).toHaveBeenCalledWith("m2");
    expect(store.getSnapshot().conversations[0].model).toBe("m2");
    expect(store.getSnapshot().preferences.lastModel).toBe("m2");
  });

  it("流式生成中拒绝切换模型", async () => {
    const setConversationModel = vi.fn(async (id: string, model: string) => ({
      ...oldConversation,
      id,
      model,
    }));
    const store = createAgentStore(
      gateway({
        listConversations: async () => [oldConversation],
        setConversationModel,
      }),
    );
    await store.bootstrap();
    await store.send("再来一轮");
    expect(store.getSnapshot().streamingId).not.toBeNull();

    await expect(store.setModel("m2")).resolves.toBe(false);
    expect(setConversationModel).not.toHaveBeenCalled();
    expect(store.getSnapshot().conversations[0].model).toBe("m1");
  });

  it("activeModelOf：新对话看记忆模型，旧对话看会话 model", async () => {
    const oldStore = createAgentStore(
      gateway({
        listConversations: async () => [oldConversation],
        getPreferences: async () => preferences("m2"),
      }),
    );
    await oldStore.bootstrap();
    expect(activeModelOf(oldStore.getSnapshot())).toBe("m1");

    const newStore = createAgentStore(gateway({ getPreferences: async () => preferences("m2") }));
    await newStore.bootstrap();
    expect(newStore.getSnapshot().activeId).toBe("c1");
    expect(activeModelOf(newStore.getSnapshot())).toBe("m2");
  });

  it("网关未就绪时同步空模型列表不做静默回退", async () => {
    const setConversationModel = vi.fn(async (id: string, model: string) => ({
      ...oldConversation,
      id,
      model,
    }));
    const store = createAgentStore(
      gateway({ listConversations: async () => [oldConversation], setConversationModel }),
    );
    await store.bootstrap();

    await store.syncModels(null);
    await store.syncModels([]);

    expect(setConversationModel).not.toHaveBeenCalled();
    expect(store.getSnapshot().conversations[0].model).toBe("m1");
  });

  it("旧会话模型不在网关列表时静默改成第一个可用模型", async () => {
    const setConversationModel = vi.fn(async (id: string, model: string) => ({
      ...oldConversation,
      id,
      model,
    }));
    const store = createAgentStore(
      gateway({ listConversations: async () => [oldConversation], setConversationModel }),
    );
    await store.bootstrap();

    await store.syncModels(["m3", "m4"]);

    expect(setConversationModel).toHaveBeenCalledWith("c-old", "m3");
    expect(store.getSnapshot().conversations[0].model).toBe("m3");
    expect(store.getSnapshot().error).toBeNull();
  });

  it("旧会话模型仍在列表里时不改动", async () => {
    const setConversationModel = vi.fn(async (id: string, model: string) => ({
      ...oldConversation,
      id,
      model,
    }));
    const store = createAgentStore(
      gateway({ listConversations: async () => [oldConversation], setConversationModel }),
    );
    await store.bootstrap();

    await store.syncModels(["m2", "m1"]);

    expect(setConversationModel).not.toHaveBeenCalled();
    expect(store.getSnapshot().conversations[0].model).toBe("m1");
  });

  it("新对话的记忆模型不在列表时改用第一个可用模型并写回记忆", async () => {
    const setConversationModel = vi.fn(async (id: string, model: string) => ({
      ...conversation,
      id,
      model,
    }));
    const setLastModel = vi.fn(async (model: string) => preferences(model));
    const store = createAgentStore(
      gateway({
        getPreferences: async () => preferences("m-old"),
        setConversationModel,
        setLastModel,
      }),
    );
    await store.bootstrap();

    await store.syncModels(["m3", "m4"]);

    expect(setConversationModel).toHaveBeenCalledWith("c1", "m3");
    expect(setLastModel).toHaveBeenCalledWith("m3");
    expect(store.getSnapshot().conversations[0].model).toBe("m3");
    expect(store.getSnapshot().preferences.lastModel).toBe("m3");
    expect(activeModelOf(store.getSnapshot())).toBe("m3");
  });

  it("静默回退失败不写入错误提示", async () => {
    const setConversationModel = vi.fn(async () => {
      throw new Error("正在生成回复，请等这一轮结束后再切换模型");
    });
    const store = createAgentStore(
      gateway({ listConversations: async () => [oldConversation], setConversationModel }),
    );
    await store.bootstrap();

    await store.syncModels(["m3"]);

    expect(store.getSnapshot().error).toBeNull();
    expect(store.getSnapshot().conversations[0].model).toBe("m1");
  });
  it("进入会话时拉取该会话的待批单", async () => {
    const listPendingApprovals = vi.fn(async () => [approval()]);
    const store = createAgentStore(gateway({ listPendingApprovals }));
    await store.selectConversation("c1");

    expect(listPendingApprovals).toHaveBeenCalledWith("c1");
    expect(store.getSnapshot().approvals).toHaveLength(1);
  });

  it("审批事件在当前会话里增删待批单", async () => {
    const store = createAgentStore(gateway());
    await store.selectConversation("c1");
    const pending = approval();
    store.applyBatch(
      batch({
        events: [{ type: "approval_requested", conversationId: "c1", request: pending }],
      }),
    );
    expect(store.getSnapshot().approvals).toEqual([pending]);

    store.applyBatch(
      batch({
        events: [
          {
            type: "approval_resolved",
            conversationId: "c1",
            approvalId: pending.id,
            status: "approved",
          },
        ],
      }),
    );
    expect(store.getSnapshot().approvals).toEqual([]);
  });

  it("后台会话的审批事件不进入当前会话列表", async () => {
    const store = createAgentStore(gateway());
    await store.selectConversation("c1");
    store.applyBatch(
      batch({
        conversationId: "c2",
        events: [
          {
            type: "approval_requested",
            conversationId: "c2",
            request: approval({ conversationId: "c2" }),
          },
        ],
      }),
    );
    expect(store.getSnapshot().approvals).toEqual([]);
  });

  it("提交审批决策成功后从列表移除", async () => {
    const listPendingApprovals = vi.fn(async () => [approval()]);
    const decideApproval = vi.fn(async (id: string, approve: boolean) =>
      approval({ id, status: approve ? "approved" : "rejected" }),
    );
    const store = createAgentStore(gateway({ listPendingApprovals, decideApproval }));
    await store.selectConversation("c1");

    await expect(store.decideApproval("a1", true)).resolves.toBe(true);
    expect(decideApproval).toHaveBeenCalledWith("a1", true);
    expect(store.getSnapshot().approvals).toEqual([]);
    expect(store.getSnapshot().error).toBeNull();
  });

  it("审批冲突时刷新待批单并写入错误", async () => {
    const listPendingApprovals = vi.fn(async () => [approval()]);
    const decideApproval = vi.fn(async () => {
      throw new Error("审批单已处理（expired）");
    });
    const store = createAgentStore(gateway({ listPendingApprovals, decideApproval }));
    await store.selectConversation("c1");
    listPendingApprovals.mockResolvedValueOnce([]);

    await expect(store.decideApproval("a1", true)).resolves.toBe(false);
    expect(store.getSnapshot().approvals).toEqual([]);
    expect(store.getSnapshot().error).toContain("已处理");
  });
});
