use std::{fmt, str::FromStr};

use serde::{Deserialize, Serialize};

/// 审批单状态机：`pending → approved / rejected / expired`，终态不可再变。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalStatus {
    Pending,
    Approved,
    Rejected,
    Expired,
}

impl ApprovalStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Approved => "approved",
            Self::Rejected => "rejected",
            Self::Expired => "expired",
        }
    }

    pub fn is_pending(self) -> bool {
        matches!(self, Self::Pending)
    }
}

impl fmt::Display for ApprovalStatus {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

impl FromStr for ApprovalStatus {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "pending" => Ok(Self::Pending),
            "approved" => Ok(Self::Approved),
            "rejected" => Ok(Self::Rejected),
            "expired" => Ok(Self::Expired),
            other => Err(format!("unknown approval status: {other}")),
        }
    }
}

/// 审批来源。首版只有 MCP Tool 写状态；ACP 原生工具权限回调后续接入时加变体。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalSource {
    McpTool,
}

impl ApprovalSource {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::McpTool => "mcp_tool",
        }
    }
}

impl FromStr for ApprovalSource {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "mcp_tool" => Ok(Self::McpTool),
            other => Err(format!("unknown approval source: {other}")),
        }
    }
}

/// 副作用分级：只读 / 写入 / 高危。首版所有 Agent 写入都需审批，分级先记录、后用于放行策略。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SideEffect {
    Read,
    Write,
    High,
}

impl SideEffect {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::Write => "write",
            Self::High => "high",
        }
    }
}

impl FromStr for SideEffect {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "read" => Ok(Self::Read),
            "write" => Ok(Self::Write),
            "high" => Ok(Self::High),
            other => Err(format!("unknown side effect: {other}")),
        }
    }
}

/// 新建审批单的入参。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewApprovalRequest {
    pub conversation_id: String,
    pub session_id: Option<String>,
    pub source: ApprovalSource,
    pub tool_name: String,
    pub title: String,
    pub arguments_json: String,
    pub side_effect: SideEffect,
    /// 有效期（秒）；超时由审批中心置为 `expired`。
    pub ttl_secs: i64,
}

/// 审批单：既是待批队列项，也是决策留痕与审计记录。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApprovalRequest {
    pub id: String,
    pub conversation_id: String,
    pub session_id: Option<String>,
    pub source: ApprovalSource,
    pub tool_name: String,
    pub title: String,
    /// 工具入参原文（JSON），前端展示时再格式化。
    pub arguments_json: String,
    pub side_effect: SideEffect,
    pub status: ApprovalStatus,
    pub created_at: String,
    pub resolved_at: Option<String>,
    pub expires_at: String,
    /// 审批通过并执行后的结果摘要（JSON），拒绝/过期时为空。
    pub result_json: Option<String>,
}
