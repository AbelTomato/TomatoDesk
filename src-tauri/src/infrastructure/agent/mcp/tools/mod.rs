//! MCP 工具实现：只读、带字段白名单、结果有体积上限。
//!
//! 白名单是**逐字段列出**的，不是「查出来再删」：数据库里以后加一列（比如某个
//! `payload_json`），这里不会自动跟着暴露出去。这是规范 §6.3 的落地方式。
//!
//! 工具数量按规范 §6.2 控制，名称与顺序来自 F4 冻结清单：
//! `workstation_overview`、`search_workstation`、`list_captures`、`get_capture`、
//! `list_tasks`、`list_inbox`、`get_inbox_message`、`list_repos`、`get_thread`、
//! `get_recent_activity`。

mod activity;
mod args;
mod capture;
mod inbox;
mod overview;
mod repo;
mod search;
mod task;
mod write;

use serde_json::{Value, json};

use crate::{domain::agent::DataScopes, infrastructure::db::Database};

pub struct ToolSpec {
    pub name: &'static str,
    pub description: &'static str,
    pub schema: Value,
}

pub struct ToolOutcome {
    pub text: String,
    pub is_error: bool,
}

impl ToolOutcome {
    pub(super) fn ok(text: String) -> Self {
        Self {
            text,
            is_error: false,
        }
    }

    pub(super) fn failed(message: impl Into<String>) -> Self {
        Self {
            text: message.into(),
            is_error: true,
        }
    }
}

/// 工具清单：专属工具随数据域开关出现，复合工具始终在。
///
/// 顺序不能随手改——M4 的契约与测试都按 F4 冻结清单逐字比对。
pub fn specs(scopes: &DataScopes) -> Vec<ToolSpec> {
    let mut specs = Vec::with_capacity(10);
    specs.push(overview::spec());
    specs.push(search::spec());
    if scopes.captures {
        specs.push(capture::list_spec());
        specs.push(capture::get_spec());
    }
    if scopes.tasks {
        specs.push(task::spec());
    }
    if scopes.inbox {
        specs.push(inbox::list_spec());
        specs.push(inbox::get_spec());
    }
    if scopes.repos {
        specs.push(repo::list_spec());
        specs.push(repo::get_spec());
    }
    specs.push(activity::spec());
    specs
}

/// 写工具清单。只在会话带 MCP 网关配置时追加到 `tools/list`。
pub fn write_specs() -> Vec<ToolSpec> {
    write::specs()
}

/// 是否是需要经网关审批的写工具。
pub fn is_write_tool(name: &str) -> bool {
    write::is_write_tool(name)
}

/// MCP 工具注解。写工具显式标 `readOnlyHint: false`，只读工具返回 `None`。
pub fn annotations(name: &str) -> Option<Value> {
    write::annotations(name)
}

/// 分派一次工具调用。
///
/// `database` 为 `None` 表示拿不到数据库（路径没传、文件不存在）。
/// 这种情况回一条可读的错误，而不是让 harness 那边超时。
pub fn call(
    database: Option<&Database>,
    scopes: &DataScopes,
    name: &str,
    arguments: &Value,
) -> ToolOutcome {
    // 旧会话可能拿着旧列表调用：每次调用都再判一次域开关。
    if let Some(domain) = disabled_domain(scopes, name) {
        return ToolOutcome::failed(format!("数据域已关闭：{domain}"));
    }

    let Some(database) = database else {
        return ToolOutcome::failed(
            "工作站数据库不可用：未提供 TOMATODESK_DB_PATH，或该文件无法以只读方式打开。",
        );
    };

    let result = match name {
        "workstation_overview" => overview::run(database, scopes),
        "search_workstation" => search::run(database, scopes, arguments),
        "list_captures" => capture::list(database, arguments),
        "get_capture" => capture::get(database, arguments),
        "list_tasks" => task::list(database, arguments),
        "list_inbox" => inbox::list(database, arguments),
        "get_inbox_message" => inbox::get(database, arguments, scopes),
        "list_repos" => repo::list(database, arguments),
        "get_thread" => repo::get(database, arguments),
        "get_recent_activity" => activity::run(database, scopes, arguments),
        other => return ToolOutcome::failed(format!("未知工具：{other}")),
    };
    match result {
        Ok(text) => ToolOutcome::ok(text),
        Err(message) => ToolOutcome::failed(message),
    }
}

