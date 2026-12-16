//! Router 的 chat 入口客户端：只给标题总结这类内部短请求用。
//!
//! Desk 不直连上游，一律经本地 TomatoRouter 的 `/v1/chat/completions`。
//! 与探测一样必须 `no_proxy()`：本机回环不该被系统代理劫持。

use std::time::Duration;

use serde::Serialize;
use serde_json::{Value, json};

use crate::infrastructure::agent::endpoint::GatewayEndpoint;

/// 一条 chat 消息。字段形状与 OpenAI 兼容接口一致。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ChatMessage {
    pub role: String,
    pub content: String,
}

impl ChatMessage {
    pub fn system(content: impl Into<String>) -> Self {
        Self {
            role: "system".to_owned(),
            content: content.into(),
        }
    }

    pub fn user(content: impl Into<String>) -> Self {
        Self {
            role: "user".to_owned(),
            content: content.into(),
        }
    }
}

/// 发一次非流式 chat 请求，返回 `choices[0].message.content` 的纯文本。
///
/// 任何失败（未就绪、网络、超时、非 2xx、非 JSON、空内容）都返回 `Err`，
/// 由调用方静默降级——标题总结失败不该影响对话。
pub async fn chat_completion(
    endpoint: &GatewayEndpoint,
    model: &str,
    messages: &[ChatMessage],
    timeout: Duration,
) -> Result<String, String> {
    if !endpoint.ready {
        return Err("网关未就绪".to_owned());
    }
    let model = model.trim();
    if model.is_empty() {
        return Err("未指定模型".to_owned());
    }

    let client = reqwest::Client::builder()
        .timeout(timeout)
        .no_proxy()
        .build()
        .map_err(|error| format!("无法创建请求客户端：{error}"))?;
    let response = client
        .post(format!(
            "http://127.0.0.1:{}/v1/chat/completions",
            endpoint.port
        ))
        .bearer_auth(endpoint.api_key())
        .json(&json!({
            "model": model,
            "messages": messages,
            "stream": false,
        }))
        .send()
        .await
        .map_err(|error| format!("请求 /v1/chat/completions 失败：{error}"))?;

    let status = response.status();
    let body = response
        .text()
        .await
        .map_err(|error| format!("读取 /v1/chat/completions 响应失败：{error}"))?;
    if !status.is_success() {
        return Err(match error_detail(&body) {
            Some(detail) => format!("/v1/chat/completions 返回 {status}：{detail}"),
            None => format!("/v1/chat/completions 返回 {status}"),
        });
    }
    let parsed: Value = serde_json::from_str(&body)
        .map_err(|error| format!("/v1/chat/completions 返回的不是合法 JSON：{error}"))?;
    parse_chat_content(&parsed)
}

/// 从响应体取正文。`content` 可能是字符串，也可能是 `[{type:"text", text}]` 数组。
pub(crate) fn parse_chat_content(body: &Value) -> Result<String, String> {
    let content = body
        .get("choices")
        .and_then(Value::as_array)
        .and_then(|choices| choices.first())
        .and_then(|choice| choice.get("message"))
        .and_then(|message| message.get("content"))
        .and_then(content_text)
        .unwrap_or_default();
    let content = content.trim();
    if content.is_empty() {
        return Err("响应缺少 choices[0].message.content".to_owned());
    }
    Ok(content.to_owned())
}

fn content_text(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => Some(text.clone()),
        Value::Array(parts) => Some(
            parts
                .iter()
                .filter_map(|part| part.get("text").and_then(Value::as_str))
                .collect::<Vec<_>>()
                .join(""),
        ),
        _ => None,
    }
}

/// Router 把真正的拒绝理由写在 `error.message` 里，与 `/admin/reload` 一致。
fn error_detail(body: &str) -> Option<String> {
    let parsed: Value = serde_json::from_str(body).ok()?;
    let message = parsed.get("error")?.get("message")?.as_str()?.trim();
    if message.is_empty() {
        None
    } else {
        Some(message.to_owned())
    }
}

