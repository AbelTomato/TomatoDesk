//! MCP 的 JSON-RPC 帧形状。
//!
//! 只实现三个方法（`initialize` / `tools/list` / `tools/call`）加 `ping`：
//! v1.0.0 的数据面只有工具，没有资源、提示词与采样（规范 §6.2）。

use serde_json::{Value, json};

use crate::domain::agent::DataScopes;

use super::tools;

/// 我们默认声明的协议版本。客户端报了别的版本就回它的——工具能力在两个版本里一致，
/// 报一个它不认识的版本反而会让部分客户端直接断开。
pub const PROTOCOL_VERSION: &str = "2024-11-05";

pub const METHOD_INITIALIZE: &str = "initialize";
pub const METHOD_TOOLS_LIST: &str = "tools/list";
pub const METHOD_TOOLS_CALL: &str = "tools/call";
pub const METHOD_PING: &str = "ping";

/// JSON-RPC 错误码。
pub const PARSE_ERROR: i64 = -32700;
pub const INVALID_REQUEST: i64 = -32600;
pub const METHOD_NOT_FOUND: i64 = -32601;

pub fn initialize_result(params: &Value) -> Value {
    let version = params
        .get("protocolVersion")
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .unwrap_or(PROTOCOL_VERSION);
    json!({
        "protocolVersion": version,
        "capabilities": { "tools": { "listChanged": false } },
        "serverInfo": {
            "name": "tomatodesk",
            "version": env!("CARGO_PKG_VERSION"),
        },
    })
}

pub fn tools_list_result(scopes: &DataScopes, include_writes: bool) -> Value {
    let mut specs = tools::specs(scopes);
    if include_writes {
        specs.extend(tools::write_specs());
    }
    let tools: Vec<Value> = specs
        .into_iter()
        .map(|spec| {
            let mut entry = json!({
                "name": spec.name,
                "description": spec.description,
                "inputSchema": spec.schema,
            });
            if let Some(annotations) = tools::annotations(spec.name) {
                entry["annotations"] = annotations;
            }
            entry
        })
        .collect();
    json!({ "tools": tools })
}

pub fn tool_call_result(text: &str, is_error: bool) -> Value {
    json!({
        "content": [{ "type": "text", "text": text }],
        "isError": is_error,
    })
}

pub fn success(id: Value, result: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "result": result })
}

pub fn error(id: Value, code: i64, message: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn initialize_echoes_the_client_version() {
        let result = initialize_result(&json!({"protocolVersion": "2025-06-18"}));
        assert_eq!(result["protocolVersion"], "2025-06-18");
        assert_eq!(result["serverInfo"]["name"], "tomatodesk");
        assert_eq!(result["capabilities"]["tools"]["listChanged"], false);
    }

    #[test]
    fn initialize_falls_back_to_our_version() {
        let result = initialize_result(&json!({}));
        assert_eq!(result["protocolVersion"], PROTOCOL_VERSION);
    }

    #[test]
    fn tools_list_carries_schemas() {
        let result = tools_list_result(&DataScopes::default(), false);
        let tools = result["tools"].as_array().expect("tools");
        assert_eq!(tools.len(), 10);
        for tool in tools {
            assert!(tool["name"].as_str().is_some());
            assert!(tool["description"].as_str().is_some());
            assert_eq!(tool["inputSchema"]["type"], "object");
        }
    }

    #[test]
    fn write_tools_are_appended_only_when_requested() {
        let result = tools_list_result(&DataScopes::default(), true);
        let tools = result["tools"].as_array().expect("tools");
        assert_eq!(tools.len(), 11);
        assert_eq!(tools[10]["name"], "create_task");
        // 写工具必须显式标非只读，harness 据此给审批等待留更长超时。
        assert_eq!(tools[10]["annotations"]["readOnlyHint"], false);
        // 只读工具保持旧形状，不带注解。
        assert!(tools[0].get("annotations").is_none());
    }

    #[test]
    fn tool_errors_are_results_not_protocol_errors() {
        // MCP 约定：工具自己失败是 `isError: true` 的结果，不是 JSON-RPC error。
        // 报成协议错误会让客户端以为整个 server 坏了。
        let result = tool_call_result("出错了", true);
        assert_eq!(result["isError"], true);
        assert_eq!(result["content"][0]["type"], "text");
    }

    #[test]
    fn success_and_error_shapes_match_jsonrpc() {
        let ok = success(json!(7), json!({"a": 1}));
        assert_eq!(ok["jsonrpc"], "2.0");
        assert_eq!(ok["id"], 7);
        let bad = error(json!("x"), METHOD_NOT_FOUND, "nope");
        assert_eq!(bad["error"]["code"], METHOD_NOT_FOUND);
        assert_eq!(bad["id"], "x");
    }
}
