use serde_json::{Value, json};

use crate::{
    domain::{TaskPageQuery, TaskStatus},
    infrastructure::{agent::mcp::limit, db::Database},
};

use super::{ToolSpec, args, limit_schema};

pub(super) fn spec() -> ToolSpec {
    ToolSpec {
        name: "list_tasks",
        description: "列出待办。默认只看未完成；返回 id、标题、备注、状态与时间。\
                      只读；完成与取消不能在数据面里做。",
        schema: json!({
            "type": "object",
            "properties": {
                "limit": limit_schema(args::DEFAULT_LIMIT),
                "status": {
                    "type": "string",
                    "enum": ["open", "done", "cancelled", "all"],
                    "default": "open",
                    "description": "按状态筛选，all 表示全部"
                }
            },
            "additionalProperties": false
        }),
    }
}

pub(super) fn list(database: &Database, arguments: &Value) -> Result<String, String> {
    let limit = args::limit(arguments, args::DEFAULT_LIMIT);
    // `all` 不是 `TaskStatus` 的变体：先单独接住，其余再走枚举解析。
    // 不能先用 `enum_arg`——它会把 `all` 当成非法值直接报错，下面的分支永远走不到。
    let status = match arguments
        .get("status")
        .and_then(Value::as_str)
        .map(str::trim)
    {
        None | Some("") => Some(TaskStatus::Open),
        Some("all") => None,
        Some(raw) => Some(
            raw.parse::<TaskStatus>()
                .map_err(|_| "status 必须是 open、done、cancelled、all 之一".to_owned())?,
        ),
    };

    let page = database
        .tasks()
        .page(&TaskPageQuery {
            status,
            cursor: None,
            limit,
        })
        .map_err(|error| format!("读取待办失败：{error}"))?;

    let items: Vec<Value> = page
        .tasks
        .iter()
        .map(|task| {
            json!({
                "id": task.id,
                "title": task.title,
                "note": task.note,
                "status": task.status.as_str(),
                "originKind": task.origin_kind,
                "createdAt": task.created_at,
                "updatedAt": task.updated_at,
                "completedAt": task.completed_at,
            })
        })
        .collect();
    let count = items.len();
    let mut payload = json!({ "count": count, "items": items });
    Ok(limit::cap(&mut payload, "items"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::agent::DataScopes;
    use crate::infrastructure::agent::mcp::tools::tests::seeded;

    fn payload(status: &str) -> Value {
        let database = seeded();
        let outcome = super::super::call(
            Some(&database),
            &DataScopes::default(),
            "list_tasks",
            &json!({ "status": status }),
        );
        assert!(!outcome.is_error, "{}", outcome.text);
        serde_json::from_str(&outcome.text).expect("合法 JSON")
    }

    #[test]
    fn defaults_to_open_tasks() {
        let payload = payload("open");
        assert_eq!(payload["count"], 1);
        assert_eq!(payload["items"][0]["title"], "写周报");
        assert_eq!(payload["items"][0]["originKind"], Value::Null);
    }

    #[test]
    fn all_includes_finished_tasks() {
        let payload = payload("all");
        assert_eq!(payload["count"], 1);
    }

    #[test]
    fn bad_status_is_rejected() {
        let database = seeded();
        let outcome = super::super::call(
            Some(&database),
            &DataScopes::default(),
            "list_tasks",
            &json!({ "status": "blocked" }),
        );
        assert!(outcome.is_error);
    }
}
