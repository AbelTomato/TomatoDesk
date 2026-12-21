/**
 * Agent：会话与消息、harness 描述符、网关探测，以及网关的 `router.toml` 配置。
 */

import { call } from "./client";
import type { ApprovalRequest, ApprovalStatus } from "./approvals";

export type AgentMessageRole = "user" | "assistant";
/** `streaming` 只出现在生成过程中；重启后残留的会被后端改成 `interrupted`。 */
export type AgentMessageStatus = "streaming" | "complete" | "interrupted" | "failed";
export type AgentMessagePartKind = "text" | "reasoning" | "tool_call" | "tool_result" | "notice";
export type AgentProbeStatus = "unknown" | "ok" | "missing" | "not_installed" | "failed";

export interface AgentMessagePart {
  id: string;
  messageId: string;
  ordinal: number;
  kind: AgentMessagePartKind;
  /** 原文 JSON：工具调用结构随 harness 变化，渲染时再按需解析。 */
  payloadJson: string;
}

export interface AgentMessage {
  id: string;
  conversationId: string;
  seq: number;
  role: AgentMessageRole;
  content: string;
  status: AgentMessageStatus;
  /** harness 的原始结束原因，例如 `end_turn` / `cancelled`。 */
  stopReason: string | null;
  /** 失败分类，前端据此选文案。 */
  errorCode: string | null;
  createdAt: string;
  parts: AgentMessagePart[];
}

/** 会话标题来源：首条消息截断、模型总结、手动重命名。 */
export type AgentTitleSource = "first_message" | "generated" | "manual";

export interface AgentConversationSummary {
  id: string;
  providerId: string;
  model: string;
  title: string;
  /** 决定刷新列表时谁覆盖谁：manual > generated > first_message。 */
  titleSource: AgentTitleSource;
  lastMessageAt: string | null;
  createdAt: string;
}

export interface AgentConversation extends AgentConversationSummary {
  acpSessionId: string | null;
}

/**
 * 具体是哪种 harness。决定启动上下文怎么组装：
 * `tomato_agent` / `codex` 由驱动层生成环境变量，`custom` 只原样透传描述符里的。
 * `opencode` 后端会直接拒绝（推迟到 v1.1），列在这里只是为了显示旧数据。
 */
export type AgentHarness = "tomato_agent" | "codex" | "opencode" | "custom";

/** 描述符里能存的一个环境变量。密钥不在此列——后端写入时直接拒。 */
export interface AgentProviderEnv {
  name: string;
  value: string;
}

export interface AgentProvider {
  id: string;
  kind: "acp" | "cli_stdout";
  harness: AgentHarness;
  label: string;
  command: string;
  args: string[];
  /** 空沙箱目录，由后端固定为 `agent-sandbox/<id>`，不开放编辑。 */
  cwd: string;
  env: AgentProviderEnv[];
  endpoint: "responses" | "chat";
  mcpInjection: "acp" | "config";
  readonly: boolean;
  enabled: boolean;
  probeStatus: AgentProbeStatus;
  lastError: string | null;
  createdAt: string;
  updatedAt: string;
}

/** 合帧后的增量：同一 `(消息, 类型)` 已拼成一段。 */
export interface AgentStreamPart {
  kind: "text" | "reasoning";
  text: string;
}

/**
 * 归一化事件。`type` 与 Rust 侧 `AgentEvent` 的序列化名一一对应。
 * 增量事件不会出现在 `events` 里——它们已经被合进 `parts`。
 */
export type AgentEvent =
  | { type: "session_ready"; conversationId: string; sessionId: string; agentName: string | null }
  | {
      type: "tool_call";
      conversationId: string;
      messageId: string;
      toolCallId: string;
      title: string;
      status: string;
      kind: string | null;
    }
  | {
      type: "tool_result";
      conversationId: string;
      messageId: string;
      toolCallId: string;
      status: string;
      content: string | null;
    }
  | {
      type: "plan_update";
      conversationId: string;
      messageId: string;
      entries: Array<{ content: string; status: string }>;
    }
  | { type: "turn_completed"; conversationId: string; messageId: string; stopReason: string }
  | {
      type: "turn_failed";
      conversationId: string;
      messageId: string;
      errorCode: string;
      message: string;
    }
  | {
      type: "title_updated";
      conversationId: string;
      title: string;
      titleSource: AgentTitleSource;
    }
  | { type: "session_closed"; conversationId: string; reason: string }
  | { type: "approval_requested"; conversationId: string; request: ApprovalRequest }
  | {
      type: "approval_resolved";
      conversationId: string;
      approvalId: string;
      status: ApprovalStatus;
    };

export interface AgentStreamBatch {
  conversationId: string;
  messageId: string | null;
  parts: AgentStreamPart[];
  events: AgentEvent[];
}

