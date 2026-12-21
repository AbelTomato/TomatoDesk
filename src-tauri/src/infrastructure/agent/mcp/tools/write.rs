//! 写工具规格。首版只有 `create_task`，调用经 `gateway_client` 转回主进程网关。
//!
//! 规格只在会话带网关配置时出现在 `tools/list` 里；描述里写明「需要用户批准」，
//! 让模型知道调用可能等待，而不是把等待当成工具坏了。

use serde_json::json;

use super::ToolSpec;

pub const CREATE_TASK: &str = "create_task";

pub fn specs() -> Vec<ToolSpec> {
    vec![ToolSpec {
        name: CREATE_TASK,
        description: "创建一个新的待办事项。写操作需要用户在番茄桌面端批准后才会生效；\
                      被拒绝或过期时不会写入，并返回原因。",
        schema: json!({
            "type": "object",
            "properties": {
                "title": {
                    "type": "string",
                    "description": "待办标题（必填，最多 512 字）"
                },
                "note": {
                    "type": "string",
                    "description": "可选的补充说明（最多 16384 字）"
                }
            },
            "required": ["title"],
            "additionalProperties": false
        }),
    }]
}

pub fn is_write_tool(name: &str) -> bool {
    name == CREATE_TASK
}

/// 写工具的 MCP 注解：显式标 `readOnlyHint: false`。
///
/// harness 据此知道这次调用可能阻塞等待用户审批，需要比只读查询更长的超时；
/// 只读工具不带注解（缺省按只读处理），保持旧会话兼容。
pub fn annotations(name: &str) -> Option<serde_json::Value> {
    is_write_tool(name).then(|| json!({ "readOnlyHint": false }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn create_task_spec_is_stable() {
        let specs = specs();
        assert_eq!(specs.len(), 1);
        assert_eq!(specs[0].name, "create_task");
        assert_eq!(specs[0].schema["required"], json!(["title"]));
        assert_eq!(specs[0].schema["additionalProperties"], false);
        assert!(is_write_tool("create_task"));
        assert!(!is_write_tool("list_tasks"));
        assert_eq!(
            annotations("create_task"),
            Some(json!({ "readOnlyHint": false }))
        );
        assert!(annotations("list_tasks").is_none());
    }
}
