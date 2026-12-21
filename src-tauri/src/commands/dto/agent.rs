//! Agent 会话、模型与网关配置的输入 DTO。
//!
//! 从 `commands/dto.rs` 外提，避免单文件越过体量上限；校验规则与错误文案保持不变。

use super::*;

// ---------------------------------------------------------------- agent 输入

/// 单条消息上限：够贴一段长文，又不至于把一轮 prompt 撑爆。
const MAX_AGENT_MESSAGE_LENGTH: usize = 32_768;
const MAX_MODEL_LENGTH: usize = 128;
const MAX_PROVIDER_ID_LENGTH: usize = 64;
const MAX_BASE_URL_LENGTH: usize = 2_048;
const MAX_ROUTES: usize = 64;
/// 手动标题上限。比自动标题（24 字）宽松，允许用户写更完整的说明。
const MAX_AGENT_TITLE_LENGTH: usize = 80;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CreateAgentConversationInput {
    /// 留空表示交给后端挑一个可用的 harness。
    pub provider_id: Option<String>,
    /// 留空表示用描述符的默认模型。
    pub model: Option<String>,
}

impl CreateAgentConversationInput {
    pub(in crate::commands) fn validate(self) -> CommandResult<(Option<String>, Option<String>)> {
        Ok((
            optional_text("providerId", self.provider_id, MAX_PROVIDER_ID_LENGTH)?,
            optional_text("model", self.model, MAX_MODEL_LENGTH)?,
        ))
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SetAgentConversationModelInput {
    pub conversation_id: String,
    pub model: String,
}

impl SetAgentConversationModelInput {
    pub(in crate::commands) fn validate(self) -> CommandResult<(String, String)> {
        Ok((
            required_text("conversationId", self.conversation_id, MAX_ID_LENGTH)?,
            required_text("model", self.model, MAX_MODEL_LENGTH)?,
        ))
    }
}

/// 设置页「当前 Agent」单选入参：`providerId` 为 `null` 表示恢复自动挑选。
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SetAgentProviderInput {
    #[serde(default)]
    pub provider_id: Option<String>,
}

impl SetAgentProviderInput {
    pub(in crate::commands) fn validate(self) -> CommandResult<Option<String>> {
        optional_text("providerId", self.provider_id, MAX_PROVIDER_ID_LENGTH)
    }
}

/// 记忆模型入参：新对话选模型时写入全局偏好。
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SetAgentLastModelInput {
    pub model: String,
}

impl SetAgentLastModelInput {
    pub(in crate::commands) fn validate(self) -> CommandResult<String> {
        required_text("model", self.model, MAX_MODEL_LENGTH)
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SendAgentMessageInput {
    pub conversation_id: String,
    pub text: String,
}

impl SendAgentMessageInput {
    pub(in crate::commands) fn validate(self) -> CommandResult<(String, String)> {
        Ok((
            required_text("conversationId", self.conversation_id, MAX_ID_LENGTH)?,
            required_text("text", self.text, MAX_AGENT_MESSAGE_LENGTH)?,
        ))
    }
}

/// 单个 provider 的字段归一化与形状校验。
fn normalize_router_provider(
    provider: &mut ProviderSection,
    seen: &mut HashSet<String>,
) -> CommandResult<()> {
    provider.id = provider.id.trim().to_owned();
    if provider.id.is_empty() {
        return Err(CommandError::validation("provider id 不能为空"));
    }
    if provider.id.chars().count() > MAX_PROVIDER_ID_LENGTH {
        return Err(CommandError::validation(format!(
            "provider id 不能超过 {MAX_PROVIDER_ID_LENGTH} 个字符"
        )));
    }
    if !seen.insert(provider.id.clone()) {
        return Err(CommandError::validation(format!(
            "provider id 重复：{}",
            provider.id
        )));
    }
    provider.base_url = provider.base_url.trim().to_owned();
    if provider.base_url.chars().count() > MAX_BASE_URL_LENGTH {
        return Err(CommandError::validation(format!(
            "base_url 不能超过 {MAX_BASE_URL_LENGTH} 个字符"
        )));
    }
    // 保存不再走 `--check`，这里必须挡住「没有 scheme 的地址」：
    // 它会让 Router 启动即失败，而用户在表单里看不出任何异常。
    if !(provider.base_url.starts_with("http://") || provider.base_url.starts_with("https://")) {
        return Err(CommandError::validation(format!(
            "provider「{}」的上游地址必须以 http:// 或 https:// 开头",
            provider.id
        )));
    }
    if let Some(name) = provider.name.as_mut() {
        *name = name.trim().to_owned();
        if name.is_empty() {
            provider.name = None;
        }
    }
    Ok(())
}

/// 路由链的字段归一化与形状校验。
fn normalize_router_routes(routes: &mut [RouteSection]) -> CommandResult<()> {
    if routes.len() > MAX_ROUTES {
        return Err(CommandError::validation(format!(
            "路由链最多 {MAX_ROUTES} 条"
        )));
    }
    for route in routes {
        route.model = route.model.trim().to_owned();
        if route.model.is_empty() {
            return Err(CommandError::validation("路由的模型名不能为空"));
        }
        route.chain = route
            .chain
            .iter()
            .map(|id| id.trim().to_owned())
            .filter(|id| !id.is_empty())
            .collect();
        if route.chain.is_empty() {
            return Err(CommandError::validation(format!(
                "模型 {} 的路由链不能为空",
                route.model
            )));
        }
    }
    Ok(())
}

/// 局部保存一个 provider 的输入。`provider` 字段名与 `router.toml` 一致。
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SaveRouterProviderInput {
    pub provider: ProviderSection,
    /// 表单打开时该 provider 的 id；空表示新增。
    #[serde(default)]
    pub original_id: Option<String>,
    /// 这次新输入的密钥；空表示不动。
    #[serde(default)]
    pub key: String,
    /// 为真表示删除已有密钥，与「没输入」区分开。
    #[serde(default)]
    pub clear_key: bool,
    #[serde(default)]
    pub expected_hash: Option<String>,
}

/// 校验并归一化后的 provider 局部保存参数。
#[derive(Debug)]
pub(in crate::commands) struct ValidatedProviderSave {
    pub(in crate::commands) provider: ProviderSection,
    pub(in crate::commands) original_id: Option<String>,
    pub(in crate::commands) key: String,
    pub(in crate::commands) clear_key: bool,
    pub(in crate::commands) expected_hash: Option<String>,
}

impl SaveRouterProviderInput {
    pub(in crate::commands) fn validate(self) -> CommandResult<ValidatedProviderSave> {
        let mut provider = self.provider;
        let mut seen = HashSet::new();
        normalize_router_provider(&mut provider, &mut seen)?;
        Ok(ValidatedProviderSave {
            provider,
            original_id: optional_text("originalId", self.original_id, MAX_PROVIDER_ID_LENGTH)?,
            key: optional_text("key", Some(self.key), MAX_AGENT_MESSAGE_LENGTH)?
                .unwrap_or_default(),
            clear_key: self.clear_key,
            expected_hash: self.expected_hash,
        })
    }
}

/// 删除一个 provider 的输入。
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DeleteRouterProviderInput {
    pub provider_id: String,
    #[serde(default)]
    pub expected_hash: Option<String>,
}

impl DeleteRouterProviderInput {
    pub(in crate::commands) fn validate(self) -> CommandResult<(String, Option<String>)> {
        Ok((
            required_text("providerId", self.provider_id, MAX_PROVIDER_ID_LENGTH)?,
            self.expected_hash,
        ))
    }
}

/// 整块保存路由链的输入。
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SaveRouterRoutesInput {
    pub routes: Vec<RouteSection>,
    #[serde(default)]
    pub expected_hash: Option<String>,
}

impl SaveRouterRoutesInput {
    pub(in crate::commands) fn validate(
        mut self,
    ) -> CommandResult<(Vec<RouteSection>, Option<String>)> {
        normalize_router_routes(&mut self.routes)?;
        Ok((self.routes, self.expected_hash))
    }
}

/// 网关重载的结果。
///
/// `reloaded == false` 表示当时没有可用实例（配置已保存，但还没有网关读它）；
/// 界面据此决定要不要顺手 `ensure` 一次。重载失败也算 `false`，原因在 `message`。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GatewayReloadOutcome {
    pub reloaded: bool,
    pub message: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AgentMessagesInput {
    pub conversation_id: String,
    /// 不传就取默认窗口（最近 80 条）。
    pub limit: Option<u32>,
}

impl AgentMessagesInput {
    pub(in crate::commands) fn validate(self) -> CommandResult<(String, Option<u32>)> {
        let conversation_id = required_text("conversationId", self.conversation_id, MAX_ID_LENGTH)?;
        // 上限在这里收口，缺省值由命令层给（默认只取最近 80 条）。
        let limit = self.limit.map(|limit| limit.clamp(1, MAX_PAGE_SIZE));
        Ok((conversation_id, limit))
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AgentConversationInput {
    pub conversation_id: String,
}

impl AgentConversationInput {
    pub(in crate::commands) fn validate(self) -> CommandResult<String> {
        required_text("conversationId", self.conversation_id, MAX_ID_LENGTH)
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RenameAgentConversationInput {
    pub conversation_id: String,
    pub title: String,
}

impl RenameAgentConversationInput {
    pub(in crate::commands) fn validate(self) -> CommandResult<(String, String)> {
        Ok((
            required_text("conversationId", self.conversation_id, MAX_ID_LENGTH)?,
            required_text("title", self.title, MAX_AGENT_TITLE_LENGTH)?,
        ))
    }
}
