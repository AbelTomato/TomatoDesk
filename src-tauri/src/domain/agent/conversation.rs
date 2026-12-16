use std::str::FromStr;

use serde::{Deserialize, Serialize};

/// 会话标题是谁写的。决定自动总结能不能覆盖它。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TitleSource {
    /// 首条用户消息截断出的占位标题，可被首轮总结覆盖。
    FirstMessage,
    /// 模型总结生成的标题，可被手动重新生成覆盖。
    Generated,
    /// 用户手动重命名；自动总结不会覆盖它。
    Manual,
}

impl TitleSource {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::FirstMessage => "first_message",
            Self::Generated => "generated",
            Self::Manual => "manual",
        }
    }
}

impl FromStr for TitleSource {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "first_message" => Ok(Self::FirstMessage),
            "generated" => Ok(Self::Generated),
            "manual" => Ok(Self::Manual),
            _ => Err(format!("unknown title source: {value}")),
        }
    }
}

/// 一个会话绑定 `(harness, 模型)`。换 harness 即新会话；换模型会重开会话并重放最近几轮。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Conversation {
    pub id: String,
    /// 弱关联 `agent_providers.id`，不建外键（与 `tasks.origin_id` 一致）。
    pub provider_id: String,
    pub model: String,
    /// harness 侧的会话 id；握手前为空，进程重启后失效。
    pub acp_session_id: Option<String>,
    pub title: String,
    pub title_source: TitleSource,
    pub last_message_at: Option<String>,
    pub created_at: String,
}

/// 左栏列表用的投影：不带 `acp_session_id`，那是实现细节。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConversationSummary {
    pub id: String,
    pub provider_id: String,
    pub model: String,
    pub title: String,
    pub title_source: TitleSource,
    pub last_message_at: Option<String>,
    pub created_at: String,
}

impl From<Conversation> for ConversationSummary {
    fn from(value: Conversation) -> Self {
        Self {
            id: value.id,
            provider_id: value.provider_id,
            model: value.model,
            title: value.title,
            title_source: value.title_source,
            last_message_at: value.last_message_at,
            created_at: value.created_at,
        }
    }
}

/// 新建会话的入参。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewConversation {
    pub provider_id: String,
    pub model: String,
    pub title: String,
}
