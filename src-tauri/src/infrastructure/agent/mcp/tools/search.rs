use rusqlite::params;
use serde_json::{Value, json};

use crate::{
    domain::agent::DataScopes,
    infrastructure::{agent::mcp::limit, db::Database},
};

use super::{ToolSpec, args, limit_schema, overview::capture_item};

pub(super) fn spec() -> ToolSpec {
    ToolSpec {
        name: "search_workstation",
        description: "在工作站里按关键词检索随记、待办与收件箱（标题、摘要、备注）。\
                      返回结果带具体 id，引用某条内容时必须带上 id。只读。\
                      关键词用空格分隔表示多个词都要匹配。",
        schema: json!({
            "type": "object",
            "properties": {
                "query": {
                    "type": "string",
                    "description": "关键词，空格分隔多个词"
                },
                "limit": limit_schema(args::DEFAULT_LIMIT)
            },
            "required": ["query"],
            "additionalProperties": false
        }),
    }
}

pub(super) fn run(
    database: &Database,
    scopes: &DataScopes,
    arguments: &Value,
) -> Result<String, String> {
    let query = args::required_query(arguments)?;
    let query = query.trim();
    if query.is_empty() {
        return Err("query 不能为空".into());
    }
    let limit = args::limit(arguments, args::DEFAULT_LIMIT);

    let mut items: Vec<Value> = Vec::new();
    let mut counts = serde_json::Map::new();

    if scopes.captures {
        // 随记走 FTS5（复用仓储，索引与分词规则与应用内检索一致）。
        let captures = database
            .captures()
            .search(query)
            .map_err(|error| format!("检索随记失败：{error}"))?;
        let found: Vec<Value> = captures
            .iter()
            .take(limit as usize)
            .map(capture_item)
            .collect();
        counts.insert("captures".into(), json!(found.len()));
        items.extend(found);
    }

    let pattern = like_pattern(query);

    if scopes.tasks {
        let tasks = database
            .read(|connection| {
                let mut statement = connection.prepare(
                    "SELECT id, title, status, updated_at FROM tasks \
                     WHERE title LIKE ?1 ESCAPE '\\' OR COALESCE(note, '') LIKE ?1 ESCAPE '\\' \
                     ORDER BY updated_at DESC LIMIT ?2",
                )?;
                let rows = statement.query_map(params![pattern, limit], |row| {
                    Ok(json!({
                        "domain": "task",
                        "id": row.get::<_, String>(0)?,
                        "title": row.get::<_, String>(1)?,
                        "status": row.get::<_, String>(2)?,
                        "updated_at": row.get::<_, String>(3)?,
                    }))
                })?;
                let mut items = Vec::new();
                for row in rows {
                    items.push(row?);
                }
                Ok(items)
            })
            .map_err(|error| format!("检索待办失败：{error}"))?;
        counts.insert("tasks".into(), json!(tasks.len()));
        items.extend(tasks);
    }

    if scopes.inbox {
        let inbox = database
            .read(|connection| {
                // 只查标题与摘要，不查 body：检索命中正文会把大段内容直接塞进上下文。
                let mut statement = connection.prepare(
                    "SELECT id, title, category, actor, occurred_at FROM inbox_messages \
                     WHERE title LIKE ?1 ESCAPE '\\' OR COALESCE(summary, '') LIKE ?1 ESCAPE '\\' \
                     ORDER BY occurred_at DESC LIMIT ?2",
                )?;
                let rows = statement.query_map(params![pattern, limit], |row| {
                    Ok(json!({
                        "domain": "inbox",
                        "id": row.get::<_, String>(0)?,
                        "title": row.get::<_, String>(1)?,
                        "category": row.get::<_, String>(2)?,
                        "actor": row.get::<_, Option<String>>(3)?,
                        "occurred_at": row.get::<_, String>(4)?,
                    }))
                })?;
                let mut items = Vec::new();
                for row in rows {
                    items.push(row?);
                }
                Ok(items)
            })
            .map_err(|error| format!("检索收件箱失败：{error}"))?;
        counts.insert("inbox".into(), json!(inbox.len()));
        items.extend(inbox);
    }

    let total = items.len();
    let mut payload = json!({
        "query": query,
        "counts": Value::Object(counts),
        "total": total,
        "items": items,
    });
    Ok(limit::cap(&mut payload, "items"))
}

/// `LIKE` 的通配符要转义，否则用户搜 `100%` 会匹配到一切。
fn like_pattern(query: &str) -> String {
    let escaped = query
        .replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_");
    format!("%{escaped}%")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::infrastructure::agent::mcp::tools::tests::seeded;

    #[test]
    fn search_finds_captures_and_tasks_with_ids() {
        let database = seeded();
        // 随记走 FTS5，分词按整词匹配（与应用内搜索一致）：中文不切词，
        // 所以查询要写到词一级，搜单字「周」不会命中「周会纪要」。
        let captures = super::super::call(
            Some(&database),
            &DataScopes::default(),
            "search_workstation",
            &json!({ "query": "周会纪要" }),
        );
        assert!(!captures.is_error, "{}", captures.text);
        let payload: Value = serde_json::from_str(&captures.text).expect("合法 JSON");
        let items = payload["items"].as_array().expect("items");
        assert_eq!(payload["counts"]["captures"], 1);
        assert_eq!(items[0]["domain"], "capture");
        assert!(items[0]["id"].as_str().is_some_and(|id| !id.is_empty()));

        let tasks = super::super::call(
            Some(&database),
            &DataScopes::default(),
            "search_workstation",
            &json!({ "query": "周报" }),
        );
        let payload: Value = serde_json::from_str(&tasks.text).expect("合法 JSON");
        let items = payload["items"].as_array().expect("items");
        assert_eq!(payload["counts"]["tasks"], 1);
        assert_eq!(items[0]["domain"], "task");
        assert_eq!(items[0]["title"], "写周报");
    }

    #[test]
    fn disabled_domains_are_not_searched() {
        let database = seeded();
        let scopes = DataScopes {
            captures: false,
            tasks: false,
            ..DataScopes::default()
        };
        let outcome = super::super::call(
            Some(&database),
            &scopes,
            "search_workstation",
            &json!({ "query": "周报" }),
        );
        assert!(!outcome.is_error, "{}", outcome.text);
        let payload: Value = serde_json::from_str(&outcome.text).expect("合法 JSON");
        assert!(payload["counts"].get("captures").is_none());
        assert!(payload["counts"].get("tasks").is_none());
        assert_eq!(payload["total"], 0);
    }

    #[test]
    fn body_text_never_reaches_the_model() {
        let database = seeded();
        let outcome = super::super::call(
            Some(&database),
            &DataScopes::default(),
            "search_workstation",
            &json!({ "query": "周会" }),
        );
        assert!(!outcome.is_error, "{}", outcome.text);
        assert!(!outcome.text.contains("SECRET_BODY_SHOULD_NOT_LEAK"));
    }

    #[test]
    fn like_pattern_escapes_wildcards() {
        assert_eq!(like_pattern("100%"), "%100\\%%");
        assert_eq!(like_pattern("a_b"), "%a\\_b%");
        assert_eq!(like_pattern("c:\\x"), "%c:\\\\x%");
    }

    #[test]
    fn blank_query_is_rejected() {
        let database = seeded();
        let outcome = super::super::call(
            Some(&database),
            &DataScopes::default(),
            "search_workstation",
            &json!({ "query": "   " }),
        );
        assert!(outcome.is_error);
    }
}
