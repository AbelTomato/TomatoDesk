use rusqlite::params;
use serde_json::{Map, Value, json};

use crate::{
    domain::agent::DataScopes,
    infrastructure::{agent::mcp::limit, db::Database},
};

use super::{ToolSpec, args, limit_schema};

pub(super) fn spec() -> ToolSpec {
    ToolSpec {
        name: "get_recent_activity",
        description: "读取最近一段时间内发生的事：随记创建/更新、待办创建/更新/完成、\
                      收件箱收到消息、仓库同步完成。返回时间点、各域条数与条目列表。只读。",
        schema: json!({
            "type": "object",
            "properties": {
                "hours": {
                    "type": "integer",
                    "minimum": 1,
                    "maximum": args::MAX_HOURS,
                    "default": args::DEFAULT_HOURS,
                    "description": "回看多少小时"
                },
                "limit": limit_schema(args::DEFAULT_LIMIT)
            },
            "additionalProperties": false
        }),
    }
}

pub(super) fn run(
    database: &Database,
    scopes: &DataScopes,
    arguments: &Value,
) -> Result<String, String> {
    let hours = args::hours(arguments);
    let limit = args::limit(arguments, args::DEFAULT_LIMIT);

    let (since, mut entries) = database
        .read(|connection| {
            let since: String = connection.query_row(
                "SELECT strftime('%Y-%m-%dT%H:%M:%fZ','now', ?1)",
                [format!("-{hours} hours")],
                |row| row.get(0),
            )?;

            let mut entries: Vec<(String, Value)> = Vec::new();
            if scopes.captures {
                let mut statement = connection.prepare(
                    "SELECT id,
                            COALESCE(NULLIF(title, ''), NULLIF(summary, ''), url, '随记'),
                            CASE WHEN created_at >= ?1 THEN 'created' ELSE 'updated' END,
                            CASE WHEN created_at >= ?1 THEN created_at ELSE updated_at END
                     FROM captures
                     WHERE created_at >= ?1 OR updated_at >= ?1
                     ORDER BY 4 DESC LIMIT ?2",
                )?;
                let rows = statement.query_map(params![since, limit], |row| {
                    Ok((
                        row.get::<_, String>(3)?,
                        json!({
                            "domain": "capture",
                            "id": row.get::<_, String>(0)?,
                            "title": row.get::<_, String>(1)?,
                            "event": row.get::<_, String>(2)?,
                        }),
                    ))
                })?;
                for row in rows {
                    entries.push(row?);
                }
            }

            if scopes.tasks {
                let mut statement = connection.prepare(
                    "SELECT id, title,
                            CASE WHEN completed_at IS NOT NULL AND completed_at >= ?1 THEN 'completed'
                                 WHEN created_at >= ?1 THEN 'created' ELSE 'updated' END,
                            CASE WHEN completed_at IS NOT NULL AND completed_at >= ?1 THEN completed_at
                                 WHEN created_at >= ?1 THEN created_at ELSE updated_at END
                     FROM tasks
                     WHERE completed_at >= ?1 OR created_at >= ?1 OR updated_at >= ?1
                     ORDER BY 4 DESC LIMIT ?2",
                )?;
                let rows = statement.query_map(params![since, limit], |row| {
                    Ok((
                        row.get::<_, String>(3)?,
                        json!({
                            "domain": "task",
                            "id": row.get::<_, String>(0)?,
                            "title": row.get::<_, String>(1)?,
                            "event": row.get::<_, String>(2)?,
                        }),
                    ))
                })?;
                for row in rows {
                    entries.push(row?);
                }
            }

            if scopes.inbox {
                let mut statement = connection.prepare(
                    "SELECT id, title, occurred_at FROM inbox_messages
                     WHERE occurred_at >= ?1 ORDER BY occurred_at DESC LIMIT ?2",
                )?;
                let rows = statement.query_map(params![since, limit], |row| {
                    Ok((
                        row.get::<_, String>(2)?,
                        json!({
                            "domain": "inbox",
                            "id": row.get::<_, String>(0)?,
                            "title": row.get::<_, String>(1)?,
                            "event": "received",
                        }),
                    ))
                })?;
                for row in rows {
                    entries.push(row?);
                }
            }

            if scopes.repos {
                let mut statement = connection.prepare(
                    "SELECT id, owner || '/' || name, last_synced_at FROM github_repos
                     WHERE last_synced_at >= ?1
                     ORDER BY last_synced_at DESC LIMIT ?2",
                )?;
                let rows = statement.query_map(params![since, limit], |row| {
                    Ok((
                        row.get::<_, String>(2)?,
                        json!({
                            "domain": "repo",
                            "id": row.get::<_, String>(0)?,
                            "title": row.get::<_, String>(1)?,
                            "event": "synced",
                        }),
                    ))
                })?;
                for row in rows {
                    entries.push(row?);
                }
            }

            Ok((since, entries))
        })
        .map_err(|error| format!("读取最近活动失败：{error}"))?;

    // 各域按时间倒序取回后合并：整体再按时间倒序，截到 limit。
    entries.sort_by(|left, right| right.0.cmp(&left.0));
    entries.truncate(limit as usize);

    let mut counts = Map::new();
    let mut items = Vec::with_capacity(entries.len());
    for (at, mut item) in entries {
        let domain = item["domain"].as_str().unwrap_or_default().to_owned();
        let count = counts.entry(domain).or_insert_with(|| json!(0));
        if let Some(value) = count.as_i64() {
            *count = json!(value + 1);
        }
        item["at"] = json!(at);
        items.push(item);
    }

    let mut payload = json!({
        "since": since,
        "counts": Value::Object(counts),
        "items": items,
    });
    Ok(limit::cap(&mut payload, "items"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::infrastructure::agent::mcp::tools::tests::seeded;

    fn payload(scopes: &DataScopes) -> Value {
        let database = seeded();
        let outcome =
            super::super::call(Some(&database), scopes, "get_recent_activity", &json!({}));
        assert!(!outcome.is_error, "{}", outcome.text);
        serde_json::from_str(&outcome.text).expect("合法 JSON")
    }

    #[test]
    fn recent_captures_and_tasks_are_merged() {
        let payload = payload(&DataScopes::default());
        assert!(payload["since"].as_str().is_some_and(|s| s.ends_with('Z')));
        assert_eq!(payload["counts"]["capture"], 1);
        assert_eq!(payload["counts"]["task"], 1);
        let items = payload["items"].as_array().expect("items");
        assert_eq!(items.len(), 2);
        for item in items {
            assert!(item["at"].as_str().is_some_and(|s| s.ends_with('Z')));
        }
    }

    #[test]
    fn disabled_domains_are_skipped() {
        let scopes = DataScopes {
            captures: false,
            tasks: false,
            ..DataScopes::default()
        };
        let payload = payload(&scopes);
        assert!(payload["counts"].get("capture").is_none());
        assert!(payload["counts"].get("task").is_none());
        assert_eq!(payload["items"].as_array().expect("items").len(), 0);
    }

    #[test]
    fn hours_are_clamped_into_range() {
        let database = seeded();
        let outcome = super::super::call(
            Some(&database),
            &DataScopes::default(),
            "get_recent_activity",
            &json!({ "hours": 9999 }),
        );
        assert!(!outcome.is_error, "{}", outcome.text);
    }
}
