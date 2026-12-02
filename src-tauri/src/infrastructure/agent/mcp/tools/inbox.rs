use std::collections::HashMap;

use serde_json::{Value, json};

use crate::{
    domain::{InboxMessage, InboxPageQuery, InboxScope, InboxSourceKind, InboxTab},
    infrastructure::{agent::mcp::limit, db::Database},
};

use super::{ToolSpec, args, id_schema, limit_schema};

pub(super) fn list_spec() -> ToolSpec {
    ToolSpec {
        name: "list_inbox",
        description: "列出收件箱消息（GitHub 通知、邮件、RSS）。默认只看未处理；\
                      返回 id、来源类型、分类、标题、摘要、链接、触发人、时间与处理状态。\
                      只读；要看正文用 get_inbox_message。",
        schema: json!({
            "type": "object",
            "properties": {
                "limit": limit_schema(args::DEFAULT_LIMIT),
                "tab": {
                    "type": "string",
                    "enum": ["pending", "task", "dismissed", "all"],
                    "default": "pending",
                    "description": "按处理状态筛选，all 表示全部"
                },
                "unreadOnly": {
                    "type": "boolean",
                    "default": false,
                    "description": "只看未读"
                },
                "category": {
                    "type": "string",
                    "description": "按分类筛选，例如 mention、review_requested、mail"
                }
            },
            "additionalProperties": false
        }),
    }
}

pub(super) fn get_spec() -> ToolSpec {
    ToolSpec {
        name: "get_inbox_message",
        description: "读取一条收件箱消息：列表字段加正文（正文上限 4KB）。\
                      引用内容时要带上返回的 id。只读。",
        schema: json!({
            "type": "object",
            "properties": { "id": id_schema() },
            "required": ["id"],
            "additionalProperties": false
        }),
    }
}

pub(super) fn list(database: &Database, arguments: &Value) -> Result<String, String> {
    let limit = args::limit(arguments, args::DEFAULT_LIMIT);
    let tab = args::enum_arg::<InboxTab>(arguments, "tab", "pending、task、dismissed、all")?
        .unwrap_or_default();
    let unread_only = args::bool_arg(arguments, "unreadOnly", false);
    let category = optional_text(arguments, "category");

    let page = database
        .inbox_messages()
        .page(&InboxPageQuery {
            scope: InboxScope {
                tab,
                unread_only,
                category,
                source_id: None,
            },
            cursor: None,
            limit,
        })
        .map_err(|error| format!("读取收件箱失败：{error}"))?;

    let kinds = source_kinds(database)?;
    let items: Vec<Value> = page
        .messages
        .iter()
        .map(|message| item(message, &kinds))
        .collect();
    let count = items.len();
    let mut payload = json!({ "count": count, "items": items });
    Ok(limit::cap(&mut payload, "items"))
}

pub(super) fn get(
    database: &Database,
    arguments: &Value,
    scopes: &crate::domain::agent::DataScopes,
) -> Result<String, String> {
    let id = args::required_id(arguments)?;
    let message = database
        .inbox_messages()
        .get(&id)
        .map_err(|error| format!("读取收件箱失败：{error}"))?
        .ok_or_else(|| format!("没有找到 id 为 {id} 的收件箱消息"))?;
    let kinds = source_kinds(database)?;

    let mut payload = item(&message, &kinds);
    if scopes.email_body {
        payload["body"] = json!(message.body);
    } else {
        // 关的是全文，标题、摘要、链接仍然可见；摘要可能带正文片段，设置页要写明。
        payload["bodyOmitted"] = json!(true);
    }
    // 详情没有条目可丢：超限时压正文，保住标题、摘要与发件人。
    Ok(limit::cap_detail(&mut payload, "body"))
}

/// 列表白名单：`external_id`、`payload_json`、来源配置一律不出。
fn item(message: &InboxMessage, kinds: &HashMap<String, InboxSourceKind>) -> Value {
    json!({
        "id": message.id,
        "sourceKind": kinds
            .get(&message.source_id)
            .map(|kind| kind.as_str())
            .unwrap_or("unknown"),
        "category": message.category,
        "title": message.title,
        "summary": message.summary,
        "url": message.url,
        "actor": message.actor,
        "occurredAt": message.occurred_at,
        "readAt": message.read_at,
        "triagedAt": message.triaged_at,
        "triageOutcome": message.triage_outcome.map(|outcome| outcome.as_str()),
    })
}

