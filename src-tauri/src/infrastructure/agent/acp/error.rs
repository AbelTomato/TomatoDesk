use std::fmt;

/// ACP 交互里可能出的错。分类的目的只有一个：让上层能给出不同动作。
///
/// - `Spawn` / `Missing`：进程都没起来，让用户装 harness 或改路径。
/// - `Handshake`：起来了但握手不对，多半是版本或能力不兼容。
/// - `Protocol`：帧解析连续失败，会话已不可信，只能结束。
/// - `Timeout`：某一步没在预算内回来，可以重试。
/// - `Cancelled`：用户主动停的，不算错误，但要与正常结束区分。
/// - `Exited`：进程中途没了，标记为中断并允许重试。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AcpError {
    /// 可执行文件不存在或没有执行权限。
    Spawn(String),
    /// `initialize` / `session/new` 的响应不符合预期。
    Handshake(String),
    /// 帧无法解析、响应缺少必需字段、JSON-RPC 返回错误。
    Protocol(String),
    /// 阶段名，例如 `initialize` / `session/new`。
    Timeout(&'static str),
    Cancelled,
    /// 退出码；被信号杀掉时为 `None`。
    Exited(Option<i32>),
}

impl AcpError {
    /// 落到 `agent_messages.error_code` 的稳定标识，前端按它选文案。
    pub fn code(&self) -> &'static str {
        match self {
            Self::Spawn(_) => "spawn_failed",
            Self::Handshake(_) => "handshake_failed",
            Self::Protocol(_) => "protocol_error",
            Self::Timeout(_) => "timeout",
            Self::Cancelled => "cancelled",
            Self::Exited(_) => "harness_exited",
        }
    }

    /// 是否值得让用户重试。进程没装、协议崩了重试也没用。
    pub fn retryable(&self) -> bool {
        matches!(self, Self::Timeout(_) | Self::Exited(_))
    }
}

impl fmt::Display for AcpError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Spawn(message) => write!(formatter, "无法启动 harness：{message}"),
            Self::Handshake(message) => write!(formatter, "握手失败：{message}"),
            Self::Protocol(message) => write!(formatter, "协议错误：{message}"),
            Self::Timeout(stage) => write!(formatter, "等待 {stage} 超时"),
            Self::Cancelled => write!(formatter, "已取消"),
            Self::Exited(None) => write!(formatter, "harness 进程已退出"),
            Self::Exited(Some(code)) => write!(formatter, "harness 进程已退出（退出码 {code}）"),
        }
    }
}

impl std::error::Error for AcpError {}

pub type AcpResult<T> = Result<T, AcpError>;
