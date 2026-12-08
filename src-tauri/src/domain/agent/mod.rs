//! Agent 领域模型：会话、消息、harness 描述符与归一化事件。
//!
//! 这一层不认识 ACP、不认识 Tauri：换 harness 时它不应该有任何改动，
//! 这也是 M1 的最终判据（M2 接 `opencode acp` 时前端与 domain/application 不动）。

mod conversation;
mod enabled;
mod event;
mod message;
mod provider;
mod scope;

pub use conversation::{Conversation, ConversationSummary, NewConversation};
pub use enabled::{AGENT_ENABLED_KEY, AgentToggle, enabled_from_setting, setting_value};
pub use event::{AGENT_STREAM_EVENT, AgentEvent, PlanEntry, StreamBatch, StreamPart};
pub use message::{Message, MessagePart, MessagePartKind, MessageRole, MessageStatus, NewMessage};
pub use provider::{
    HarnessKind, McpInjection, ProbeStatus, Provider, ProviderEndpoint, ProviderEnv, ProviderKind,
};
pub use scope::{DATA_SCOPES_KEY, DataScopes};