/// 专属工具对应的域。复合工具不在表里，永远放行。
fn disabled_domain(scopes: &DataScopes, name: &str) -> Option<&'static str> {
    let (domain, enabled) = match name {
        "list_captures" | "get_capture" => ("随记", scopes.captures),
        "list_tasks" => ("待办", scopes.tasks),
        "list_inbox" | "get_inbox_message" => ("收件箱", scopes.inbox),
        "list_repos" | "get_thread" => ("仓库", scopes.repos),
        _ => return None,
    };
    (!enabled).then_some(domain)
}

/// 公共的小工具：给 schema 与参数解析共用。
pub(super) fn limit_schema(default: u32) -> Value {
    json!({
        "type": "integer",
        "minimum": 1,
        "maximum": 50,
        "default": default,
        "description": "最多返回多少条"
    })
}

pub(super) fn id_schema() -> Value {
    json!({
        "type": "string",
        "description": "条目的 id，必须来自列表或概览的结果"
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::{CaptureKind, EnrichState, NewCapture, NewTask};

    pub(super) fn seeded() -> Database {
        let database = Database::in_memory().expect("内存库");
        database
            .captures()
            .create(NewCapture {
                kind: CaptureKind::Note,
                source: "quick_capture".into(),
                url: None,
                title: Some("周会纪要".into()),
                summary: Some("讨论了发布节奏".into()),
                note: None,
                // 正文里放一个哨兵：它绝不该出现在非详情工具里。
                body: Some("SECRET_BODY_SHOULD_NOT_LEAK".into()),
                repo_id: None,
                label_source: None,
                enrich_state: EnrichState::Skipped,
            })
            .expect("建随记");
        database
            .tasks()
            .create(NewTask {
                title: "写周报".into(),
                note: Some("周五前".into()),
                origin_kind: None,
                origin_id: None,
            })
            .expect("建待办");
        database
    }

    fn names(scopes: &DataScopes) -> Vec<&'static str> {
        specs(scopes).into_iter().map(|spec| spec.name).collect()
    }

    #[test]
    fn default_scopes_expose_the_frozen_ten_in_order() {
        assert_eq!(
            names(&DataScopes::default()),
            vec![
                "workstation_overview",
                "search_workstation",
                "list_captures",
                "get_capture",
                "list_tasks",
                "list_inbox",
                "get_inbox_message",
                "list_repos",
                "get_thread",
                "get_recent_activity",
            ]
        );
    }

    #[test]
    fn turning_a_domain_off_hides_only_its_tools() {
        let scopes = DataScopes {
            captures: false,
            tasks: false,
            inbox: false,
            repos: false,
            email_body: false,
        };
        assert_eq!(
            names(&scopes),
            vec![
                "workstation_overview",
                "search_workstation",
                "get_recent_activity",
            ]
        );
    }

    #[test]
    fn closed_domain_calls_are_rejected() {
        let database = seeded();
        let scopes = DataScopes {
            captures: false,
            ..DataScopes::default()
        };
        let outcome = call(Some(&database), &scopes, "list_captures", &json!({}));
        assert!(outcome.is_error);
        assert!(outcome.text.contains("数据域已关闭：随记"));
    }

    #[test]
    fn unknown_tool_is_an_error_result() {
        let database = seeded();
        let outcome = call(
            Some(&database),
            &DataScopes::default(),
            "delete_everything",
            &json!({}),
        );
        assert!(outcome.is_error);
    }

    #[test]
    fn missing_database_is_reported_not_panicked() {
        let outcome = call(
            None,
            &DataScopes::default(),
            "workstation_overview",
            &json!({}),
        );
        assert!(outcome.is_error);
        assert!(outcome.text.contains("TOMATODESK_DB_PATH"));
    }

    #[test]
    fn write_specs_are_not_part_of_the_read_only_list() {
        let read = names(&DataScopes::default());
        assert!(!read.contains(&"create_task"));
        assert_eq!(
            write_specs()
                .into_iter()
                .map(|spec| spec.name)
                .collect::<Vec<_>>(),
            vec!["create_task"]
        );
        assert!(is_write_tool("create_task"));
        assert!(!is_write_tool("list_tasks"));
    }
}