#[cfg(test)]
mod tests {
    use std::{
        io::{Read, Write},
        net::TcpListener,
        thread,
        time::Duration,
    };

    use super::*;

    fn endpoint(port: u16) -> GatewayEndpoint {
        GatewayEndpoint {
            port,
            ready: true,
            detail: None,
            token: None,
            models: vec!["m1".into()],
        }
    }

    /// 起一个只应答一次的本地 HTTP 服务，返回端口。
    fn serve_once(response: &'static str, delay: Duration) -> u16 {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let port = listener.local_addr().expect("addr").port();
        thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                let mut buffer = [0u8; 8192];
                let _ = stream.read(&mut buffer);
                if !delay.is_zero() {
                    thread::sleep(delay);
                }
                let _ = stream.write_all(response.as_bytes());
                let _ = stream.flush();
            }
        });
        port
    }

    fn http_response(status: &str, body: &str) -> &'static str {
        let response = format!(
            "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        Box::leak(response.into_boxed_str())
    }

    #[tokio::test]
    async fn parses_message_content() {
        let body: Value = serde_json::from_str(
            r#"{"choices":[{"message":{"role":"assistant","content":"  整理本周待办  "}}]}"#,
        )
        .unwrap();
        assert_eq!(parse_chat_content(&body).unwrap(), "整理本周待办");
    }

    #[tokio::test]
    async fn accepts_content_parts() {
        let body: Value = serde_json::from_str(
            r#"{"choices":[{"message":{"content":[{"type":"text","text":"整理"},{"type":"text","text":"待办"}]}}]}"#,
        )
        .unwrap();
        assert_eq!(parse_chat_content(&body).unwrap(), "整理待办");
    }

    #[tokio::test]
    async fn empty_content_is_an_error() {
        let body: Value =
            serde_json::from_str(r#"{"choices":[{"message":{"content":"   "}}]}"#).unwrap();
        assert!(parse_chat_content(&body).is_err());
        assert!(parse_chat_content(&json!({"choices": []})).is_err());
    }

    #[tokio::test]
    async fn succeeds_against_local_gateway() {
        let port = serve_once(
            http_response(
                "200 OK",
                r#"{"choices":[{"message":{"role":"assistant","content":"整理本周待办"}}]}"#,
            ),
            Duration::ZERO,
        );
        let messages = [ChatMessage::system("sys"), ChatMessage::user("hi")];
        let content = chat_completion(&endpoint(port), "m1", &messages, Duration::from_secs(2))
            .await
            .expect("success");
        assert_eq!(content, "整理本周待办");
    }

    #[tokio::test]
    async fn non_success_surfaces_gateway_message() {
        let port = serve_once(
            http_response(
                "503 Service Unavailable",
                r#"{"error":{"message":"provider relay: no healthy upstream"}}"#,
            ),
            Duration::ZERO,
        );
        let messages = [ChatMessage::user("hi")];
        let error = chat_completion(&endpoint(port), "m1", &messages, Duration::from_secs(2))
            .await
            .expect_err("should fail");
        assert!(error.contains("503"), "{error}");
        assert!(error.contains("no healthy upstream"), "{error}");
    }

    #[tokio::test]
    async fn timeout_is_reported_as_error() {
        let port = serve_once(
            http_response("200 OK", r#"{"choices":[{"message":{"content":"迟到"}}]}"#),
            Duration::from_millis(400),
        );
        let messages = [ChatMessage::user("hi")];
        let error = chat_completion(&endpoint(port), "m1", &messages, Duration::from_millis(80))
            .await
            .expect_err("should time out");
        assert!(!error.is_empty());
    }

    #[tokio::test]
    async fn not_ready_gateway_fails_without_network() {
        let mut endpoint = endpoint(1);
        endpoint.ready = false;
        let error = chat_completion(
            &endpoint,
            "m1",
            &[ChatMessage::user("hi")],
            Duration::from_millis(50),
        )
        .await
        .expect_err("not ready");
        assert!(error.contains("未就绪"), "{error}");
    }
}
