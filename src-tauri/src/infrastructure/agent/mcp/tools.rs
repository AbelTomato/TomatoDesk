//! MCP 工具实现：只读、带字段白名单、结果有体积上限。
//!
//! 白名单是**逐字段列出**的，不是「查出来再删」：数据库里以后加一列（比如某个
//! `payload_json`），这里不会自动跟着暴露出去。这是规范 §6.3 的落地方式。
//!
//! M2 只上两个工具。工具描述挤占上下文，挂太多选错概率上升（规范 §6.2 控制数量的
//! 理由），其余八个在 M3 按 §6.5 的冻结清单补齐。

use rusqlite::params;
use serde_json::{Value, json};

use crate::{
    domain::CaptureSummary,
    infrastructure::{
        agent::mcp::limit,
        db::{Database, DbError},
    },
};

/// 一次检索最多返回多少条。参数上限与 `limit` 的默认值都在这里定。
const DEFAULT_LIMIT: u32 = 10;
const MAX_LIMIT: u32 = 50;
/// 概览里带几条最近随记。
const RECENT_CAPTURES: u32 = 5;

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
    fn ok(text: String) -> Self {
        Self {
            text,
            is_error: false,
        }
    }

    fn failed(message: impl Into<String>) -> Self {
        Self {
            text: message.into(),
            is_error: true,
        }
    }
}

pub fn specs() -> Vec<ToolSpec> {
    vec![
        ToolSpec {
            name: "workstation_overview",
            description: "读取工作站的概览：随记、待办、收件箱的计数，最近 5 条随记，以及最近几次同步的状态。\
                          只读，不会修改任何内容。用户问「我最近有什么」「有多少没处理」时先用它。",
            schema: json!({
                "type": "object",
                "properties": {},
                "additionalProperties": false
            }),
        },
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
                    "limit": {
                        "type": "integer",
                        "minimum": 1,
                        "maximum": 50,
                        "default": 10,
                        "description": "每个数据域最多返回多少条"
                    }
                },
                "required": ["query"],
                "additionalProperties": false
            }),
        },
    ]
}

/// 分派一次工具调用。
///
/// `database` 为 `None` 表示拿不到数据库（路径没传、文件不存在）。
/// 这种情况回一条可读的错误，而不是让 harness 那边超时。
pub fn call(database: Option<&Database>, name: &str, arguments: &Value) -> ToolOutcome {
    let Some(database) = database else {
        return ToolOutcome::failed(
            "工作站数据库不可用：未提供 TOMATODESK_DB_PATH，或该文件无法以只读方式打开。",
        );
    };
    match name {
        "workstation_overview" => match overview(database) {
            Ok(text) => ToolOutcome::ok(text),
            Err(message) => ToolOutcome::failed(message),
        },
        "search_workstation" => {
            let Some(query) = arguments.get("query").and_then(Value::as_str) else {
                return ToolOutcome::failed("缺少参数 query");
            };
            let limit = arguments
                .get("limit")
                .and_then(Value::as_u64)
                .map(|value| value as u32)
                .unwrap_or(DEFAULT_LIMIT)
                .clamp(1, MAX_LIMIT);
            match search(database, query, limit) {
                Ok(text) => ToolOutcome::ok(text),
                Err(message) => ToolOutcome::failed(message),
            }
        }
        other => ToolOutcome::failed(format!("未知工具：{other}")),
    }
}

fn overview(database: &Database) -> Result<String, String> {
    let counts = database
        .read(|connection| {
            let count = |sql: &str| -> Result<i64, DbError> {
                connection
                    .query_row(sql, [], |row| row.get::<_, i64>(0))
                    .map_err(DbError::from)
            };
            Ok(json!({
                "captures": {
                    "active": count("SELECT COUNT(*) FROM captures WHERE archived_at IS NULL")?,
                    "total": count("SELECT COUNT(*) FROM captures")?,
                    "last_7_days": count(
                        "SELECT COUNT(*) FROM captures \
                         WHERE created_at >= strftime('%Y-%m-%dT%H:%M:%fZ','now','-7 days')"
                    )?,
                },
                "tasks": {
                    "open": count("SELECT COUNT(*) FROM tasks WHERE status = 'open'")?,
                    "done": count("SELECT COUNT(*) FROM tasks WHERE status = 'done'")?,
                },
                "inbox": {
                    "unread": count("SELECT COUNT(*) FROM inbox_messages WHERE read_at IS NULL")?,
                    "untriaged": count(
                        "SELECT COUNT(*) FROM inbox_messages WHERE triaged_at IS NULL"
                    )?,
                },
            }))
        })
        .map_err(|error| format!("读取概览失败：{error}"))?;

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

    let mut payload = json!({
        "counts": counts,
        "recent_captures": recent,
        "recent_syncs": syncs,
    });
    Ok(limit::cap(&mut payload, "recent_captures"))
}

