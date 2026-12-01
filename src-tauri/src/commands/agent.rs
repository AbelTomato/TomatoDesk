use std::sync::Arc;

use tauri::State;

use crate::{
    application::agent::{AgentRuntime, MESSAGE_WINDOW},
    domain::agent::{Conversation, ConversationSummary, Message, Provider},
    infrastructure::{
        agent::router::{self, RouterStatus},
        secrets,
    },
};

use super::{
    dto::{
        AgentConversationInput, AgentMessagesInput, CreateAgentConversationInput,
        SendAgentMessageInput, parse_input,
    },
    error::CommandResult,
};

/// 左栏会话列表。M1 不做分页：会话数量以十计，一次取完更简单。
pub(super) fn list_agent_conversations_in(
    runtime: &AgentRuntime,
) -> CommandResult<Vec<ConversationSummary>> {
    runtime.list_conversations(50).map_err(Into::into)
}

pub(super) fn create_agent_conversation_in(
    runtime: &AgentRuntime,
    input: CreateAgentConversationInput,
) -> CommandResult<Conversation> {
    let model = input.validate()?;
    runtime.create_conversation(model).map_err(Into::into)
}

pub(super) fn get_agent_messages_in(
    runtime: &AgentRuntime,
    input: AgentMessagesInput,
) -> CommandResult<Vec<Message>> {
    let (conversation_id, limit) = input.validate()?;
    runtime
        .messages(&conversation_id, limit.unwrap_or(MESSAGE_WINDOW))
        .map_err(Into::into)
}

/// 发送只返回 assistant 消息本身；后续内容全部走 `agent-stream` 事件。
pub(super) async fn send_agent_message_in(
    runtime: &Arc<AgentRuntime>,
    input: SendAgentMessageInput,
) -> CommandResult<Message> {
    let (conversation_id, text) = input.validate()?;
    runtime
        .send(&conversation_id, text)
        .await
        .map_err(Into::into)
}

pub(super) async fn cancel_agent_turn_in(
    runtime: &AgentRuntime,
    input: AgentConversationInput,
) -> CommandResult<()> {
    let conversation_id = input.validate()?;
    runtime.cancel(&conversation_id).await.map_err(Into::into)
}

pub(super) async fn probe_agent_providers_in(
    runtime: &AgentRuntime,
) -> CommandResult<Vec<Provider>> {
    runtime.probe().await.map_err(Into::into)
}

#[tauri::command]
pub fn list_agent_conversations(
    runtime: State<'_, Arc<AgentRuntime>>,
) -> CommandResult<Vec<ConversationSummary>> {
    list_agent_conversations_in(&runtime)
}

#[tauri::command]
pub fn create_agent_conversation(
    runtime: State<'_, Arc<AgentRuntime>>,
    input: Option<serde_json::Value>,
) -> CommandResult<Conversation> {
    create_agent_conversation_in(&runtime, parse_input(input)?)
}

#[tauri::command]
pub fn get_agent_messages(
    runtime: State<'_, Arc<AgentRuntime>>,
    input: Option<serde_json::Value>,
) -> CommandResult<Vec<Message>> {
    get_agent_messages_in(&runtime, parse_input(input)?)
}

#[tauri::command]
pub async fn send_agent_message(
    runtime: State<'_, Arc<AgentRuntime>>,
    input: Option<serde_json::Value>,
) -> CommandResult<Message> {
    // 先把 Arc 摘出来：await 期间不该继续持有 State 借用。
    let runtime = Arc::clone(runtime.inner());
    send_agent_message_in(&runtime, parse_input(input)?).await
}

#[tauri::command]
pub async fn cancel_agent_turn(
    runtime: State<'_, Arc<AgentRuntime>>,
    input: Option<serde_json::Value>,
) -> CommandResult<()> {
    let runtime = Arc::clone(runtime.inner());
    cancel_agent_turn_in(&runtime, parse_input(input)?).await
}

#[tauri::command]
pub async fn probe_agent_providers(
    runtime: State<'_, Arc<AgentRuntime>>,
) -> CommandResult<Vec<Provider>> {
    let runtime = Arc::clone(runtime.inner());
    probe_agent_providers_in(&runtime).await
}

/// 网关端口：默认 8787（写死在 Codex Desktop 的 `config.toml` 里，不能随便换），
/// 开发与联调时用 `TOMATODESK_ROUTER_PORT` 覆盖，避免碰到 Desktop 正在用的实例。
fn router_port() -> u16 {
    std::env::var("TOMATODESK_ROUTER_PORT")
        .ok()
        .and_then(|value| value.trim().parse::<u16>().ok())
        .unwrap_or(router::DEFAULT_PORT)
}

/// 探测网关。只读：不拉起进程、不改配置。
///
/// 令牌读不出来（凭据存储异常）时不报错，降级成「没有令牌」——探测本身仍有价值，
/// 用户至少能看到网关是不是活着。
pub(super) async fn get_agent_router_status_in() -> CommandResult<RouterStatus> {
    let token = secrets::get_router_token().ok().flatten();
    Ok(router::probe(router_port(), token.as_deref()).await)
}

#[tauri::command]
pub async fn get_agent_router_status() -> CommandResult<RouterStatus> {
    get_agent_router_status_in().await
}