fn source_kinds(database: &Database) -> Result<HashMap<String, InboxSourceKind>, String> {
    database
        .inbox_sources()
        .list()
        .map_err(|error| format!("读取收件箱来源失败：{error}"))
        .map(|sources| {
            sources
                .into_iter()
                .map(|source| (source.id, source.kind))
                .collect()
        })
}

fn optional_text(arguments: &Value, key: &str) -> Option<String> {
    arguments
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(ToOwned::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        domain::{NewInboxMessage, agent::DataScopes},
        infrastructure::agent::mcp::tools::tests::seeded,
    };

    fn seeded_inbox() -> (Database, String) {
        let database = seeded();
        let source = database.inbox_sources().ensure_manual().expect("来源");
        let outcome = database
            .inbox_messages()
            .ingest(NewInboxMessage {
                source_id: source.id,
                external_id: "EXTERNAL_ID_MUST_NOT_LEAK".into(),
                external_updated_at: None,
                category: "mail".into(),
                title: "发布通知".into(),
                summary: Some("摘要可见".into()),
                body: Some("SECRET_INBOX_BODY".into()),
                url: Some("https://example.com/mail".into()),
                actor: Some("someone@example.com".into()),
                occurred_at: Some("2026-12-01T00:00:00.000Z".into()),
                related_kind: None,
                related_id: None,
                payload_json: Some("{\"secret\":true}".into()),
            })
            .expect("入库");
        (database, outcome.message.id)
    }

    #[test]
    fn list_returns_source_kind_and_hides_body_and_external_id() {
        let (database, _) = seeded_inbox();
        let outcome = super::super::call(
            Some(&database),
            &DataScopes::default(),
            "list_inbox",
            &json!({}),
        );
        assert!(!outcome.is_error, "{}", outcome.text);
        assert!(!outcome.text.contains("SECRET_INBOX_BODY"));
        assert!(!outcome.text.contains("EXTERNAL_ID_MUST_NOT_LEAK"));
        let payload: Value = serde_json::from_str(&outcome.text).expect("合法 JSON");
        assert_eq!(payload["items"][0]["sourceKind"], "manual");
        assert_eq!(payload["items"][0]["title"], "发布通知");
        assert_eq!(payload["items"][0]["triageOutcome"], Value::Null);
    }

    #[test]
    fn get_returns_body_while_email_body_is_enabled() {
        let (database, id) = seeded_inbox();
        let outcome = super::super::call(
            Some(&database),
            &DataScopes::default(),
            "get_inbox_message",
            &json!({ "id": id }),
        );
        assert!(!outcome.is_error, "{}", outcome.text);
        let payload: Value = serde_json::from_str(&outcome.text).expect("合法 JSON");
        assert_eq!(payload["body"], "SECRET_INBOX_BODY");
        assert_eq!(payload["sourceKind"], "manual");
    }

    #[test]
    fn get_replaces_body_with_omitted_flag_when_email_body_is_off() {
        let (database, id) = seeded_inbox();
        let scopes = DataScopes {
            email_body: false,
            ..DataScopes::default()
        };
        let outcome = super::super::call(
            Some(&database),
            &scopes,
            "get_inbox_message",
            &json!({ "id": id }),
        );
        assert!(!outcome.is_error, "{}", outcome.text);
        assert!(!outcome.text.contains("SECRET_INBOX_BODY"));
        let payload: Value = serde_json::from_str(&outcome.text).expect("合法 JSON");
        assert_eq!(payload["bodyOmitted"], true);
        assert!(payload.get("body").is_none());
        assert_eq!(payload["title"], "发布通知");
    }

    #[test]
    fn bad_tab_is_rejected() {
        let (database, _) = seeded_inbox();
        let outcome = super::super::call(
            Some(&database),
            &DataScopes::default(),
            "list_inbox",
            &json!({ "tab": "later" }),
        );
        assert!(outcome.is_error);
        assert!(outcome.text.contains("tab 必须是"));
    }
}
