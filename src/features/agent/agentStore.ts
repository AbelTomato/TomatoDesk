/**
 * 对话 store 的单例：把命令层接进 `createAgentStore`。
 *
 * 状态逻辑在 `agentStoreCore.ts`，这里只做接线，所以单测不需要 Tauri。
 */

import {
  cancelAgentTurn,
  createAgentConversation,
  deleteAgentConversation,
  getAgentMessages,
  listAgentConversations,
  probeAgentProviders,
  regenerateAgentConversationTitle,
  renameAgentConversation,
  sendAgentMessage,
} from "../../lib/api";
import { createAgentStore, type AgentGateway } from "./agentStoreCore";

const gateway: AgentGateway = {
  listConversations: () => listAgentConversations(),
  createConversation: (choice) => createAgentConversation(choice),
  messages: (conversationId, limit) => getAgentMessages(conversationId, limit),
  send: (conversationId, text) => sendAgentMessage(conversationId, text),
  cancel: (conversationId) => cancelAgentTurn(conversationId),
  deleteConversation: (conversationId) => deleteAgentConversation(conversationId),
  renameConversation: (conversationId, title) => renameAgentConversation(conversationId, title),
  regenerateTitle: (conversationId) => regenerateAgentConversationTitle(conversationId),
  probe: () => probeAgentProviders(),
};

export const agentStore = createAgentStore(gateway);

export type {
  AgentMessageView,
  AgentState,
  AgentStore,
  AgentToolEntry,
  NewConversationChoice,
} from "./agentStoreCore";
export { MESSAGE_WINDOW, hasUsableProvider } from "./agentStoreCore";
