use serde::{Deserialize, Serialize};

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
