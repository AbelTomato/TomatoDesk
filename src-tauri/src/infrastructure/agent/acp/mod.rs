//! ACP client：Desk 只实现 ACP 的一个子集（`initialize` / `session/new` /
//! `session/prompt` / `session/cancel` / `session/update`）。
//!
//! 这一层的出口是「归一化事件」，不是 ACP 原始类型——换 harness 时上层不动。

mod client;
mod error;
mod frame;
mod process;
mod protocol;

use std::{path::PathBuf, time::Duration};

use serde_json::{Value, json};

pub use client::AcpClient;
pub use error::{AcpError, AcpResult};
pub use process::{AcpProcess, SpawnedAgent, resolve_program, spawn};
pub use protocol::{
    AgentInfo, InitializeResult, NewSessionResult, PlanEntryWire, PromptResult, SessionUpdate,
    SessionUpdateParams,
};

use protocol::{
    InitializeParams, METHOD_INITIALIZE, METHOD_SESSION_CANCEL, METHOD_SESSION_NEW,
    METHOD_SESSION_PROMPT, NewSessionParams, PROTOCOL_VERSION, PromptParams, TextContentBlock,
};

/// 握手预算。超时即判「后端无响应」，让用户重试或换 harness。
pub const INITIALIZE_TIMEOUT: Duration = Duration::from_secs(10);
/// 建会话预算。慢多半是 harness 在连 MCP。
pub const NEW_SESSION_TIMEOUT: Duration = Duration::from_secs(30);
/// 取消后等收尾的时间。
///
/// 计划写的是 2 秒，契约（`agent-acp-contract.md` §5、§9）承诺给 harness 3 秒；
/// 取契约值，避免对端按 3 秒实现却被提前杀掉。
pub const CANCEL_GRACE: Duration = Duration::from_secs(3);

/// 握手：声明只读能力，校验协议版本。
pub async fn initialize(
    client: &AcpClient,
    client_version: &'static str,
) -> AcpResult<InitializeResult> {
    let params = serde_json::to_value(InitializeParams::new(client_version))
        .map_err(|error| AcpError::Protocol(format!("initialize 参数序列化失败：{error}")))?;
    let result = client
        .request(
            METHOD_INITIALIZE,
            params,
            Some(INITIALIZE_TIMEOUT),
            "initialize",
        )
        .await?;
    let result: InitializeResult = serde_json::from_value(result)
        .map_err(|error| AcpError::Handshake(format!("initialize 响应不符合 schema：{error}")))?;

    match result.protocol_version {
        Some(version) if version == PROTOCOL_VERSION => Ok(result),
        Some(version) => Err(AcpError::Handshake(format!(
            "harness 只支持 ACP v{version}，Desk 需要 v{PROTOCOL_VERSION}"
        ))),
        None => Err(AcpError::Handshake(
            "initialize 响应缺少 protocolVersion".into(),
        )),
    }
}

/// 建会话。`mcp_servers` 在 M1 恒为空，M2 注入数据面。
///
/// `system_prompt` 只在 harness 声明 `sessionCapabilities.systemPrompt` 时给出：
/// ACP v1 不允许客户端发送未声明的字段。
pub async fn new_session(
    client: &AcpClient,
    cwd: &str,
    mcp_servers: Vec<Value>,
    system_prompt: Option<Value>,
) -> AcpResult<String> {
    let params = serde_json::to_value(NewSessionParams {
        cwd: cwd.to_owned(),
        mcp_servers,
        system_prompt,
    })
    .map_err(|error| AcpError::Protocol(format!("session/new 参数序列化失败：{error}")))?;
    let result = client
        .request(
            METHOD_SESSION_NEW,
            params,
            Some(NEW_SESSION_TIMEOUT),
            "session/new",
        )
        .await?;
    let result: NewSessionResult = serde_json::from_value(result)
        .map_err(|error| AcpError::Handshake(format!("session/new 响应不符合 schema：{error}")))?;
    result
        .session_id
        .filter(|id| !id.is_empty())
        .ok_or_else(|| AcpError::Handshake("session/new 未返回 sessionId".into()))
}

/// 发一轮对话。不设超时：什么时候结束由用户取消或进程退出决定。
pub async fn prompt(client: &AcpClient, session_id: &str, text: String) -> AcpResult<String> {
    let params = serde_json::to_value(PromptParams {
        session_id: session_id.to_owned(),
        prompt: vec![TextContentBlock::new(text)],
    })
    .map_err(|error| AcpError::Protocol(format!("session/prompt 参数序列化失败：{error}")))?;
    let result = client
        .request(METHOD_SESSION_PROMPT, params, None, "session/prompt")
        .await?;
    let result: PromptResult = serde_json::from_value(result).map_err(|error| {
        AcpError::Protocol(format!("session/prompt 响应不符合 schema：{error}"))
    })?;
    Ok(result.stop_reason.unwrap_or_else(|| "end_turn".to_owned()))
}

/// 取消：通知，无响应。harness 必须以 `stopReason: "cancelled"` 收尾。
pub fn cancel(client: &AcpClient, session_id: &str) -> AcpResult<()> {
    client.notify(METHOD_SESSION_CANCEL, json!({ "sessionId": session_id }))
}

/// M1 的假 harness 位置：优先环境变量，其次当前可执行文件旁边的同名文件。
///
/// 调试构建下 `cargo build --features fixtures` 会把 `fake-acp-agent.exe` 放在同一目录，
/// 因此 `tauri dev` 不需要额外配置路径。
pub fn resolve_fixture_agent() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("TOMATODESK_FAKE_ACP") {
        let path = PathBuf::from(path);
        return path.exists().then_some(path);
    }
    let name = if cfg!(windows) {
        "fake-acp-agent.exe"
    } else {
        "fake-acp-agent"
    };
    let candidate = std::env::current_exe().ok()?.parent()?.join(name);
    candidate.exists().then_some(candidate)
}

/// 取可执行文件所在目录作为「空沙箱」的默认位置——真正的沙箱目录由调用方给出，
/// 这里只保证命令能起来时不至于把 cwd 落到仓库里。
pub fn sandbox_dir(base: &std::path::Path) -> PathBuf {
    base.join("agent-sandbox")
}
