use std::sync::Arc;

use tauri::State;

use crate::{
    application::agent::{
        AgentRuntime, GatewayReport, GatewayRuntime, MESSAGE_WINDOW, RouterConfigService,
        RouterConfigView, SaveOutcome,
    },
    domain::agent::{Conversation, ConversationSummary, DataScopes, Message, Provider},
};

use super::{
    dto::{
        AgentConversationInput, AgentDataScopesInput, AgentEnabledInput, AgentMessagesInput,
        AgentProviderIdInput, CreateAgentConversationInput, RouterProviderKeyInput,
        SaveAgentProviderInput, SaveRouterConfigInput, SendAgentMessageInput, parse_input,
    },
    error::{CommandError, CommandResult},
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

/// 删会话：停进程、删消息、删沙箱目录。不可撤销，界面上必须先确认。
pub(super) async fn delete_agent_conversation_in(
    runtime: &AgentRuntime,
    input: AgentConversationInput,
) -> CommandResult<()> {
    let conversation_id = input.validate()?;
    runtime
        .delete_conversation(&conversation_id)
        .await
        .map_err(Into::into)
}

pub(super) async fn probe_agent_providers_in(
    runtime: &AgentRuntime,
) -> CommandResult<Vec<Provider>> {
    runtime.probe().await.map_err(Into::into)
}

/// 设置页的 harness 列表：只读描述符，不拉起进程。
pub(super) fn list_agent_providers_in(runtime: &AgentRuntime) -> CommandResult<Vec<Provider>> {
    runtime.providers().map_err(Into::into)
}

/// 新建或更新描述符。返回落库后的版本：`cwd`、探测状态与时间戳都由后端补。
pub(super) fn save_agent_provider_in(
    runtime: &AgentRuntime,
    input: SaveAgentProviderInput,
) -> CommandResult<Provider> {
    let provider = input.into_provider()?;
    runtime.save_provider(provider).map_err(Into::into)
}

/// 删描述符。被会话引用时会失败——那时只能禁用。
pub(super) fn delete_agent_provider_in(
    runtime: &AgentRuntime,
    input: AgentProviderIdInput,
) -> CommandResult<bool> {
    let id = input.validate()?;
    runtime.delete_provider(&id).map_err(Into::into)
}

pub(super) fn get_agent_data_scopes_in(runtime: &AgentRuntime) -> CommandResult<DataScopes> {
    runtime.data_scopes().map_err(Into::into)
}

pub(super) fn save_agent_data_scopes_in(
    runtime: &AgentRuntime,
    input: AgentDataScopesInput,
) -> CommandResult<DataScopes> {
    runtime
        .save_data_scopes(input.into_scopes())
        .map_err(Into::into)
}

/// 总开关的当前值。界面启动时读一次，不探测、不起进程。
pub(super) fn get_agent_enabled_in(runtime: &AgentRuntime) -> CommandResult<bool> {
    Ok(runtime.is_enabled())
}

/// 保存总开关。打开时后端会顺手补齐内置描述符，界面不用再点一次「探测」。
pub(super) fn save_agent_enabled_in(
    runtime: &AgentRuntime,
    input: AgentEnabledInput,
) -> CommandResult<bool> {
    runtime.set_enabled(input.enabled).map_err(Into::into)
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
pub async fn delete_agent_conversation(
    runtime: State<'_, Arc<AgentRuntime>>,
    input: Option<serde_json::Value>,
) -> CommandResult<()> {
    let runtime = Arc::clone(runtime.inner());
    delete_agent_conversation_in(&runtime, parse_input(input)?).await
}

#[tauri::command]
pub async fn probe_agent_providers(
    runtime: State<'_, Arc<AgentRuntime>>,
) -> CommandResult<Vec<Provider>> {
    let runtime = Arc::clone(runtime.inner());
    probe_agent_providers_in(&runtime).await
}

#[tauri::command]
pub fn list_agent_providers(runtime: State<'_, Arc<AgentRuntime>>) -> CommandResult<Vec<Provider>> {
    list_agent_providers_in(&runtime)
}

#[tauri::command]
pub fn save_agent_provider(
    runtime: State<'_, Arc<AgentRuntime>>,
    input: Option<serde_json::Value>,
) -> CommandResult<Provider> {
    save_agent_provider_in(&runtime, parse_input(input)?)
}

#[tauri::command]
pub fn delete_agent_provider(
    runtime: State<'_, Arc<AgentRuntime>>,
    input: Option<serde_json::Value>,
) -> CommandResult<bool> {
    delete_agent_provider_in(&runtime, parse_input(input)?)
}

#[tauri::command]
pub fn get_agent_data_scopes(runtime: State<'_, Arc<AgentRuntime>>) -> CommandResult<DataScopes> {
    get_agent_data_scopes_in(&runtime)
}

#[tauri::command]
pub fn save_agent_data_scopes(
    runtime: State<'_, Arc<AgentRuntime>>,
    input: Option<serde_json::Value>,
) -> CommandResult<DataScopes> {
    save_agent_data_scopes_in(&runtime, parse_input(input)?)
}

#[tauri::command]
pub fn get_agent_enabled(runtime: State<'_, Arc<AgentRuntime>>) -> CommandResult<bool> {
    get_agent_enabled_in(&runtime)
}

#[tauri::command]
pub fn save_agent_enabled(
    runtime: State<'_, Arc<AgentRuntime>>,
    input: Option<serde_json::Value>,
) -> CommandResult<bool> {
    save_agent_enabled_in(&runtime, parse_input(input)?)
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

/// 读网关配置：表单打开时调用。文件不存在也给一份可编辑的默认值。
pub(super) fn get_agent_router_config_in(
    service: &RouterConfigService,
) -> CommandResult<RouterConfigView> {
    service.view().map_err(CommandError::internal)
}

#[tauri::command]
pub fn get_agent_router_config(
    service: State<'_, Arc<RouterConfigService>>,
) -> CommandResult<RouterConfigView> {
    get_agent_router_config_in(&service)
}

/// 保存网关配置：`--check` 过了才落盘，然后让运行中的实例重载。
///
/// 校验失败也返回 `Ok`（`saved == false` + Router 原文）：那是用户改一改就能过的
/// 情况，不该被包成「命令失败」——界面需要把原话展示出来。
pub(super) async fn save_agent_router_config_in(
    service: &RouterConfigService,
    gateway: &GatewayRuntime,
    input: SaveRouterConfigInput,
) -> CommandResult<SaveOutcome> {
    let (config, expected_hash) = input.validate()?;
    let mut outcome = service
        .save(&config, expected_hash.as_deref())
        .await
        .map_err(CommandError::internal)?;
    if outcome.saved {
        outcome.reload = gateway.reload().await;
    }
    Ok(outcome)
}

#[tauri::command]
pub async fn save_agent_router_config(
    service: State<'_, Arc<RouterConfigService>>,
    gateway: State<'_, Arc<GatewayRuntime>>,
    input: Option<serde_json::Value>,
) -> CommandResult<SaveOutcome> {
    let service = Arc::clone(service.inner());
    let gateway = Arc::clone(gateway.inner());
    save_agent_router_config_in(&service, &gateway, parse_input(input)?).await
}

/// 存 / 迁移 / 删除 provider 密钥。返回「现在是否有密钥」，不回声任何内容。
pub(super) fn save_agent_router_key_in(
    service: &RouterConfigService,
    input: RouterProviderKeyInput,
) -> CommandResult<bool> {
    let (provider_id, previous_id, key, clear) = input.validate()?;
    service
        .save_key(&provider_id, &key, previous_id.as_deref(), clear)
        .map_err(CommandError::internal)
}

#[tauri::command]
pub fn save_agent_router_key(
    service: State<'_, Arc<RouterConfigService>>,
    input: Option<serde_json::Value>,
) -> CommandResult<bool> {
    save_agent_router_key_in(&service, parse_input(input)?)
}
