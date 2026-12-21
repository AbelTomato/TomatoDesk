//! stdio MCP server：一行一帧 JSON-RPC，stdout 只写协议帧，日志一律走 stderr。
//!
//! 由 harness 按需 spawn（`tomatodesk --mcp-stdio`），随会话生死。数据库用
//! `open_read_only` 打开：即使这一层被攻破，能做的也只有读（规范 §6.1 / D18）。
//! 写工具不在本地执行：只有会话带网关配置（回环地址 + 一次性令牌）时才出现在
//! `tools/list` 里，调用经 `gateway_client` 转回主进程网关做鉴权、审批与写入。

use std::{
    io::{BufRead, Write},
    path::PathBuf,
};

use serde_json::Value;

use crate::{domain::agent::DataScopes, infrastructure::db::Database};

use super::{
    gateway_client::{self, GatewayConfig},
    protocol::{self, INVALID_REQUEST, METHOD_NOT_FOUND, PARSE_ERROR},
    tools,
};

/// 数据库路径由 Desk 在 `session/new` 的 `env` 里传进来。
///
/// 不猜 `app_data_dir`：开发版与安装版的目录不同，猜错会静默读到空库，
/// 表现为「Agent 说工作站里什么都没有」。
pub const DB_PATH_ENV: &str = "TOMATODESK_DB_PATH";

/// 跑一次 stdio 会话，返回进程退出码。
pub fn run_stdio() -> i32 {
    let path = std::env::var_os(DB_PATH_ENV).map(PathBuf::from);
    let database = match path.as_deref() {
        Some(path) => match Database::open_read_only(path) {
            Ok(database) => Some(database),
            Err(error) => {
                // 不退出：工具调用会回一条可读错误，比进程直接死掉好排查。
                eprintln!(
                    "[tomatodesk-mcp] 打开数据库失败 {}：{error}",
                    path.display()
                );
                None
            }
        },
        None => {
            eprintln!("[tomatodesk-mcp] 未提供 {DB_PATH_ENV}");
            None
        }
    };

    let gateway = GatewayConfig::from_env();
    let stdin = std::io::stdin();
    let stdout = std::io::stdout();
    let mut writer = stdout.lock();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        let Some(response) = handle_line(database.as_ref(), gateway.as_ref(), &line) else {
            continue;
        };
        if writeln!(writer, "{response}").is_err() || writer.flush().is_err() {
            // 对端关了管道，正常收工。
            return 0;
        }
    }
    0
}

