use std::sync::Arc;

use tauri::State;

use crate::{
    application::agent::{
        AgentRuntime, GatewayReport, GatewayRuntime, MESSAGE_WINDOW, ReloadOutcome,
        RouterConfigService, RouterConfigView, SaveOutcome,
    },
    domain::agent::{Conversation, ConversationSummary, Message, Provider},
};

use super::{
    dto::{
        AgentConversationInput, AgentMessagesInput, CreateAgentConversationInput,
        DeleteRouterProviderInput, GatewayReloadOutcome, RenameAgentConversationInput,
        RouterProviderKeyInput, SaveRouterConfigInput, SaveRouterProviderInput,
        SaveRouterRoutesInput, SendAgentMessageInput, parse_input,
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

/// 手动重命名会话：写入 `manual` 来源，自动标题总结不会覆盖它。
pub(super) fn rename_agent_conversation_in(
    runtime: &AgentRuntime,
    input: RenameAgentConversationInput,
) -> CommandResult<ConversationSummary> {
    let (conversation_id, title) = input.validate()?;
    runtime
        .rename_conversation(&conversation_id, &title)
        .map_err(Into::into)
}

/// 手动重新生成标题：允许覆盖手动标题；失败或正在生成时返回 `null`。
pub(super) async fn regenerate_agent_conversation_title_in(
    runtime: &AgentRuntime,
    input: AgentConversationInput,
) -> CommandResult<Option<ConversationSummary>> {
    let conversation_id = input.validate()?;
    runtime
        .regenerate_title(&conversation_id)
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
pub fn rename_agent_conversation(
    runtime: State<'_, Arc<AgentRuntime>>,
    input: Option<serde_json::Value>,
) -> CommandResult<ConversationSummary> {
    rename_agent_conversation_in(&runtime, parse_input(input)?)
}

#[tauri::command]
pub async fn regenerate_agent_conversation_title(
    runtime: State<'_, Arc<AgentRuntime>>,
    input: Option<serde_json::Value>,
) -> CommandResult<Option<ConversationSummary>> {
    let runtime = Arc::clone(runtime.inner());
    regenerate_agent_conversation_title_in(&runtime, parse_input(input)?).await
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

/// 保存网关配置：形状校验过了就落盘。
///
/// 不再起 `--check` 子进程，也不再在保存里等网关重载——那两步都可能无界等待，
/// 表现是「按钮一直转圈」。重载是独立命令，失败只提示，不影响「已保存」。
///
/// 形状校验不通过也返回 `Ok`（`saved == false` + 一句定位到字段的话）：
/// 那是用户改一改就能过的情况，不该被包成「命令失败」。
pub(super) fn save_agent_router_config_in(
    service: &RouterConfigService,
    input: SaveRouterConfigInput,
) -> CommandResult<SaveOutcome> {
    let (config, expected_hash) = input.validate()?;
    service
        .save(&config, expected_hash.as_deref())
        .map_err(CommandError::internal)
}

#[tauri::command]
pub fn save_agent_router_config(
    service: State<'_, Arc<RouterConfigService>>,
    input: Option<serde_json::Value>,
) -> CommandResult<SaveOutcome> {
    save_agent_router_config_in(&service, parse_input(input)?)
}

/// 让运行中的网关重新读配置。保存成功后由界面单独调用。
///
/// 整体 8 秒封顶（应用层自己还有 6 秒）：`/admin/reload` 失败会升级成「停掉自己
/// 拉起的实例再重启」，那一段最长 10 秒就绪等待。保存已经落盘，这里超时只影响提示。
#[tauri::command]
pub async fn reload_agent_gateway(
    gateway: State<'_, Arc<GatewayRuntime>>,
) -> CommandResult<GatewayReloadOutcome> {
    let gateway = Arc::clone(gateway.inner());
    let outcome =
        match tokio::time::timeout(std::time::Duration::from_secs(8), gateway.reload()).await {
            Ok(outcome) => outcome,
            Err(_) => ReloadOutcome {
                reloaded: false,
                message: "网关重载超时（8 秒）：配置已保存，下次启动会读取新配置".into(),
            },
        };
    Ok(GatewayReloadOutcome {
        reloaded: outcome.reloaded,
        message: outcome.message,
    })
}

/// 局部保存一个 provider（新增或更新），密钥随这一次保存一起落盘。
pub(super) fn save_router_provider_in(
    service: &RouterConfigService,
    input: SaveRouterProviderInput,
) -> CommandResult<SaveOutcome> {
    let input = input.validate()?;
    service
        .save_provider(
            &input.provider,
            input.original_id.as_deref(),
            &input.key,
            input.clear_key,
            input.expected_hash.as_deref(),
        )
        .map_err(CommandError::internal)
}

#[tauri::command]
pub fn save_router_provider(
    service: State<'_, Arc<RouterConfigService>>,
    input: Option<serde_json::Value>,
) -> CommandResult<SaveOutcome> {
    save_router_provider_in(&service, parse_input(input)?)
}

/// 删除一个 provider，并从路由链里摘掉它的引用。
pub(super) fn delete_router_provider_in(
    service: &RouterConfigService,
    input: DeleteRouterProviderInput,
) -> CommandResult<SaveOutcome> {
    let (provider_id, expected_hash) = input.validate()?;
    service
        .delete_provider(&provider_id, expected_hash.as_deref())
        .map_err(CommandError::internal)
}

#[tauri::command]
pub fn delete_router_provider(
    service: State<'_, Arc<RouterConfigService>>,
    input: Option<serde_json::Value>,
) -> CommandResult<SaveOutcome> {
    delete_router_provider_in(&service, parse_input(input)?)
}

/// 整块保存路由链。只能引用已经落盘的 provider。
pub(super) fn save_router_routes_in(
    service: &RouterConfigService,
    input: SaveRouterRoutesInput,
) -> CommandResult<SaveOutcome> {
    let (routes, expected_hash) = input.validate()?;
    service
        .save_routes(&routes, expected_hash.as_deref())
        .map_err(CommandError::internal)
}

#[tauri::command]
pub fn save_router_routes(
    service: State<'_, Arc<RouterConfigService>>,
    input: Option<serde_json::Value>,
) -> CommandResult<SaveOutcome> {
    save_router_routes_in(&service, parse_input(input)?)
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
