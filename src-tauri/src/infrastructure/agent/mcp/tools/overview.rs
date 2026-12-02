use rusqlite::params;
use serde_json::{Map, Value, json};

use crate::{
    domain::agent::DataScopes,
    infrastructure::{
        agent::mcp::limit,
        db::{Database, DbError},
    },
};

use super::ToolSpec;

/// 概览里带几条最近随记。
const RECENT_CAPTURES: u32 = 5;

pub(super) fn spec() -> ToolSpec {
    ToolSpec {
        name: "workstation_overview",
        description: "读取工作站的概览：随记、待办、收件箱的计数，最近 5 条随记，以及最近几次同步的状态。\
                      只读，不会修改任何内容。用户问「我最近有什么」「有多少没处理」时先用它。",
        schema: json!({
            "type": "object",
            "properties": {},
            "additionalProperties": false
        }),
    }
}

pub(super) fn run(database: &Database, scopes: &DataScopes) -> Result<String, String> {
    let counts = database
        .read(|connection| {
            let count = |sql: &str| -> Result<i64, DbError> {
                connection
                    .query_row(sql, [], |row| row.get::<_, i64>(0))
                    .map_err(DbError::from)
            };
            let mut counts = Map::new();
            if scopes.captures {
                counts.insert(
                    "captures".into(),
                    json!({
                        "active": count("SELECT COUNT(*) FROM captures WHERE archived_at IS NULL")?,
                        "total": count("SELECT COUNT(*) FROM captures")?,
                        "last_7_days": count(
                            "SELECT COUNT(*) FROM captures \
                             WHERE created_at >= strftime('%Y-%m-%dT%H:%M:%fZ','now','-7 days')"
                        )?,
                    }),
                );
            }
            if scopes.tasks {
                counts.insert(
                    "tasks".into(),
                    json!({
                        "open": count("SELECT COUNT(*) FROM tasks WHERE status = 'open'")?,
                        "done": count("SELECT COUNT(*) FROM tasks WHERE status = 'done'")?,
                    }),
                );
            }
            if scopes.inbox {
                counts.insert(
                    "inbox".into(),
                    json!({
                        "unread": count("SELECT COUNT(*) FROM inbox_messages WHERE read_at IS NULL")?,
                        "untriaged": count(
                            "SELECT COUNT(*) FROM inbox_messages WHERE triaged_at IS NULL"
                        )?,
                    }),
                );
            }
            Ok(Value::Object(counts))
        })
        .map_err(|error| format!("读取概览失败：{error}"))?;

    let mut payload = json!({ "counts": counts });

    if scopes.captures {
        let recent = database
            .read(|connection| {
                let mut statement = connection.prepare(
                    "SELECT id, kind, title, created_at FROM captures \
                     WHERE archived_at IS NULL ORDER BY updated_at DESC LIMIT ?1",
                )?;
                let rows = statement.query_map(params![RECENT_CAPTURES], |row| {
                    Ok(json!({
                        "id": row.get::<_, String>(0)?,
                        "kind": row.get::<_, String>(1)?,
                        "title": row.get::<_, Option<String>>(2)?,
                        "created_at": row.get::<_, String>(3)?,
                    }))
                })?;
                let mut items = Vec::new();
                for row in rows {
                    items.push(row?);
                }
                Ok(items)
            })
            .map_err(|error| format!("读取最近随记失败：{error}"))?;
        payload["recent_captures"] = json!(recent);
    }

    let syncs = database
        .read(|connection| {
            // 只给来源、状态与结束时间：`error` 里可能带上游返回的原文，
            // 不属于「工作站数据」，不给模型看。
            let mut statement = connection.prepare(
                "SELECT source, status, finished_at FROM sync_runs \
                 ORDER BY started_at DESC LIMIT 3",
            )?;
            let rows = statement.query_map([], |row| {
                Ok(json!({
                    "source": row.get::<_, String>(0)?,
                    "status": row.get::<_, String>(1)?,
                    "finished_at": row.get::<_, Option<String>>(2)?,
                }))
            })?;
            let mut items = Vec::new();
            for row in rows {
                items.push(row?);
            }
            Ok(items)
        })
        .map_err(|error| format!("读取同步状态失败：{error}"))?;
    payload["recent_syncs"] = json!(syncs);

    // 丢条目时优先丢随记；随记域关着时退而丢同步记录。
    let items_key = if scopes.captures {
        "recent_captures"
    } else {
        "recent_syncs"
    };
    Ok(limit::cap(&mut payload, items_key))
}

/// 概览与检索共用：随记列表项的字段白名单。
pub(super) fn capture_item(capture: &crate::domain::CaptureSummary) -> Value {
    json!({
        "domain": "capture",
        "id": capture.id,
        "kind": capture.kind.as_str(),
        "title": capture.title,
        "summary": capture.summary,
        "url": capture.url,
        "created_at": capture.created_at,
        "tags": capture.tags.iter().map(|tag| tag.name.clone()).collect::<Vec<_>>(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::infrastructure::agent::mcp::tools::tests::seeded;

    fn payload(scopes: &DataScopes) -> Value {
        let database = seeded();
        let outcome =
            super::super::call(Some(&database), scopes, "workstation_overview", &json!({}));
        assert!(!outcome.is_error, "{}", outcome.text);
        serde_json::from_str(&outcome.text).expect("合法 JSON")
    }

    #[test]
    fn overview_counts_real_rows() {
        let payload = payload(&DataScopes::default());
        assert_eq!(payload["counts"]["captures"]["active"], 1);
        assert_eq!(payload["counts"]["tasks"]["open"], 1);
        assert_eq!(payload["recent_captures"][0]["title"], "周会纪要");
        assert!(payload["recent_syncs"].is_array());
    }

    #[test]
    fn disabled_domains_drop_their_sections() {
        let scopes = DataScopes {
            captures: false,
            tasks: false,
            ..DataScopes::default()
        };
        let payload = payload(&scopes);
        assert!(payload["counts"].get("captures").is_none());
        assert!(payload["counts"].get("tasks").is_none());
        assert!(payload["counts"].get("inbox").is_some());
        assert!(payload.get("recent_captures").is_none());
    }

    #[test]
    fn body_text_never_reaches_the_model() {
        let payload = payload(&DataScopes::default());
        assert!(!payload.to_string().contains("SECRET_BODY_SHOULD_NOT_LEAK"));
    }
}
