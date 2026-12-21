//! `session/new` 的 `mcpServers` 组装。
//!
//! 读取工具由 `--mcp-stdio` 子进程直读只读 SQLite；写工具只在会话带网关配置
//! （回环地址 + 一次性令牌）时才暴露，子进程把调用转回主进程网关做鉴权与审批。

use std::path::Path;

use serde_json::{Value, json};

use crate::domain::agent::{MCP_GATEWAY_TOKEN_ENV, MCP_GATEWAY_URL_ENV};

use super::mcp_gateway::GatewayEndpoint;
use super::session::AgentRuntime;

impl AgentRuntime {
    /// `session/new` 的 `mcpServers`。stdio 单一路径（规范 §6.1 / D18）。
    ///
    /// 没有数据库路径或取不到自身可执行文件时返回空：宁可不给工具，
    /// 也不给一个必然启动失败的入口——后者会让 `session/new` 直接超时。
    pub(super) fn mcp_servers(&self, gateway: Option<&GatewayEndpoint>) -> Vec<Value> {
        let Some(database) = self.mcp_database.as_deref() else {
            return Vec::new();
        };
        let Ok(executable) = std::env::current_exe() else {
            return Vec::new();
        };
        vec![mcp_server_entry(&executable, database, gateway)]
    }
}

/// 构造 `session/new` 里的一条 MCP server 描述。
///
/// 都按 ACP 的 stdio 形状写：`command` 必须是绝对路径（harness 的 cwd 是空沙箱，
/// 相对路径找不到）；`env` 只带数据库路径，以及有网关时的回环地址与一次性令牌。
pub(super) fn mcp_server_entry(
    executable: &Path,
    database: &Path,
    gateway: Option<&GatewayEndpoint>,
) -> Value {
    let mut env = vec![json!({
        "name": "TOMATODESK_DB_PATH",
        "value": database.to_string_lossy(),
    })];
    if let Some(endpoint) = gateway {
        env.push(json!({ "name": MCP_GATEWAY_URL_ENV, "value": endpoint.url }));
        env.push(json!({ "name": MCP_GATEWAY_TOKEN_ENV, "value": endpoint.token }));
    }
    json!({
        "name": "tomatodesk",
        "command": executable.to_string_lossy(),
        "args": ["--mcp-stdio"],
        // ACP 的 `env` 是 `[{name, value}]`，不是对象：写成 map 会被对端的 schema
        // 判成「不是 stdio server」，整个 `session/new` 直接 -32602。
        "env": env,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 数据面注入的形状是 F4 冻结物：字段名写错，harness 就静默拿不到工具。
    #[test]
    fn mcp_entry_uses_stdio_shape() {
        let entry = mcp_server_entry(
            Path::new("C:/Apps/TomatoDesk/tomatodesk.exe"),
            Path::new("C:/Data/tomatodesk.sqlite3"),
            None,
        );
        assert_eq!(entry["name"], "tomatodesk");
        assert_eq!(entry["command"], "C:/Apps/TomatoDesk/tomatodesk.exe");
        assert_eq!(entry["args"][0], "--mcp-stdio");
        // ACP v1 的 `env` 是 `EnvVariable[]`；对象形态会被 schema 拒掉。
        assert_eq!(entry["env"][0]["name"], "TOMATODESK_DB_PATH");
        assert_eq!(entry["env"][0]["value"], "C:/Data/tomatodesk.sqlite3");
        assert_eq!(entry["env"].as_array().unwrap().len(), 1);
        assert!(entry["env"].is_array());
        // 不能带 HTTP 形状的字段：两种形状混写会让 harness 解析失败。
        assert!(entry.get("type").is_none());
        assert!(entry.get("url").is_none());
    }

    #[test]
    fn gateway_endpoint_is_injected_as_env() {
        let endpoint = GatewayEndpoint {
            url: "http://127.0.0.1:4567".into(),
            token: "secret".into(),
        };
        let entry = mcp_server_entry(
            Path::new("C:/Apps/TomatoDesk/tomatodesk.exe"),
            Path::new("C:/Data/tomatodesk.sqlite3"),
            Some(&endpoint),
        );
        let env = entry["env"].as_array().unwrap();
        assert_eq!(env.len(), 3);
        assert_eq!(env[1]["name"], "TOMATODESK_MCP_GATEWAY_URL");
        assert_eq!(env[1]["value"], "http://127.0.0.1:4567");
        assert_eq!(env[2]["name"], "TOMATODESK_MCP_TOKEN");
        assert_eq!(env[2]["value"], "secret");
        // 令牌绝不能出现在顶层字段里：只走子进程环境变量。
        assert!(!entry.to_string().contains("\"token\""));
    }
}