fn search(database: &Database, query: &str, limit: u32) -> Result<String, String> {
    let query = query.trim();
    if query.is_empty() {
        return Err("query 不能为空".into());
    }

    // 随记走 FTS5（复用仓储，索引与分词规则与应用内检索一致）。
    let captures = database
        .captures()
        .search(query)
        .map_err(|error| format!("检索随记失败：{error}"))?;
    let mut items: Vec<Value> = captures
        .iter()
        .take(limit as usize)
        .map(capture_item)
        .collect();
    let capture_count = items.len();

    let pattern = like_pattern(query);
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
    let task_count = tasks.len();
    items.extend(tasks);

    let inbox = database
        .read(|connection| {
            // 只查标题与摘要，不查 body：邮件正文默认开（规范 §6.3），
            // 但检索命中正文会把大段内容直接塞进上下文，先不做。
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
    let inbox_count = inbox.len();
    items.extend(inbox);

    let total = items.len();
    let mut payload = json!({
        "query": query,
        "counts": {
            "captures": capture_count,
            "tasks": task_count,
            "inbox": inbox_count,
        },
        "total": total,
        "items": items,
    });
    Ok(limit::cap(&mut payload, "items"))
}

/// 随记的白名单字段：id / kind / 标题 / 摘要 / 链接 / 时间 / 标签名。
/// 正文（`body`）与 `payload_json` 一律不出。
fn capture_item(capture: &CaptureSummary) -> Value {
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
    use crate::domain::{CaptureKind, EnrichState, NewCapture, NewTask};

    fn seeded() -> Database {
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
                // 正文里放一个哨兵：它绝不该出现在工具结果里。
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

    #[test]
    fn specs_cover_the_two_m2_tools() {
        let names: Vec<&str> = specs().iter().map(|spec| spec.name).collect();
        assert_eq!(names, vec!["workstation_overview", "search_workstation"]);
    }

    #[test]
    fn search_schema_requires_a_query() {
        let spec = specs()
            .into_iter()
            .find(|spec| spec.name == "search_workstation")
            .expect("工具存在");
        assert_eq!(spec.schema["required"][0], "query");
        // 上限写进 schema，模型自己就知道不要一次要 500 条。
        assert_eq!(spec.schema["properties"]["limit"]["maximum"], 50);
    }

    #[test]
    fn overview_counts_real_rows() {
        let database = seeded();
        let outcome = call(Some(&database), "workstation_overview", &json!({}));
        assert!(!outcome.is_error, "{}", outcome.text);
        let payload: Value = serde_json::from_str(&outcome.text).expect("合法 JSON");
        assert_eq!(payload["counts"]["captures"]["active"], 1);
        assert_eq!(payload["counts"]["tasks"]["open"], 1);
        assert_eq!(payload["recent_captures"][0]["title"], "周会纪要");
    }

    #[test]
    fn search_finds_captures_and_tasks_with_ids() {
        let database = seeded();
        // 随记走 FTS5，分词按整词匹配（与应用内搜索一致）：中文不切词，
        // 所以查询要写到词一级，搜单字「周」不会命中「周会纪要」。
        let captures = call(
            Some(&database),
            "search_workstation",
            &json!({"query": "周会纪要"}),
        );
        assert!(!captures.is_error, "{}", captures.text);
        let payload: Value = serde_json::from_str(&captures.text).expect("合法 JSON");
        let items = payload["items"].as_array().expect("items");
        assert_eq!(payload["counts"]["captures"], 1);
        assert_eq!(items[0]["domain"], "capture");
        assert!(items[0]["id"].as_str().is_some_and(|id| !id.is_empty()));

        // 待办与收件箱没有 FTS，走 LIKE，子串即可命中。
        let tasks = call(
            Some(&database),
            "search_workstation",
            &json!({"query": "周报"}),
        );
        let payload: Value = serde_json::from_str(&tasks.text).expect("合法 JSON");
        let items = payload["items"].as_array().expect("items");
        assert_eq!(payload["counts"]["tasks"], 1);
        assert_eq!(items[0]["domain"], "task");
        assert_eq!(items[0]["title"], "写周报");
    }

    /// 白名单的核心断言：正文不进上下文。以后有人给 `capture_item` 加字段，
    /// 这条会立刻红。
    #[test]
    fn body_text_never_reaches_the_model() {
        let database = seeded();
        for (name, arguments) in [
            ("workstation_overview", json!({})),
            ("search_workstation", json!({"query": "周会"})),
        ] {
            let outcome = call(Some(&database), name, &arguments);
            assert!(!outcome.is_error, "{}", outcome.text);
            assert!(
                !outcome.text.contains("SECRET_BODY_SHOULD_NOT_LEAK"),
                "{name} 泄漏了正文"
            );
        }
    }

    #[test]
    fn like_pattern_escapes_wildcards() {
        assert_eq!(like_pattern("100%"), "%100\\%%");
        assert_eq!(like_pattern("a_b"), "%a\\_b%");
        assert_eq!(like_pattern("c:\\x"), "%c:\\\\x%");
    }

    #[test]
    fn unknown_tool_is_an_error_result() {
        let database = seeded();
        let outcome = call(Some(&database), "delete_everything", &json!({}));
        assert!(outcome.is_error);
    }

    #[test]
    fn missing_database_is_reported_not_panicked() {
        let outcome = call(None, "workstation_overview", &json!({}));
        assert!(outcome.is_error);
        assert!(outcome.text.contains("TOMATODESK_DB_PATH"));
    }

    #[test]
    fn blank_query_is_rejected() {
        let database = seeded();
        let outcome = call(
            Some(&database),
            "search_workstation",
            &json!({"query": "   "}),
        );
        assert!(outcome.is_error);
    }

    #[test]
    fn limit_is_clamped_into_the_schema_range() {
        let database = seeded();
        // 超出上限按 50 处理，不报错：模型给了 999 不该让整轮失败。
        let outcome = call(
            Some(&database),
            "search_workstation",
            &json!({"query": "周", "limit": 999}),
        );
        assert!(!outcome.is_error, "{}", outcome.text);
    }
}