/** Tauri 事件名，与 `domain/agent/event.rs` 的常量一致。 */
export const AGENT_STREAM_EVENT = "agent-stream";

export async function listAgentConversations(): Promise<AgentConversationSummary[]> {
  return call("list_agent_conversations");
}

/** 新会话归属哪个 harness、用哪个模型；两个都留空表示交给后端挑。 */
export interface NewAgentConversation {
  providerId?: string | null;
  model?: string | null;
}

export function createAgentConversation(
  input: NewAgentConversation = {},
): Promise<AgentConversation> {
  return call("create_agent_conversation", {
    input: { providerId: input.providerId ?? null, model: input.model ?? null },
  });
}

export function getAgentMessages(conversationId: string, limit?: number): Promise<AgentMessage[]> {
  return call("get_agent_messages", { input: { conversationId, limit } });
}

/** 返回 assistant 消息本身；后续内容全部走 `agent-stream` 事件。 */
export function sendAgentMessage(conversationId: string, text: string): Promise<AgentMessage> {
  return call("send_agent_message", { input: { conversationId, text } });
}

export function cancelAgentTurn(conversationId: string): Promise<void> {
  return call("cancel_agent_turn", { input: { conversationId } });
}

/** 删会话：停进程、删消息、删沙箱目录。不可撤销。 */
export function deleteAgentConversation(conversationId: string): Promise<void> {
  return call("delete_agent_conversation", { input: { conversationId } });
}

/** 手动重命名会话：写入 manual 来源，自动标题总结不再覆盖它。 */
export function renameAgentConversation(
  conversationId: string,
  title: string,
): Promise<AgentConversationSummary> {
  return call("rename_agent_conversation", { input: { conversationId, title } });
}

/** 手动重新生成标题；失败或正在生成时返回 null，调用方保留原标题。 */
export function regenerateAgentConversationTitle(
  conversationId: string,
): Promise<AgentConversationSummary | null> {
  return call("regenerate_agent_conversation_title", { input: { conversationId } });
}

/** 对话偏好：设置页选定的 harness（`null` 为自动）与新对话记忆的模型。 */
export interface AgentPreferences {
  selectedProviderId: string | null;
  lastModel: string | null;
}

export function getAgentPreferences(): Promise<AgentPreferences> {
  return call("get_agent_preferences");
}

/** 设置页选择当前 harness；传 `null` 恢复自动挑选。 */
export function setAgentProvider(providerId: string | null): Promise<AgentPreferences> {
  return call("set_agent_provider", { input: { providerId } });
}

/** 记住新对话选中的模型。 */
export function setAgentLastModel(model: string): Promise<AgentPreferences> {
  return call("set_agent_last_model", { input: { model } });
}

/**
 * 切换会话模型：生成中会被后端拒绝。下一次发送时按新模型重建 harness 进程，
 * 并沿用既有的最近几轮重放机制。
 */
export function setAgentConversationModel(
  conversationId: string,
  model: string,
): Promise<AgentConversation> {
  return call("set_agent_conversation_model", { input: { conversationId, model } });
}

/** 探测 harness：能起进程并握手成功才算 `ok`。 */
export function probeAgentProviders(): Promise<AgentProvider[]> {
  return call("probe_agent_providers");
}

export function listAgentProviders(): Promise<AgentProvider[]> {
  return call("list_agent_providers");
}

/**
 * 网关探测结论。判定顺序是 F3 冻结物：`service` → `features` 含 `chat` → `/v1/models` 是否 401。
 * 所以 `absent`（没人监听）与 `too_old`（是 Router 但版本旧）必须分开，不能合并成「不可用」。
 */
export type AgentRouterMode = "absent" | "ready" | "too_old" | "token_required" | "foreign";

export interface AgentRouterStatus {
  mode: AgentRouterMode;
  port: number;
  version: string | null;
  instanceId: string | null;
  pid: number | null;
  /** 客户端可见的模型名，模型选择器直接用这个列表。 */
  models: string[];
  /** 给用户看的一句话：为什么是这个结论。 */
  detail: string | null;
}

/** 这个实例是谁的：Desk 拉起的、端口上本来就有的、还是没有。 */
export type AgentGatewaySource = "managed" | "attached" | "none";

export interface AgentProviderHealth {
  id: string;
  wireApi: string;
  /** `closed` / `open` / `half_open` */
  breaker: string;
  inflight: number;
  queueDepth: number;
  lastError: string | null;
}

export interface AgentGatewayReport {
  status: AgentRouterStatus;
  source: AgentGatewaySource;
  providers: AgentProviderHealth[];
  /** 退到了非 8787 端口：Codex Desktop 需要改配置才能共用。 */
  desktopNeedsConfig: boolean;
}

