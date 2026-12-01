use serde::{Deserialize, Serialize};
use std::str::FromStr;

/// 消息角色。v1.0.0 只有这两种，工具结果走 `agent_message_parts`。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MessageRole {
    User,
    Assistant,
}

impl MessageRole {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::User => "user",
            Self::Assistant => "assistant",
        }
    }
}

impl FromStr for MessageRole {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "user" => Ok(Self::User),
            "assistant" => Ok(Self::Assistant),
            _ => Err(format!("unknown message role: {value}")),
        }
    }
}

/// 消息状态。
///
/// `Streaming` 只在生成过程中存在；应用被杀会留下它，启动时统一改成
/// `Interrupted`，否则界面上会出现永远转圈的消息。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MessageStatus {
    Streaming,
    Complete,
    Interrupted,
    Failed,
}

impl MessageStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Streaming => "streaming",
            Self::Complete => "complete",
            Self::Interrupted => "interrupted",
            Self::Failed => "failed",
        }
    }
}

impl FromStr for MessageStatus {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "streaming" => Ok(Self::Streaming),
            "complete" => Ok(Self::Complete),
            "interrupted" => Ok(Self::Interrupted),
            "failed" => Ok(Self::Failed),
            _ => Err(format!("unknown message status: {value}")),
        }
    }
}

/// 消息分片的种类。正文与思考分片是增量拼接的，工具类分片按序号追加。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MessagePartKind {
    Text,
    Reasoning,
    ToolCall,
    ToolResult,
    Notice,
}

impl MessagePartKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Text => "text",
            Self::Reasoning => "reasoning",
            Self::ToolCall => "tool_call",
            Self::ToolResult => "tool_result",
            Self::Notice => "notice",
        }
    }
}

impl FromStr for MessagePartKind {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "text" => Ok(Self::Text),
            "reasoning" => Ok(Self::Reasoning),
            "tool_call" => Ok(Self::ToolCall),
            "tool_result" => Ok(Self::ToolResult),
            "notice" => Ok(Self::Notice),
            _ => Err(format!("unknown message part kind: {value}")),
        }
    }
}

/// 一条消息。`content` 是正文全文，供列表与搜索使用；分片留档在 `parts` 里。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Message {
    pub id: String,
    pub conversation_id: String,
    /// 会话内递增序号，用于稳定排序（时间戳精度不够区分同一毫秒内的两条）。
    pub seq: i64,
    pub role: MessageRole,
    pub content: String,
    pub status: MessageStatus,
    /// harness 给的原始结束原因，例如 `end_turn` / `cancelled`。
    pub stop_reason: Option<String>,
    /// 失败分类，前端据此选文案；成功时为空。
    pub error_code: Option<String>,
    pub created_at: String,
    pub parts: Vec<MessagePart>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MessagePart {
    pub id: String,
    pub message_id: String,
    pub ordinal: i64,
    pub kind: MessagePartKind,
    /// 原文 JSON：工具调用与结果结构随 harness 变化，不做强类型投影。
    pub payload_json: String,
}

/// 新建一条消息的入参；`seq` 由仓储在同一事务里取 `MAX(seq) + 1`。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewMessage {
    pub conversation_id: String,
    pub role: MessageRole,
    pub content: String,
    pub status: MessageStatus,
}
