use serde_json::{Value, json};

use crate::{
    domain::ThreadDetail,
    infrastructure::{agent::mcp::limit, db::Database},
};

use super::{ToolSpec, args, id_schema, limit_schema};

/// 详情里最多带多少条评论：再多就挤掉正文，让 Agent 去 GitHub 看。
const MAX_COMMENTS: usize = 20;

pub(super) fn list_spec() -> ToolSpec {
    ToolSpec {
        name: "list_repos",
        description: "列出已关注的 GitHub 仓库：描述、语言、星数、未关闭 PR / Issue 数、\
                      待我评审数、Release 与随记数、最近同步时间。只读。",
        schema: json!({
            "type": "object",
            "properties": {
                "limit": limit_schema(args::REPO_DEFAULT_LIMIT)
            },
            "additionalProperties": false
        }),
    }
}

pub(super) fn get_spec() -> ToolSpec {
    ToolSpec {
        name: "get_thread",
        description: "读取一个 GitHub Issue 或 PR：标题、状态、作者、摘要、正文（上限 4KB）\
                      与最近 20 条评论。引用内容时要带上返回的 id。只读。",
        schema: json!({
            "type": "object",
            "properties": { "id": id_schema() },
            "required": ["id"],
            "additionalProperties": false
        }),
    }
}

pub(super) fn list(database: &Database, arguments: &Value) -> Result<String, String> {
    let limit = args::limit(arguments, args::REPO_DEFAULT_LIMIT);
    let summaries = database
        .github_repos()
        .list_summaries()
        .map_err(|error| format!("读取仓库失败：{error}"))?;

    let items: Vec<Value> = summaries
        .iter()
        .take(limit as usize)
        .map(|repo| {
            json!({
                "id": repo.id,
                "owner": repo.owner,
                "name": repo.name,
                "description": repo.description,
                "language": repo.language,
                "stars": repo.stars,
                "openPullRequests": repo.open_pull_requests,
                "openIssues": repo.open_issues,
                "reviews": repo.reviews,
                "releases": repo.releases,
                "captures": repo.captures,
                "enabled": repo.enabled,
                "lastSyncedAt": repo.last_synced_at,
            })
        })
        .collect();
    let count = items.len();
    let mut payload = json!({ "count": count, "items": items });
    Ok(limit::cap(&mut payload, "items"))
}