/** 只读探测：不拉起进程、不改配置。 */
export function getAgentRouterStatus(): Promise<AgentGatewayReport> {
  return call("get_agent_router_status");
}

/** 保证有一个可用网关：能用就附着，不能用且已配置就拉起。 */
export function ensureAgentGateway(): Promise<AgentGatewayReport> {
  return call("ensure_agent_gateway");
}

/** 停掉 Desk 自己拉起的网关；用户手动起的实例不受影响。 */
export function stopAgentGateway(): Promise<boolean> {
  return call("stop_agent_gateway");
}

// ---------------------------------------------------------------- 网关配置

/** 上游协议，对应 Router 的三条适配路径。 */
export type RouterWireApi = "responses" | "chat" | "messages";

/**
 * 一份 provider 配置。字段名与 `router.toml` 一致（snake_case）：
 * 它同时是文件形状与表单形状，多一层命名转换只会多一处漂移。
 */
export interface RouterProviderConfig {
  id: string;
  name?: string | null;
  base_url: string;
  wire_api: RouterWireApi;
  /** 只存变量名；密钥本身在 Credential Manager。 */
  api_key_env?: string | null;
  /** 客户端模型名 → 上游模型名。 */
  models: Record<string, string>;
  max_concurrency: number;
  max_queue: number;
  queue_timeout_ms: number;
  cooldown_ms: number;
  failure_threshold: number;
}

/** 严格优先级链：`chain` 的顺序就是尝试顺序。 */
export interface RouterRouteConfig {
  model: string;
  chain: string[];
}

export interface RouterServerConfig {
  listen: string;
  require_auth?: boolean;
  api_keys?: string[];
  shutdown_grace_ms?: number;
}

export interface RouterConfig {
  server: RouterServerConfig;
  providers: RouterProviderConfig[];
  routes: RouterRouteConfig[];
}

export interface RouterConfigView {
  path: string;
  exists: boolean;
  config: RouterConfig;
  /** 打开时的内容指纹；保存时带回，用来发现文件被外部改过。 */
  hash: string | null;
  /** 已经有密钥的 provider id。只报有/没有，不回传密钥。 */
  keyProviders: string[];
  /** 文件存在但不是合法 TOML：表单只读，保存会被拒绝。 */
  parseError: string | null;
}

export interface RouterSaveOutcome {
  saved: boolean;
  /** 文件在打开后被外部改过。现在只作提示：内容仍按表单覆盖。 */
  stale: boolean;
  path: string;
  hash: string | null;
  message: string;
}

export function getAgentRouterConfig(): Promise<RouterConfigView> {
  return call("get_agent_router_config");
}

/**
 * 局部保存一个 provider（新增或更新）。
 *
 * `originalId` 是表单打开时该 provider 的 id：空表示新增，改 id 时后端会同步改写
 * 路由链引用并把凭据搬到新 id。`key` 空表示不动，`clearKey` 与「没输入」区分开。
 */
export function saveRouterProvider(input: {
  provider: RouterProviderConfig;
  originalId?: string | null;
  key?: string;
  clearKey?: boolean;
  expectedHash?: string | null;
}): Promise<RouterSaveOutcome> {
  return call("save_router_provider", {
    input: {
      provider: input.provider,
      originalId: input.originalId ?? null,
      key: input.key ?? "",
      clearKey: input.clearKey ?? false,
      expectedHash: input.expectedHash ?? null,
    },
  });
}

/** 删除一个 provider；后端会从路由链里摘掉它的引用，链变空时拒绝。 */
export function deleteRouterProvider(input: {
  providerId: string;
  expectedHash?: string | null;
}): Promise<RouterSaveOutcome> {
  return call("delete_router_provider", {
    input: {
      providerId: input.providerId,
      expectedHash: input.expectedHash ?? null,
    },
  });
}

/** 整块保存路由链；只能引用已经落盘的 provider。 */
export function saveRouterRoutes(input: {
  routes: RouterRouteConfig[];
  expectedHash?: string | null;
}): Promise<RouterSaveOutcome> {
  return call("save_router_routes", {
    input: {
      routes: input.routes,
      expectedHash: input.expectedHash ?? null,
    },
  });
}

/**
 * 让运行中的网关重新读配置。保存成功后单独调用，与保存解耦：
 * 后端 8 秒封顶，超时也会返回一句话，不会让界面悬挂。
 */
export interface GatewayReloadOutcome {
  /** `false` = 当时没有可用的网关在读这份配置，界面可顺手 ensure 一次。 */
  reloaded: boolean;
  message: string;
}

export function reloadAgentGateway(): Promise<GatewayReloadOutcome> {
  return call("reload_agent_gateway");
}
