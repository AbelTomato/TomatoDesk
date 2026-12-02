//! ACP v1 的线上类型。字段以官方 schema 为准，这里只实现 Desk 用到的子集。
//!
//! 所有「harness 可能不给」的字段都做成 `Option` 或 `default`：一条消息少个 `title`
//! 不该让整个会话失败，能渲染多少渲染多少。

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// Desk 只支持 ACP v1。
pub const PROTOCOL_VERSION: u32 = 1;

/// 单帧上限：契约允许 harness 发到 8MB，超过直接判协议错误。
pub const MAX_FRAME_BYTES: usize = 8 * 1024 * 1024;

pub const METHOD_INITIALIZE: &str = "initialize";
pub const METHOD_SESSION_NEW: &str = "session/new";
pub const METHOD_SESSION_PROMPT: &str = "session/prompt";
pub const METHOD_SESSION_CANCEL: &str = "session/cancel";
pub const METHOD_SESSION_UPDATE: &str = "session/update";
/// harness 反过来问 Desk「这个调用能批吗」。Desk 是客户端，所以要由它回。
pub const METHOD_SESSION_REQUEST_PERMISSION: &str = "session/request_permission";

#[derive(Debug, Clone, Serialize)]
pub struct JsonRpcRequest<'a> {
    pub jsonrpc: &'static str,
    pub id: u64,
    pub method: &'a str,
    pub params: Value,
}

