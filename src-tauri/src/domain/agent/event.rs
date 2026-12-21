use serde::{Deserialize, Serialize};

use super::conversation::TitleSource;
use crate::domain::approval::{ApprovalRequest, ApprovalStatus};

/// 归一化事件：各 harness 的差异在 ACP driver 里抹平，上层只认这一套。
///
/// 变体名序列化成 snake_case，与 `session/update` 的 `sessionUpdate` 取值对齐；
/// 字段统一 camelCase，前端可以直接消费，不必再做一次命名转换。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "type")]
pub enum AgentEvent {
    /// 握手与建会话都成功，会话可以收消息了。
    #[serde(rename_all = "camelCase")]
    SessionReady {
        conversation_id: String,
        session_id: String,
        agent_name: Option<String>,
    },
    /// 正文增量。合帧后才会发给前端，单个 delta 不单独成批。
    #[serde(rename_all = "camelCase")]
    TextDelta {
        conversation_id: String,
        message_id: String,
        text: String,
    },
    /// 思考过程增量，渲染时默认折叠。
    #[serde(rename_all = "camelCase")]
    ReasoningDelta {
        conversation_id: String,
        message_id: String,
        text: String,
    },
    /// 工具调用开始或状态变化；`kind` 是 harness 给的原始分类，可能为空。
    #[serde(rename_all = "camelCase")]
    ToolCall {
        conversation_id: String,
        message_id: String,
        tool_call_id: String,
        title: String,
        status: String,
        kind: Option<String>,
    },
    /// 工具返回。`content` 可能为空（harness 只给状态不给正文）。
    #[serde(rename_all = "camelCase")]
    ToolResult {
        conversation_id: String,
        message_id: String,
        tool_call_id: String,
        status: String,
        content: Option<String>,
    },
    /// 清单式进度；数量少、带语义，不参与合帧。
    #[serde(rename_all = "camelCase")]
    PlanUpdate {
        conversation_id: String,
        message_id: String,
        entries: Vec<PlanEntry>,
    },
    /// 一轮正常结束，`stop_reason` 是 harness 原值（`end_turn` / `cancelled` …）。
    #[serde(rename_all = "camelCase")]
    TurnCompleted {
        conversation_id: String,
        message_id: String,
        stop_reason: String,
    },
    /// 一轮失败：JSON-RPC 错误或协议层判定失败。`error_code` 供前端选文案。
    #[serde(rename_all = "camelCase")]
    TurnFailed {
        conversation_id: String,
        message_id: String,
        error_code: String,
        message: String,
    },
    /// 会话标题已更新（模型总结或手动操作），前端据此更新侧栏与顶栏。
    #[serde(rename_all = "camelCase")]
    TitleUpdated {
        conversation_id: String,
        title: String,
        title_source: TitleSource,
    },
    /// 会话底层进程没了（崩溃或主动回收），前端据此停掉转圈。
    #[serde(rename_all = "camelCase")]
    SessionClosed {
        conversation_id: String,
        reason: String,
    },
    /// Agent 的写操作需要用户批准；前端据此展示审批条。
    #[serde(rename_all = "camelCase")]
    ApprovalRequested {
        conversation_id: String,
        request: ApprovalRequest,
    },
    /// 审批单到达终态（同意 / 拒绝 / 过期），前端据此收起审批条。
    #[serde(rename_all = "camelCase")]
    ApprovalResolved {
        conversation_id: String,
        approval_id: String,
        status: ApprovalStatus,
    },
}

impl AgentEvent {
    /// 是否参与 16ms 合帧。带语义的少量事件（工具、结束、失败）立即发。
    pub fn is_delta(&self) -> bool {
        matches!(self, Self::TextDelta { .. } | Self::ReasoningDelta { .. })
    }

    pub fn conversation_id(&self) -> &str {
        match self {
            Self::SessionReady {
                conversation_id, ..
            }
            | Self::TextDelta {
                conversation_id, ..
            }
            | Self::ReasoningDelta {
                conversation_id, ..
            }
            | Self::ToolCall {
                conversation_id, ..
            }
            | Self::ToolResult {
                conversation_id, ..
            }
            | Self::PlanUpdate {
                conversation_id, ..
            }
            | Self::TurnCompleted {
                conversation_id, ..
            }
            | Self::TurnFailed {
                conversation_id, ..
            }
            | Self::TitleUpdated {
                conversation_id, ..
            }
            | Self::SessionClosed {
                conversation_id, ..
            }
            | Self::ApprovalRequested {
                conversation_id, ..
            }
            | Self::ApprovalResolved {
                conversation_id, ..
            } => conversation_id,
        }
    }

    pub fn message_id(&self) -> Option<&str> {
        match self {
            Self::SessionReady { .. }
            | Self::SessionClosed { .. }
            | Self::TitleUpdated { .. }
            | Self::ApprovalRequested { .. }
            | Self::ApprovalResolved { .. } => None,
            Self::TextDelta { message_id, .. }
            | Self::ReasoningDelta { message_id, .. }
            | Self::ToolCall { message_id, .. }
            | Self::ToolResult { message_id, .. }
            | Self::PlanUpdate { message_id, .. }
            | Self::TurnCompleted { message_id, .. }
            | Self::TurnFailed { message_id, .. } => Some(message_id),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanEntry {
    pub content: String,
    /// `pending` / `in_progress` / `completed`，由 harness 给。
    pub status: String,
}

/// 合帧后发给前端的一批内容。
///
/// `parts` 是拼好的增量（同一 `(conversation, message, kind)` 合成一条），
/// `events` 是不参与合帧、按原顺序保留的语义事件。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StreamBatch {
    pub conversation_id: String,
    pub message_id: Option<String>,
    pub parts: Vec<StreamPart>,
    pub events: Vec<AgentEvent>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StreamPart {
    /// `text` / `reasoning`，对应 `AgentEvent::TextDelta` / `ReasoningDelta`。
    pub kind: String,
    pub text: String,
}

/// 前端订阅的 Tauri 事件名。单通道广播，前端按 `conversationId` 过滤。
pub const AGENT_STREAM_EVENT: &str = "agent-stream";
