use serde::{Deserialize, Serialize};
use std::str::FromStr;

/// harness 描述符的传输族。v1.0.0 只实现 `acp`；`cli_stdout` 留作降级兜底。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderKind {
    Acp,
    CliStdout,
}

impl ProviderKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Acp => "acp",
            Self::CliStdout => "cli_stdout",
        }
    }
}

impl FromStr for ProviderKind {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "acp" => Ok(Self::Acp),
            "cli_stdout" => Ok(Self::CliStdout),
            _ => Err(format!("unknown provider kind: {value}")),
        }
    }
}

/// harness 需要的网关入口。Desk 不碰上游协议，这里只是「告诉 Router 用哪条入口」。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderEndpoint {
    Responses,
    Chat,
}

impl ProviderEndpoint {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Responses => "responses",
            Self::Chat => "chat",
        }
    }
}

impl FromStr for ProviderEndpoint {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "responses" => Ok(Self::Responses),
            "chat" => Ok(Self::Chat),
            _ => Err(format!("unknown provider endpoint: {value}")),
        }
    }
}

/// MCP 注入方式：`acp` 走 `session/new`，`config` 写进 harness 自己的配置。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum McpInjection {
    Acp,
    Config,
}

impl McpInjection {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Acp => "acp",
            Self::Config => "config",
        }
    }
}

impl FromStr for McpInjection {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "acp" => Ok(Self::Acp),
            "config" => Ok(Self::Config),
            _ => Err(format!("unknown mcp injection: {value}")),
        }
    }
}

/// 探测结果。`Missing` 与 `Failed` 必须区分：前者是「没装」，后者是「装了但起不来」，
/// 两者给用户的动作完全不同。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProbeStatus {
    Unknown,
    Ok,
    Missing,
    Failed,
}

impl ProbeStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Unknown => "unknown",
            Self::Ok => "ok",
            Self::Missing => "missing",
            Self::Failed => "failed",
        }
    }
}

impl FromStr for ProbeStatus {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "unknown" => Ok(Self::Unknown),
            "ok" => Ok(Self::Ok),
            "missing" => Ok(Self::Missing),
            "failed" => Ok(Self::Failed),
            _ => Err(format!("unknown probe status: {value}")),
        }
    }
}

/// 一个 harness = 一份描述符，不含任何密钥。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Provider {
    pub id: String,
    pub kind: ProviderKind,
    pub label: String,
    pub command: String,
    /// 以 JSON 数组存库：参数形态随 harness 变化，不值得为它建列。
    pub args: Vec<String>,
    /// 空沙箱目录；绝不指向仓库。
    pub cwd: String,
    pub endpoint: ProviderEndpoint,
    pub mcp_injection: McpInjection,
    pub readonly: bool,
    pub enabled: bool,
    pub probe_status: ProbeStatus,
    pub last_error: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}
