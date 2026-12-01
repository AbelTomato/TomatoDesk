use std::sync::Arc;

use tauri::State;

use crate::{
    application::agent::{AgentRuntime, GatewayReport, GatewayRuntime, MESSAGE_WINDOW},
    domain::agent::{Conversation, ConversationSummary, Message, Provider},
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
    let (provider_id, model) = input.validate()?;
    runtime
        .create_conversation(provider_id.as_deref(), model)
        .map_err(Into::into)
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

/// 只读探测网关：不拉起进程、不改配置。
pub(super) async fn get_agent_router_status_in(
    gateway: &GatewayRuntime,
) -> CommandResult<GatewayReport> {
    Ok(gateway.status().await)
}

#[tauri::command]
pub async fn get_agent_router_status(
    gateway: State<'_, Arc<GatewayRuntime>>,
) -> CommandResult<GatewayReport> {
    let gateway = Arc::clone(gateway.inner());
    get_agent_router_status_in(&gateway).await
}

/// 保证有一个可用的网关：能用就附着，不能用且已配置就拉起。
///
/// 这是「启动网关」按钮背后的动作，应用启动时也会静默跑一次。
pub(super) async fn ensure_agent_gateway_in(
    gateway: &GatewayRuntime,
) -> CommandResult<GatewayReport> {
    Ok(gateway.ensure().await)
}

#[tauri::command]
pub async fn ensure_agent_gateway(
    gateway: State<'_, Arc<GatewayRuntime>>,
) -> CommandResult<GatewayReport> {
    let gateway = Arc::clone(gateway.inner());
    ensure_agent_gateway_in(&gateway).await
}

/// 停掉 Desk 自己拉起的网关。用户手动起的实例不受影响。
#[tauri::command]
pub async fn stop_agent_gateway(gateway: State<'_, Arc<GatewayRuntime>>) -> CommandResult<bool> {
    let gateway = Arc::clone(gateway.inner());
    Ok(gateway.stop().await)
}