pub(super) fn get(database: &Database, arguments: &Value) -> Result<String, String> {
    let id = args::required_id(arguments)?;
    let detail: ThreadDetail = database
        .github_threads()
        .get(&id)
        .map_err(|error| format!("读取线程失败：{error}"))?
        .ok_or_else(|| format!("没有找到 id 为 {id} 的线程"))?;

    let omitted = detail.comments.len().saturating_sub(MAX_COMMENTS);
    let comments: Vec<Value> = detail
        .comments
        .iter()
        .skip(omitted)
        .map(|comment| {
            json!({
                "author": comment.author,
                "body": comment.body,
                "url": comment.url,
                "createdAt": comment.created_at,
            })
        })
        .collect();

    let summary = &detail.summary;
    let mut payload = json!({
        "id": summary.id,
        "repoId": summary.repo_id,
        "kind": summary.kind.as_str(),
        "number": summary.number,
        "title": summary.title,
        "state": summary.state.as_str(),
        "author": summary.author,
        "url": summary.url,
        "summary": summary.summary,
        "body": detail.body,
        "commentCount": summary.comment_count,
        "commentsOmitted": omitted,
        "comments": comments,
        "createdAt": summary.created_at,
        "updatedAt": summary.updated_at,
        "closedAt": summary.closed_at,
        "mergedAt": summary.merged_at,
        "commentsSyncedAt": detail.comments_synced_at,
    });
    Ok(limit::cap(&mut payload, "comments"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        domain::{GithubThread, GithubThreadComment, ThreadKind, ThreadState, agent::DataScopes},
        infrastructure::agent::mcp::tools::tests::seeded,
    };

    fn seeded_repo() -> (Database, String, String) {
        let database = seeded();
        let repo = database
            .github_repos()
            .create("abel", "desk")
            .expect("仓库");
        let thread = GithubThread {
            id: "thread-1".into(),
            repo_id: repo.id.clone(),
            kind: ThreadKind::PullRequest,
            number: 7,
            title: "改进数据面".into(),
            state: ThreadState::Open,
            author: Some("abel".into()),
            url: "https://github.com/abel/desk/pull/7".into(),
            body: Some("SECRET_THREAD_BODY".into()),
            summary: Some("线程摘要".into()),
            is_author: true,
            is_assigned: false,
            review_requested: false,
            reviewed: false,
            comment_count: 25,
            additions: Some(10),
            deletions: Some(2),
            changed_files: Some(3),
            created_at: "2026-11-20T00:00:00.000Z".into(),
            updated_at: "2026-12-01T00:00:00.000Z".into(),
            closed_at: None,
            merged_at: None,
            synced_at: "2026-12-01T00:00:00.000Z".into(),
        };
        database
            .github_repos()
            .apply_sync(&repo, &[thread], &[])
            .expect("写入线程");

        let comments: Vec<GithubThreadComment> = (0..25)
            .map(|index| GithubThreadComment {
                id: format!("comment-{index}"),
                thread_id: "thread-1".into(),
                github_id: index,
                author: Some("reviewer".into()),
                body: format!("评论 {index}"),
                url: format!("https://github.com/abel/desk/pull/7#issuecomment-{index}"),
                created_at: format!("2026-11-{:02}T00:00:00.000Z", index + 1),
                updated_at: format!("2026-11-{:02}T00:00:00.000Z", index + 1),
                synced_at: "2026-12-01T00:00:00.000Z".into(),
            })
            .collect();
        database
            .github_threads()
            .replace_comments("thread-1", &comments, "2026-12-01T00:00:00.000Z")
            .expect("写入评论");
        (database, repo.id, "thread-1".into())
    }

    #[test]
    fn list_returns_aggregated_counts() {
        let (database, _, _) = seeded_repo();
        let outcome = super::super::call(
            Some(&database),
            &DataScopes::default(),
            "list_repos",
            &json!({}),
        );
        assert!(!outcome.is_error, "{}", outcome.text);
        let payload: Value = serde_json::from_str(&outcome.text).expect("合法 JSON");
        assert_eq!(payload["count"], 1);
        assert_eq!(payload["items"][0]["owner"], "abel");
        assert_eq!(payload["items"][0]["openPullRequests"], 1);
        assert_eq!(payload["items"][0]["captures"], 0);
    }

    #[test]
    fn get_keeps_only_the_latest_twenty_comments() {
        let (database, _, id) = seeded_repo();
        let outcome = super::super::call(
            Some(&database),
            &DataScopes::default(),
            "get_thread",
            &json!({ "id": id }),
        );
        assert!(!outcome.is_error, "{}", outcome.text);
        let payload: Value = serde_json::from_str(&outcome.text).expect("合法 JSON");
        assert_eq!(payload["commentsOmitted"], 5);
        let comments = payload["comments"].as_array().expect("comments");
        assert_eq!(comments.len(), 20);
        assert_eq!(comments[0]["body"], "评论 5");
        assert_eq!(comments[19]["body"], "评论 24");
        assert_eq!(payload["body"], "SECRET_THREAD_BODY");
    }

    #[test]
    fn missing_thread_is_a_readable_error() {
        let (database, _, _) = seeded_repo();
        let outcome = super::super::call(
            Some(&database),
            &DataScopes::default(),
            "get_thread",
            &json!({ "id": "nope" }),
        );
        assert!(outcome.is_error);
        assert!(outcome.text.contains("没有找到 id 为 nope 的线程"));
    }
}