/// 处理一帧。返回 `None` 表示这是通知（无 `id`），不需要回包。
pub fn handle_line(
    database: Option<&Database>,
    gateway: Option<&GatewayConfig>,
    line: &str,
) -> Option<String> {
    let frame: Value = match serde_json::from_str(line) {
        Ok(frame) => frame,
        Err(error) => {
            return Some(
                protocol::error(Value::Null, PARSE_ERROR, &format!("无法解析 JSON：{error}"))
                    .to_string(),
            );
        }
    };

    let method = frame.get("method").and_then(Value::as_str).unwrap_or("");
    let id = frame.get("id").cloned();
    let params = frame.get("params").cloned().unwrap_or(Value::Null);

    // 通知（没有 id）：`notifications/initialized` 之类，不回包。
    let id = id?;
    if method.is_empty() {
        return Some(protocol::error(id, INVALID_REQUEST, "缺少 method").to_string());
    }

    let result = match method {
        protocol::METHOD_INITIALIZE => protocol::initialize_result(&params),
        protocol::METHOD_TOOLS_LIST => {
            protocol::tools_list_result(&DataScopes::default(), gateway.is_some())
        }
        protocol::METHOD_PING => Value::Object(Default::default()),
        protocol::METHOD_TOOLS_CALL => {
            let scopes = DataScopes::default();
            let name = params.get("name").and_then(Value::as_str).unwrap_or("");
            let arguments = params
                .get("arguments")
                .cloned()
                .unwrap_or_else(|| Value::Object(Default::default()));
            if tools::is_write_tool(name) {
                let outcome = match gateway {
                    Some(config) => gateway_client::forward(config, name, &arguments),
                    None => gateway_client::ForwardedOutcome {
                        text: "写工具未启用：当前会话没有 MCP 网关配置。".into(),
                        is_error: true,
                    },
                };
                protocol::tool_call_result(&outcome.text, outcome.is_error)
            } else {
                let outcome = tools::call(database, &scopes, name, &arguments);
                protocol::tool_call_result(&outcome.text, outcome.is_error)
            }
        }
        other => {
            return Some(
                protocol::error(id, METHOD_NOT_FOUND, &format!("不支持的方法：{other}"))
                    .to_string(),
            );
        }
    };
    Some(protocol::success(id, result).to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn parse(line: &str) -> Value {
        serde_json::from_str(line).expect("合法 JSON")
    }

    #[test]
    fn initialize_gets_a_result() {
        let response = handle_line(
            None,
            None,
            r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05"}}"#,
        )
        .expect("有回包");
        let value = parse(&response);
        assert_eq!(value["id"], 1);
        assert_eq!(value["result"]["protocolVersion"], "2024-11-05");
    }

    #[test]
    fn notifications_get_no_reply() {
        // `notifications/initialized` 没有 id：回了就是协议违规。
        assert!(
            handle_line(
                None,
                None,
                r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#
            )
            .is_none()
        );
    }

    #[test]
    fn tools_list_returns_ten_tools() {
        let response = handle_line(
            None,
            None,
            r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#,
        )
        .expect("有回包");
        let value = parse(&response);
        assert_eq!(
            value["result"]["tools"].as_array().expect("tools").len(),
            10
        );
    }

    #[test]
    fn tool_call_without_database_still_answers() {
        let response = handle_line(
            None,
            None,
            r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"workstation_overview","arguments":{}}}"#,
        )
        .expect("有回包");
        let value = parse(&response);
        assert_eq!(value["result"]["isError"], true);
    }

    #[test]
    fn unknown_method_is_a_protocol_error() {
        let response = handle_line(
            None,
            None,
            r#"{"jsonrpc":"2.0","id":4,"method":"resources/list"}"#,
        )
        .expect("有回包");
        let value = parse(&response);
        assert_eq!(value["error"]["code"], METHOD_NOT_FOUND);
    }

    #[test]
    fn broken_json_is_a_parse_error_with_null_id() {
        let response = handle_line(None, None, "{not json").expect("有回包");
        let value = parse(&response);
        assert_eq!(value["error"]["code"], PARSE_ERROR);
        assert!(value["id"].is_null());
    }

    #[test]
    fn ping_is_answered() {
        let response =
            handle_line(None, None, r#"{"jsonrpc":"2.0","id":5,"method":"ping"}"#).expect("有回包");
        assert_eq!(parse(&response)["result"], json!({}));
    }

    #[test]
    fn string_ids_are_echoed_unchanged() {
        let response = handle_line(
            None,
            None,
            r#"{"jsonrpc":"2.0","id":"abc","method":"ping"}"#,
        )
        .expect("有回包");
        assert_eq!(parse(&response)["id"], "abc");
    }

    #[test]
    fn write_tools_appear_only_with_gateway_config() {
        let config = GatewayConfig::new("http://127.0.0.1:1", "token").unwrap();
        let response = handle_line(
            None,
            Some(&config),
            r#"{"jsonrpc":"2.0","id":6,"method":"tools/list"}"#,
        )
        .expect("有回包");
        let value = parse(&response);
        let tools = value["result"]["tools"].as_array().expect("tools");
        assert_eq!(tools.len(), 11);
        assert_eq!(tools[10]["name"], "create_task");
    }

    #[test]
    fn write_tool_without_gateway_is_rejected_locally() {
        let response = handle_line(
            None,
            None,
            r#"{"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":"create_task","arguments":{"title":"x"}}}"#,
        )
        .expect("有回包");
        let value = parse(&response);
        assert_eq!(value["result"]["isError"], true);
        assert!(
            value["result"]["content"][0]["text"]
                .as_str()
                .unwrap()
                .contains("未启用")
        );
    }

    #[test]
    fn write_tool_with_unreachable_gateway_returns_tool_error() {
        // 端口 1 上不会有网关：错误必须收敛成工具结果，而不是让 stdio 循环崩溃。
        let config = GatewayConfig::new("http://127.0.0.1:1", "token").unwrap();
        let response = handle_line(
            None,
            Some(&config),
            r#"{"jsonrpc":"2.0","id":8,"method":"tools/call","params":{"name":"create_task","arguments":{"title":"x"}}}"#,
        )
        .expect("有回包");
        let value = parse(&response);
        assert_eq!(value["result"]["isError"], true);
    }
}
