//! Agent 领域模型：会话、消息、harness 描述符与归一化事件。
//!
//! 这一层不认识 ACP、不认识 Tauri：换 harness 时它不应该有任何改动，
//! 这也是 M1 的最终判据（M2 接 `opencode acp` 时前端与 domain/application 不动）。

mod conversation;
mod event;
mod message;
mod provider;
mod scope;

pub use conversation::{Conversation, ConversationSummary, NewConversation, TitleSource};
pub use event::{AGENT_STREAM_EVENT, AgentEvent, PlanEntry, StreamBatch, StreamPart};
pub use message::{Message, MessagePart, MessagePartKind, MessageRole, MessageStatus, NewMessage};
pub use provider::{
    HarnessKind, McpInjection, ProbeStatus, Provider, ProviderEndpoint, ProviderEnv, ProviderKind,
};
pub use scope::DataScopes;

/// `session/new` 注入给 `--mcp-stdio` 子进程的网关地址与一次性会话令牌。
///
/// 写工具只经回环网关回主进程；两个变量缺一时子进程退回只读模式。
pub const MCP_GATEWAY_URL_ENV: &str = "TOMATODESK_MCP_GATEWAY_URL";
pub const MCP_GATEWAY_TOKEN_ENV: &str = "TOMATODESK_MCP_TOKEN";
