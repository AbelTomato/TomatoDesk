//! 写工具的薄代理：把写工具调用经回环 HTTP 转发回主进程 MCP 网关。
//!
//! 子进程只持有一次性会话令牌，不打开写连接、不做业务校验；鉴权、白名单、参数
//! 校验、审批与写入都在主进程网关完成。这里只负责「发出去、把结果原样带回来」。
//!
//! 用同步 `std::net`：stdio 循环本身就是阻塞的，一次只处理一帧。

use std::{
    io::{Read, Write},
    net::{SocketAddr, TcpStream},
    time::Duration,
};

use serde_json::{Value, json};

use crate::domain::agent::{MCP_GATEWAY_TOKEN_ENV, MCP_GATEWAY_URL_ENV};

/// 建连预算：网关就在本机回环，慢于 5 秒说明主进程已经不在了。
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
/// 读预算：要覆盖审批等待（默认 5 分钟）再留余量，超时说明主进程已经退出。
const READ_TIMEOUT: Duration = Duration::from_secs(360);

/// 网关连接配置，来自 `session/new` 注入的两个环境变量。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GatewayConfig {
    url: String,
    token: String,
}

impl GatewayConfig {
    pub fn from_env() -> Option<Self> {
        let url = std::env::var(MCP_GATEWAY_URL_ENV).ok()?;
        let token = std::env::var(MCP_GATEWAY_TOKEN_ENV).ok()?;
        Self::new(url, token)
    }

    pub fn new(url: impl Into<String>, token: impl Into<String>) -> Option<Self> {
        let url = url.into().trim().trim_end_matches('/').to_owned();
        let token = token.into().trim().to_owned();
        if url.is_empty() || token.is_empty() {
            return None;
        }
        Some(Self { url, token })
    }

    /// 只接受 `http://127.0.0.1:<port>`：令牌只该发给自己机器上的主进程。
    fn loopback_address(&self) -> Result<SocketAddr, String> {
        let authority = self
            .url
            .strip_prefix("http://")
            .ok_or_else(|| "MCP 网关地址不是 http:// 回环地址，已拒绝转发。".to_owned())?;
        let authority = authority.split('/').next().unwrap_or("");
        let address: SocketAddr = authority
            .parse()
            .map_err(|_| "MCP 网关地址格式无效，已拒绝转发。".to_owned())?;
        if !address.ip().is_loopback() {
            return Err("MCP 网关地址不是回环地址，已拒绝转发。".to_owned());
        }
        Ok(address)
    }
}

/// 转发结果，与本地工具结果同形。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForwardedOutcome {
    pub text: String,
    pub is_error: bool,
}

impl ForwardedOutcome {
    fn failed(message: impl Into<String>) -> Self {
        Self {
            text: message.into(),
            is_error: true,
        }
    }
}

/// 转发一次写工具调用。任何传输/协议错误都收敛成可读的工具错误。
pub fn forward(config: &GatewayConfig, name: &str, arguments: &Value) -> ForwardedOutcome {
    match try_forward(config, name, arguments) {
        Ok(outcome) => outcome,
        Err(message) => ForwardedOutcome::failed(message),
    }
}

fn try_forward(
    config: &GatewayConfig,
    name: &str,
    arguments: &Value,
) -> Result<ForwardedOutcome, String> {
    let address = config.loopback_address()?;
    let payload = json!({ "name": name, "arguments": arguments }).to_string();
    let request = format!(
        "POST /tool HTTP/1.1\r\nHost: {address}\r\nAuthorization: Bearer {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}",
        config.token,
        payload.len()
    );
    let mut stream = TcpStream::connect_timeout(&address, CONNECT_TIMEOUT)
        .map_err(|error| format!("无法连接 MCP 网关：{error}"))?;
    let _ = stream.set_read_timeout(Some(READ_TIMEOUT));
    let _ = stream.set_write_timeout(Some(CONNECT_TIMEOUT));
    stream
        .write_all(request.as_bytes())
        .map_err(|error| format!("向 MCP 网关发送请求失败：{error}"))?;
    let _ = stream.flush();
    let mut response = Vec::new();
    stream
        .read_to_end(&mut response)
        .map_err(|error| format!("读取 MCP 网关响应失败：{error}"))?;
    parse_response(&response)
}

fn parse_response(raw: &[u8]) -> Result<ForwardedOutcome, String> {
    let text = String::from_utf8_lossy(raw);
    let Some((head, body)) = text.split_once("\r\n\r\n") else {
        return Err("MCP 网关响应格式无效。".into());
    };
    let status = head
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .and_then(|code| code.parse::<u16>().ok())
        .unwrap_or(0);
    let value: Value = serde_json::from_str(body.trim())
        .map_err(|error| format!("MCP 网关响应不是合法 JSON：{error}"))?;
    if status == 200 && value.get("isError").is_some() {
        return Ok(ForwardedOutcome {
            text: value
                .get("text")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned(),
            is_error: value
                .get("isError")
                .and_then(Value::as_bool)
                .unwrap_or(false),
        });
    }
    let message = value
        .get("error")
        .and_then(Value::as_str)
        .unwrap_or("未知错误");
    Err(format!("MCP 网关拒绝了调用（HTTP {status}）：{message}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tool_result_is_parsed_as_is() {
        let raw =
            b"HTTP/1.1 200 OK\r\nContent-Length: 42\r\n\r\n{\"text\":\"ok\",\"isError\":false}";
        let outcome = parse_response(raw).unwrap();
        assert_eq!(outcome.text, "ok");
        assert!(!outcome.is_error);
    }

    #[test]
    fn gateway_refusal_becomes_tool_error() {
        let raw =
            b"HTTP/1.1 401 Unauthorized\r\nContent-Length: 30\r\n\r\n{\"error\":\"bad token\"}";
        let error = parse_response(raw).unwrap_err();
        assert!(error.contains("401"));
        assert!(error.contains("bad token"));
    }

    #[test]
    fn non_loopback_urls_are_refused() {
        let config = GatewayConfig::new("http://10.0.0.5:9000", "t").unwrap();
        assert!(config.loopback_address().is_err());
        let config = GatewayConfig::new("http://127.0.0.1:9000/", "t").unwrap();
        assert_eq!(config.loopback_address().unwrap().port(), 9000);
    }

    #[test]
    fn blank_env_values_mean_disabled() {
        assert!(GatewayConfig::new("", "t").is_none());
        assert!(GatewayConfig::new("http://127.0.0.1:1", "  ").is_none());
    }
}
