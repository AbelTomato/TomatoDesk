use serde_json::{Value, json};

use crate::{
    domain::{CaptureKind, CapturePageQuery, CaptureSort, CaptureSummary},
    infrastructure::{agent::mcp::limit, db::Database},
};

use super::{ToolSpec, args, id_schema, limit_schema};

pub(super) fn list_spec() -> ToolSpec {
    ToolSpec {
        name: "list_captures",
        description: "列出随手记（笔记与链接）。默认只返回未归档的；返回 id、标题、摘要、链接、时间与标签。\
                      只读；要看正文用 get_capture。",
        schema: json!({
            "type": "object",
            "properties": {
                "limit": limit_schema(args::DEFAULT_LIMIT),
                "kind": {
                    "type": "string",
                    "enum": ["note", "link"],
                    "description": "只看笔记或链接"
                },
                "archived": {
                    "type": "boolean",
                    "default": false,
                    "description": "true 只看已归档，false 只看未归档"
                }
            },
            "additionalProperties": false
        }),
    }
}

pub(super) fn get_spec() -> ToolSpec {
    ToolSpec {
        name: "get_capture",
        description: "读取一条随手记的全文：列表字段加上备注与正文（正文上限 4KB）。\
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
    let kind = args::enum_arg::<CaptureKind>(arguments, "kind", "note、link")?;
    let archived = args::bool_arg(arguments, "archived", false);
    let page = database
        .captures()
        .page(&CapturePageQuery {
            archived: Some(archived),
            kind,
            repo_id: None,
            tag_ids: Vec::new(),
            sort: CaptureSort::Updated,
            cursor: None,
            limit,
        })
        .map_err(|error| format!("读取随记失败：{error}"))?;

    let items: Vec<Value> = page.captures.iter().map(item).collect();
    let count = items.len();
    let mut payload = json!({ "count": count, "items": items });
    Ok(limit::cap(&mut payload, "items"))
}

pub(super) fn get(database: &Database, arguments: &Value) -> Result<String, String> {
    let id = args::required_id(arguments)?;
    let capture = database
        .captures()
        .get(&id)
        .map_err(|error| format!("读取随记失败：{error}"))?
        .ok_or_else(|| format!("没有找到 id 为 {id} 的随记"))?;
    let tags = database
        .tags()
        .for_capture(&id)
        .map_err(|error| format!("读取标签失败：{error}"))?
        .into_iter()
        .map(|tag| tag.name)
        .collect::<Vec<_>>();

    let mut payload = json!({
        "id": capture.id,
        "kind": capture.kind.as_str(),
        "title": capture.title,
        "summary": capture.summary,
        "url": capture.url,
        "createdAt": capture.created_at,
        "updatedAt": capture.updated_at,
        "tags": tags,
        "archivedAt": capture.archived_at,
        "note": capture.note,
        "body": capture.body,
    });
    // 详情没有条目可丢：超限时压正文，保住 id、标题与备注。
    Ok(limit::cap_detail(&mut payload, "body"))
}

/// 列表白名单：正文（`body`）与 `payload_json` 一律不出。
fn item(capture: &CaptureSummary) -> Value {
    json!({
        "id": capture.id,
        "kind": capture.kind.as_str(),
        "title": capture.title,
        "summary": capture.summary,
        "url": capture.url,
        "createdAt": capture.created_at,
        "updatedAt": capture.updated_at,
        "tags": capture.tags.iter().map(|tag| tag.name.clone()).collect::<Vec<_>>(),
        "archivedAt": capture.archived_at,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::infrastructure::agent::mcp::tools::tests::seeded;

    #[test]
    fn list_returns_whitelisted_fields_without_body() {
        let database = seeded();
        let outcome = super::super::call(
            Some(&database),
            &crate::domain::agent::DataScopes::default(),
            "list_captures",
            &json!({}),
        );
        assert!(!outcome.is_error, "{}", outcome.text);
        assert!(!outcome.text.contains("SECRET_BODY_SHOULD_NOT_LEAK"));
        let payload: Value = serde_json::from_str(&outcome.text).expect("合法 JSON");
        assert_eq!(payload["items"][0]["title"], "周会纪要");
        assert_eq!(payload["items"][0]["kind"], "note");
    }

    #[test]
    fn get_returns_note_and_body() {
        let database = seeded();
        let list = super::super::call(
            Some(&database),
            &crate::domain::agent::DataScopes::default(),
            "list_captures",
            &json!({}),
        );
        let payload: Value = serde_json::from_str(&list.text).expect("合法 JSON");
        let id = payload["items"][0]["id"].as_str().expect("id");
        let outcome = super::super::call(
            Some(&database),
            &crate::domain::agent::DataScopes::default(),
            "get_capture",
            &json!({ "id": id }),
        );
        assert!(!outcome.is_error, "{}", outcome.text);
        let payload: Value = serde_json::from_str(&outcome.text).expect("合法 JSON");
        assert_eq!(payload["body"], "SECRET_BODY_SHOULD_NOT_LEAK");
    }

    #[test]
    fn missing_id_is_a_readable_error() {
        let database = seeded();
        let outcome = super::super::call(
            Some(&database),
            &crate::domain::agent::DataScopes::default(),
            "get_capture",
            &json!({ "id": "nope" }),
        );
        assert!(outcome.is_error);
        assert!(outcome.text.contains("没有找到 id 为 nope 的随记"));
    }

    #[test]
    fn bad_kind_is_rejected() {
        let database = seeded();
        let outcome = super::super::call(
            Some(&database),
            &crate::domain::agent::DataScopes::default(),
            "list_captures",
            &json!({ "kind": "video" }),
        );
        assert!(outcome.is_error);
        assert!(outcome.text.contains("kind 必须是"));
    }
}