impl<'a> JsonRpcRequest<'a> {
    pub fn new(id: u64, method: &'a str, params: Value) -> Self {
        Self {
            jsonrpc: "2.0",
            id,
            method,
            params,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct JsonRpcNotification<'a> {
    pub jsonrpc: &'static str,
    pub method: &'a str,
    pub params: Value,
}

impl<'a> JsonRpcNotification<'a> {
    pub fn new(method: &'a str, params: Value) -> Self {
        Self {
            jsonrpc: "2.0",
            method,
            params,
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct JsonRpcError {
    pub code: i64,
    #[serde(default)]
    pub message: String,
    /// 对端放的细节：schema 校验的 `errors`、业务 `code`。丢掉它只剩「Invalid params」，
    /// 用户和日志都无从下手。
    #[serde(default)]
    pub data: Option<Value>,
}

impl JsonRpcError {
    pub fn describe(&self) -> String {
        let base = if self.message.is_empty() {
            format!("JSON-RPC error {}", self.code)
        } else {
            format!("{}（{}）", self.message, self.code)
        };
        match self.detail() {
            Some(detail) => format!("{base}：{detail}"),
            None => base,
        }
    }

    /// 从 `data` 里挑一句最能定位问题的：业务 code 优先，其次第一条 schema 错误。
    fn detail(&self) -> Option<String> {
        let data = self.data.as_ref()?;
        if let Some(code) = data.pointer("/code").and_then(Value::as_str) {
            return Some(code.to_owned());
        }
        let error = data.pointer("/errors/0")?;
        let path = error
            .get("loc")
            .and_then(Value::as_array)
            .map(|parts| {
                parts
                    .iter()
                    .map(|part| match part {
                        Value::String(text) => text.clone(),
                        other => other.to_string(),
                    })
                    .collect::<Vec<_>>()
                    .join(".")
            })
            .filter(|path| !path.is_empty());
        let message = error.get("msg").and_then(Value::as_str);
        match (path, message) {
            (Some(path), Some(message)) => Some(format!("{path} — {message}")),
            (None, Some(message)) => Some(message.to_owned()),
            (Some(path), None) => Some(path),
            (None, None) => None,
        }
    }
}

/// 一条入站帧。响应与通知共用结构，靠字段区分：
/// 有 `method` 是 harness 发来的请求或通知，有 `id` 且带 `result`/`error` 是响应。
#[derive(Debug, Clone, Deserialize)]
pub struct IncomingFrame {
    #[serde(default)]
    pub id: Option<Value>,
    #[serde(default)]
    pub method: Option<String>,
    #[serde(default)]
    pub params: Option<Value>,
    #[serde(default)]
    pub result: Option<Value>,
    #[serde(default)]
    pub error: Option<JsonRpcError>,
}

impl IncomingFrame {
    pub fn is_response(&self) -> bool {
        self.method.is_none() && self.id.is_some()
    }

    /// 响应的 id 可能是数字也可能是字符串，统一取出数字形态。
    pub fn numeric_id(&self) -> Option<u64> {
        self.id.as_ref().and_then(|id| match id {
            Value::Number(number) => number.as_u64(),
            Value::String(text) => text.parse().ok(),
            _ => None,
        })
    }
}

// ---------------------------------------------------------------- initialize

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ClientInfo {
    pub name: &'static str,
    pub version: &'static str,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FsCapabilities {
    /// 一律不授予：工作站数据只走 MCP，读文件能力会绕开白名单。
    pub read_text_file: bool,
    pub write_text_file: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ClientCapabilities {
    pub fs: FsCapabilities,
    pub terminal: bool,
    /// 支持 plan 更新渲染；空对象即「支持」。
    pub plan: Value,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InitializeParams {
    pub protocol_version: u32,
    pub client_capabilities: ClientCapabilities,
    pub client_info: ClientInfo,
}

impl InitializeParams {
    pub fn new(version: &'static str) -> Self {
        Self {
            protocol_version: PROTOCOL_VERSION,
            client_capabilities: ClientCapabilities {
                fs: FsCapabilities {
                    read_text_file: false,
                    write_text_file: false,
                },
                terminal: false,
                plan: json!({}),
            },
            client_info: ClientInfo {
                name: "tomatodesk",
                version,
            },
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentInfo {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub version: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InitializeResult {
    #[serde(default)]
    pub protocol_version: Option<u32>,
    #[serde(default)]
    pub agent_info: Option<AgentInfo>,
    /// 原样保留：能力位只影响「要不要用某个特性」，不影响会话能否建立。
    #[serde(default)]
    pub agent_capabilities: Option<Value>,
}

impl InitializeResult {
    pub fn agent_name(&self) -> Option<String> {
        let info = self.agent_info.as_ref()?;
        Some(info.title.clone().unwrap_or_else(|| info.name.clone()))
    }

    /// harness 是否声明了 HTTP 形态的 MCP。M1 不发 MCP，只用于展示与断言。
    pub fn supports_http_mcp(&self) -> bool {
        self.agent_capabilities
            .as_ref()
            .and_then(|capabilities| capabilities.pointer("/mcpCapabilities/http"))
            .and_then(Value::as_bool)
            .unwrap_or(false)
    }

    /// harness 是否接受 `session/new.systemPrompt`。
    ///
    /// ACP v1 把能力位定义成 `sessionCapabilities.systemPrompt` 对象（可再带
    /// `mode.override`）；只有声明了才允许发这个字段，发了未声明的字段会被当成
    /// schema 违规。`append` 是基础模式，因此对象存在即视为支持。
    pub fn supports_system_prompt(&self) -> bool {
        let Some(capability) = self
            .agent_capabilities
            .as_ref()
            .and_then(|capabilities| capabilities.pointer("/sessionCapabilities/systemPrompt"))
        else {
            return false;
        };
        match capability {
            Value::Bool(supported) => *supported,
            // 有的实现直接回字符串形式的模式名。
            Value::String(mode) => mode == "append",
            Value::Object(_) => true,
            _ => false,
        }
    }
}

// ---------------------------------------------------------------- session/new

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NewSessionParams {
    pub cwd: String,
    /// M1 不注入 MCP，保留字段以便 M2 直接填。
    pub mcp_servers: Vec<Value>,
    /// 可选：只有 harness 声明 `sessionCapabilities.systemPrompt` 才发。
    ///
    /// schema 要求 `systemPrompt` 是 `{mode, content}`，省略整个字段才表示「用默认指令」；
    /// 不能发空对象。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub system_prompt: Option<Value>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewSessionResult {
    #[serde(default)]
    pub session_id: Option<String>,
}

// ------------------------------------------------------------- session/prompt

#[derive(Debug, Clone, Serialize)]
pub struct TextContentBlock {
    #[serde(rename = "type")]
    pub kind: &'static str,
    pub text: String,
}

impl TextContentBlock {
    pub fn new(text: impl Into<String>) -> Self {
        Self {
            kind: "text",
            text: text.into(),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PromptParams {
    pub session_id: String,
    pub prompt: Vec<TextContentBlock>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PromptResult {
    #[serde(default)]
    pub stop_reason: Option<String>,
}

// ------------------------------------------------------------- session/update

/// `session/update` 的载荷。未知类型走 `Unknown` 分支忽略——契约允许 harness 发新类型，
/// 客户端不能因此断开。
#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "sessionUpdate", rename_all = "snake_case")]
pub enum SessionUpdate {
    #[serde(rename_all = "camelCase")]
    AgentMessageChunk {
        #[serde(default)]
        content: Option<ContentBlock>,
    },
    #[serde(rename_all = "camelCase")]
    AgentThoughtChunk {
        #[serde(default)]
        content: Option<ContentBlock>,
    },
    #[serde(rename_all = "camelCase")]
    ToolCall {
        #[serde(default)]
        tool_call_id: Option<String>,
        #[serde(default)]
        title: Option<String>,
        #[serde(default)]
        kind: Option<String>,
        #[serde(default)]
        status: Option<String>,
    },
    #[serde(rename_all = "camelCase")]
    ToolCallUpdate {
        #[serde(default)]
        tool_call_id: Option<String>,
        #[serde(default)]
        title: Option<String>,
        #[serde(default)]
        kind: Option<String>,
        #[serde(default)]
        status: Option<String>,
        #[serde(default)]
        content: Option<Value>,
    },
    #[serde(rename_all = "camelCase")]
    Plan {
        #[serde(default)]
        entries: Vec<PlanEntryWire>,
    },
    #[serde(other)]
    Unknown,
}

impl SessionUpdate {
    /// 正文 / 思考增量单独取出来：只有它们参与 16ms 合帧。
    pub fn text_delta(&self) -> Option<(&'static str, String)> {
        match self {
            Self::AgentMessageChunk { content } => content
                .as_ref()
                .and_then(ContentBlock::text)
                .map(|text| ("text", text)),
            Self::AgentThoughtChunk { content } => content
                .as_ref()
                .and_then(ContentBlock::text)
                .map(|text| ("reasoning", text)),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ContentBlock {
    #[serde(rename_all = "camelCase")]
    Text {
        #[serde(default)]
        text: String,
    },
    #[serde(other)]
    Other,
}

impl ContentBlock {
    pub fn text(&self) -> Option<String> {
        match self {
            Self::Text { text } if !text.is_empty() => Some(text.clone()),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanEntryWire {
    #[serde(default)]
    pub content: String,
    #[serde(default)]
    pub status: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionUpdateParams {
    #[serde(default)]
    pub session_id: Option<String>,
    pub update: SessionUpdate,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_text_chunk() {
        let params: SessionUpdateParams = serde_json::from_value(json!({
            "sessionId": "s1",
            "update": {
                "sessionUpdate": "agent_message_chunk",
                "content": { "type": "text", "text": "你好" }
            }
        }))
        .expect("params should parse");

        assert_eq!(params.session_id.as_deref(), Some("s1"));
        assert_eq!(
            params.update.text_delta(),
            Some(("text", "你好".to_owned()))
        );
    }

    #[test]
    fn parses_thought_chunk_as_reasoning() {
        let update: SessionUpdate = serde_json::from_value(json!({
            "sessionUpdate": "agent_thought_chunk",
            "content": { "type": "text", "text": "先看看" }
        }))
        .expect("update should parse");

        assert_eq!(
            update.text_delta(),
            Some(("reasoning", "先看看".to_owned()))
        );
    }

    #[test]
    fn unknown_update_is_ignored_not_fatal() {
        let update: SessionUpdate = serde_json::from_value(json!({
            "sessionUpdate": "available_commands_update",
            "commands": []
        }))
        .expect("unknown update should not fail");
        assert!(matches!(update, SessionUpdate::Unknown));
        assert_eq!(update.text_delta(), None);
    }

    #[test]
    fn tool_call_tolerates_missing_fields() {
        let update: SessionUpdate = serde_json::from_value(json!({
            "sessionUpdate": "tool_call",
            "toolCallId": "call-1"
        }))
        .expect("tool call should parse without title");
        match update {
            SessionUpdate::ToolCall {
                tool_call_id,
                title,
                ..
            } => {
                assert_eq!(tool_call_id.as_deref(), Some("call-1"));
                assert_eq!(title, None);
            }
            other => panic!("unexpected update: {other:?}"),
        }
    }

    #[test]
    fn error_without_data_keeps_the_short_form() {
        let error: JsonRpcError =
            serde_json::from_value(json!({"code": -32603, "message": "model request failed"}))
                .expect("parses");
        assert_eq!(error.describe(), "model request failed（-32603）");
    }

    #[test]
    fn error_with_schema_errors_names_the_offending_field() {
        // 对端把 pydantic 的校验明细放进 data：丢掉它只剩「Invalid params」，无从定位。
        let error: JsonRpcError = serde_json::from_value(json!({
            "code": -32602,
            "message": "Invalid params",
            "data": {"errors": [{
                "loc": ["mcpServers", 0, "HttpMcpServer", "url"],
                "msg": "Field required"
            }]}
        }))
        .expect("parses");
        assert_eq!(
            error.describe(),
            "Invalid params（-32602）：mcpServers.0.HttpMcpServer.url — Field required"
        );
    }

    #[test]
    fn error_with_business_code_prefers_it() {
        let error: JsonRpcError = serde_json::from_value(json!({
            "code": -32602,
            "message": "Invalid params",
            "data": {"code": "unknown_session"}
        }))
        .expect("parses");
        assert_eq!(
            error.describe(),
            "Invalid params（-32602）：unknown_session"
        );
    }

    #[test]
    fn initialize_params_declare_readonly_capabilities() {
        let params = serde_json::to_value(InitializeParams::new("0.9.3")).expect("serializes");
        assert_eq!(params["protocolVersion"], json!(1));
        assert_eq!(
            params["clientCapabilities"]["fs"]["readTextFile"],
            json!(false)
        );
        assert_eq!(
            params["clientCapabilities"]["fs"]["writeTextFile"],
            json!(false)
        );
        assert_eq!(params["clientCapabilities"]["terminal"], json!(false));
    }

    #[test]
    fn response_frames_are_distinguished_from_notifications() {
        let response: IncomingFrame =
            serde_json::from_value(json!({"jsonrpc":"2.0","id":3,"result":{}})).unwrap();
        assert!(response.is_response());
        assert_eq!(response.numeric_id(), Some(3));

        let notification: IncomingFrame = serde_json::from_value(json!({
            "jsonrpc":"2.0","method":"session/update","params":{}
        }))
        .unwrap();
        assert!(!notification.is_response());
        assert_eq!(notification.numeric_id(), None);
    }

    fn capabilities(value: Value) -> InitializeResult {
        InitializeResult {
            protocol_version: Some(PROTOCOL_VERSION),
            agent_info: None,
            agent_capabilities: Some(value),
        }
    }

    #[test]
    fn system_prompt_needs_an_explicit_capability() {
        // 对象形态是 ACP v1 的正式写法：存在即支持 append。
        assert!(
            capabilities(json!({"sessionCapabilities": {"systemPrompt": {"mode": {}}}}))
                .supports_system_prompt()
        );
        // 有的实现只声明 override，append 仍是基础模式。
        assert!(
            capabilities(
                json!({"sessionCapabilities": {"systemPrompt": {"mode": {"override": {}}}}})
            )
            .supports_system_prompt()
        );
        // 兼容把能力位写成模式名字符串的实现。
        assert!(
            capabilities(json!({"sessionCapabilities": {"systemPrompt": "append"}}))
                .supports_system_prompt()
        );
        assert!(
            !capabilities(json!({"sessionCapabilities": {"systemPrompt": false}}))
                .supports_system_prompt()
        );
        assert!(
            !capabilities(json!({"mcpCapabilities": {"http": false}})).supports_system_prompt()
        );
        assert!(
            !capabilities(json!({"sessionCapabilities": {"additionalDirectories": true}}))
                .supports_system_prompt()
        );
    }
}
