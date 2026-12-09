use super::{Database, DbError, MANUAL_SOURCE_ID};
use crate::domain::{
    CaptureKind, CapturePage, CapturePageQuery, CaptureSort, CaptureSummary, EmailTls, EnrichState,
    GithubRelease, GithubThread, GithubThreadComment, InboxAction, InboxPageQuery, InboxRuleAction,
    InboxRuleFilter, InboxRuleForm, InboxRulePreview, InboxScope, InboxSourceKind, InboxTab,
    KeysetCursor, LabelSource, NewCapture, NewInboxMessage, NewSyncRun, NewTask, ReadBackAction,
    ReadBackErrorKind, SyncRunStatus, TaskPageQuery, TaskStatus, ThreadKind, ThreadQuery,
    ThreadRelationship, ThreadState, ThreadSummary, TriageOutcome, agent::DATA_SCOPES_KEY,
};
use crate::infrastructure::email::{EmailConfig, account_id};
use crate::infrastructure::link_label::LinkLabels;
use uuid::Uuid;

fn capture(title: &str, body: &str) -> NewCapture {
    NewCapture {
        kind: CaptureKind::Note,
        source: "manual".into(),
        url: None,
        title: Some(title.into()),
        summary: None,
        note: None,
        body: Some(body.into()),
        repo_id: None,
        label_source: None,
        enrich_state: EnrichState::Skipped,
    }
}

/// 链接记录的测试构造：标题来自哪一层由 `source` 决定。
fn link(url: &str, title: Option<&str>, summary: Option<&str>, source: LabelSource) -> NewCapture {
    NewCapture {
        kind: CaptureKind::Link,
        source: "quick_capture".into(),
        url: Some(url.into()),
        title: title.map(str::to_owned),
        summary: summary.map(str::to_owned),
        note: None,
        body: None,
        repo_id: None,
        label_source: Some(source),
        enrich_state: EnrichState::Pending,
    }
}

fn thread(repo_id: &str, number: i64, state: ThreadState) -> GithubThread {
    GithubThread {
        id: Uuid::new_v4().to_string(),
        repo_id: repo_id.into(),
        kind: ThreadKind::PullRequest,
        number,
        title: format!("PR #{number}"),
        state,
        author: Some("someone".into()),
        url: format!("https://github.com/owner/project/pull/{number}"),
        body: Some("正文".into()),
        summary: Some("正文".into()),
        is_author: false,
        is_assigned: false,
        review_requested: true,
        reviewed: false,
        comment_count: 2,
        additions: Some(10),
        deletions: Some(2),
        changed_files: Some(3),
        created_at: "2026-11-20T00:00:00Z".into(),
        updated_at: "2026-11-25T00:00:00Z".into(),
        closed_at: None,
        merged_at: None,
        synced_at: "2026-11-25T00:00:00Z".into(),
    }
}

fn release(repo_id: &str) -> GithubRelease {
    GithubRelease {
        id: Uuid::new_v4().to_string(),
        repo_id: repo_id.into(),
        tag_name: "v0.3.0".into(),
        name: Some("v0.3.0".into()),
        url: "https://github.com/owner/project/releases/tag/v0.3.0".into(),
        body: Some("发布说明".into()),
        summary: Some("发布说明".into()),
        is_draft: false,
        is_prerelease: false,
        published_at: Some("2026-11-24T00:00:00Z".into()),
        created_at: "2026-11-24T00:00:00Z".into(),
        synced_at: "2026-11-25T00:00:00Z".into(),
    }
}

#[test]
fn migrations_are_idempotent_and_captures_support_crud() {
    let db = Database::in_memory().unwrap();
    db.migrate().unwrap();
    let migration_count: i64 = db
        .with_connection(|connection| {
            Ok(
                connection.query_row("SELECT COUNT(*) FROM schema_migrations", [], |row| {
                    row.get(0)
                })?,
            )
        })
        .unwrap();
    assert_eq!(migration_count, 15);
    let captures = db.captures();
    let created = captures
        .create(capture("First title", "first body"))
        .unwrap();
    assert_eq!(captures.get(&created.id).unwrap(), Some(created.clone()));
    assert_eq!(captures.list().unwrap(), vec![created.clone()]);

    let mut changed = created.clone();
    changed.title = Some("Updated title".into());
    captures.update(&changed).unwrap();
    let updated = captures.get(&created.id).unwrap().unwrap();
    assert_eq!(updated.title.as_deref(), Some("Updated title"));
    assert_eq!(updated.archived_at, None);

    assert!(captures.delete(&created.id).unwrap());
    assert_eq!(captures.get(&created.id).unwrap(), None);
    assert!(!captures.delete(&created.id).unwrap());
}

#[test]
fn a_brand_new_database_reports_no_upgrade() {
    // 全新安装时 `applied` 是空的：只是把 schema 建出来，既没有「旧版本」也没有备份，
    // 界面因此不该弹「数据已更新到新版本，旧版本已自动备份」（T10 空库首启实测撞到）。
    let temp_dir = std::env::temp_dir().join(format!("tomatodesk-db-{}", Uuid::new_v4()));
    let database_path = temp_dir.join("tomatodesk.sqlite3");
    let db = Database::open(&database_path).unwrap();
    assert_eq!(db.migrated_to(), None, "fresh install is not an upgrade");
    assert_eq!(db.migration_message(), None);
    drop(db);
    std::fs::remove_dir_all(temp_dir).unwrap();
}

#[test]
fn database_creates_parent_directories_and_persists_captures() {
    let temp_dir = std::env::temp_dir().join(format!("tomatodesk-db-{}", Uuid::new_v4()));
    let database_path = temp_dir.join("nested/tomatodesk.sqlite3");
    let db = Database::open(&database_path).unwrap();
    assert_eq!(db.path(), Some(database_path.as_path()));
    let created = db
        .captures()
        .create(capture("Persistent", "survives reopen"))
        .unwrap();
    drop(db);

    let reopened = Database::open(&database_path).unwrap();
    assert_eq!(reopened.captures().get(&created.id).unwrap(), Some(created));
    assert_eq!(
        reopened.migrated_to(),
        None,
        "a second open has nothing to migrate"
    );
    drop(reopened);
    std::fs::remove_dir_all(temp_dir).unwrap();
}

#[test]
fn fts_tracks_capture_insert_update_and_delete() {
    let db = Database::in_memory().unwrap();
    let captures = db.captures();
    let created = captures
        .create(capture("Rust handbook", "keep this body searchable"))
        .unwrap();
    assert_eq!(captures.search("handbook").unwrap().len(), 1);
    assert_eq!(captures.search("searchable").unwrap().len(), 1);

    let mut changed = created.clone();
    changed.title = Some("SQLite guide".into());
    changed.body = Some("updated searchable content".into());
    captures.update(&changed).unwrap();
    assert!(captures.search("handbook").unwrap().is_empty());
    assert_eq!(captures.search("SQLite").unwrap()[0].id, created.id);
    assert_eq!(
        captures.get(&created.id).unwrap().unwrap().body.as_deref(),
        Some("updated searchable content")
    );

    captures.delete(&created.id).unwrap();
    assert!(captures.search("SQLite").unwrap().is_empty());
}

#[test]
fn source_upgrade_keeps_user_edits_and_list_order() {
    let db = Database::in_memory().unwrap();
    let captures = db.captures();
    let created = captures
        .create(link(
            "https://example.com/posts/hello",
            Some("posts / hello · example.com"),
            Some("example.com · posts / hello"),
            LabelSource::Url,
        ))
        .unwrap();

    let labels = LinkLabels {
        title: "Hello World".into(),
        summary: "example.com — 摘要".into(),
    };
    // URL 推导 → 网页元数据：来源更高，整条替换。
    assert!(
        captures
            .upgrade_link_labels(&created.id, &labels, LabelSource::HttpMeta, false)
            .unwrap()
    );
    let updated = captures.get(&created.id).unwrap().unwrap();
    assert_eq!(updated.title.as_deref(), Some("Hello World"));
    assert_eq!(updated.label_source, Some(LabelSource::HttpMeta));
    // 补全只写标签：地址是用户的输入，不能被落地页（登录页 / 站点首页）盖掉。
    assert_eq!(
        updated.url.as_deref(),
        Some("https://example.com/posts/hello")
    );
    // 补全不改变列表排序依据，否则旧记录会被顶到顶部。
    assert_eq!(updated.updated_at, created.updated_at);

    // 用户手动改标题后归 manual，后台再抓到更好的来源也不能覆盖。
    let mut edited = updated.clone();
    edited.title = Some("我自己的标题".into());
    edited.label_source = Some(LabelSource::Manual);
    captures.update(&edited).unwrap();
    let second = LinkLabels {
        title: "Hello World Again".into(),
        summary: "再次抓到的摘要".into(),
    };
    assert!(
        !captures
            .upgrade_link_labels(&created.id, &second, LabelSource::Webview, false)
            .unwrap()
    );
    let after = captures.get(&created.id).unwrap().unwrap();
    assert_eq!(after.title.as_deref(), Some("我自己的标题"));
    assert_eq!(after.label_source, Some(LabelSource::Manual));
}

/// 旧记录可能没有标题和摘要：来源升级要能把这些空字段补上。
#[test]
fn source_upgrade_fills_empty_labels() {
    let db = Database::in_memory().unwrap();
    let captures = db.captures();
    let created = captures
        .create(link("https://example.com/a", None, None, LabelSource::Url))
        .unwrap();

    let labels = LinkLabels {
        title: "a · example.com".into(),
        summary: "example.com · a".into(),
    };
    assert!(
        captures
            .upgrade_link_labels(&created.id, &labels, LabelSource::Webview, false)
            .unwrap()
    );
    assert_eq!(
        captures.get(&created.id).unwrap().unwrap().title.as_deref(),
        Some("a · example.com")
    );
}

/// `manual` 免疫：无论新来源多高都不能覆盖。
#[test]
fn manual_labels_are_never_replaced() {
    let db = Database::in_memory().unwrap();
    let captures = db.captures();
    let created = captures
        .create(link(
            "https://example.com/manual",
            Some("我自己写的"),
            Some("摘要"),
            LabelSource::Manual,
        ))
        .unwrap();

    let labels = LinkLabels {
        title: "抓到的标题".into(),
        summary: "抓到的摘要".into(),
    };
    assert!(
        !captures
            .upgrade_link_labels(&created.id, &labels, LabelSource::Webview, true)
            .unwrap()
    );
    assert_eq!(
        captures.get(&created.id).unwrap().unwrap().title.as_deref(),
        Some("我自己写的")
    );
}

#[test]
fn backfill_scan_finds_links_with_missing_labels_only() {
    let db = Database::in_memory().unwrap();
    let captures = db.captures();
    let blank = captures
        .create(link(
            "https://example.com/a",
            None,
            Some("   "),
            LabelSource::Url,
        ))
        .unwrap();
    captures
        .create(link(
            "https://example.com/b",
            Some("已有标题"),
            Some("已有摘要"),
            LabelSource::Url,
        ))
        .unwrap();
    // 普通笔记没有 URL，标题为空也不在回填范围内。
    captures.create(capture("", "笔记正文")).unwrap();

    // 同来源的完整记录不该被重复处理。
    let rows = captures
        .list_link_label_candidates(LabelSource::Url, false, None)
        .unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].id, blank.id);
    // 纯空白摘要也算缺失；limit 只影响本次扫描量。
    assert_eq!(
        captures
            .list_link_label_candidates(LabelSource::Url, false, Some(1))
            .unwrap()
            .len(),
        1
    );
    // 更高的来源可以升级所有链接，包括已有完整标签的记录。
    assert_eq!(
        captures
            .list_link_label_candidates(LabelSource::Webview, false, None)
            .unwrap()
            .len(),
        2
    );
}

#[test]
fn backfill_fills_only_missing_sides_and_keeps_order() {
    let db = Database::in_memory().unwrap();
    let captures = db.captures();
    let created = captures
        .create(link(
            "https://example.com/posts/hello",
            // 用户已经改过标题，回填只能补空着的摘要。
            Some("我自己改的标题"),
            None,
            LabelSource::Manual,
        ))
        .unwrap();
    let labels = LinkLabels {
        title: "hello world · example.com".into(),
        summary: "example.com · posts / hello".into(),
    };

    // manual 不进候选集，但补空字段的写入本身仍只动空着的一侧。
    assert!(
        captures
            .fill_missing_link_labels(&created.id, &labels)
            .unwrap()
    );
    let filled = captures.get(&created.id).unwrap().unwrap();
    assert_eq!(filled.title.as_deref(), Some("我自己改的标题"));
    assert_eq!(filled.summary.as_deref(), Some(labels.summary.as_str()));
    // 回填不写 updated_at，旧记录不会被顶到列表顶部。
    assert_eq!(filled.updated_at, created.updated_at);
    assert!(
        !captures
            .fill_missing_link_labels(&created.id, &labels)
            .unwrap()
    );
    // 搜索索引由 AFTER UPDATE 触发器同步，不需要手动 rebuild。
    assert_eq!(captures.search("example").unwrap().len(), 1);
}

/// 补全状态要能被界面读到：失败累加、成功清零、attempted_at 落库。
#[test]
fn enrich_state_tracks_attempts_and_failures() {
    let db = Database::in_memory().unwrap();
    let captures = db.captures();
    let created = captures
        .create(link("https://example.com/x", None, None, LabelSource::Url))
        .unwrap();
    assert_eq!(created.enrich_state, EnrichState::Pending);
    assert_eq!(created.enrich_failures, 0);

    captures
        .set_enrich_state(&created.id, EnrichState::Failed)
        .unwrap();
    captures
        .set_enrich_state(&created.id, EnrichState::NeedLogin)
        .unwrap();
    let after_failures = captures.get(&created.id).unwrap().unwrap();
    assert_eq!(after_failures.enrich_state, EnrichState::NeedLogin);
    assert_eq!(after_failures.enrich_failures, 0, "need_login 不算失败");
    assert!(after_failures.enrich_attempted_at.is_some());

    captures
        .set_enrich_state(&created.id, EnrichState::Failed)
        .unwrap();
    captures
        .set_enrich_state(&created.id, EnrichState::Failed)
        .unwrap();
    assert_eq!(
        captures.get(&created.id).unwrap().unwrap().enrich_failures,
        2
    );

    captures
        .set_enrich_state(&created.id, EnrichState::Resolved)
        .unwrap();
    let resolved = captures.get(&created.id).unwrap().unwrap();
    assert_eq!(resolved.enrich_failures, 0);
    assert_eq!(resolved.enrich_state, EnrichState::Resolved);
}

/// 笔记类没有链接标签：来源为空、状态 skipped，不会进补全队列。
#[test]
fn notes_stay_out_of_the_enrich_queue() {
    let db = Database::in_memory().unwrap();
    let captures = db.captures();
    let note = captures.create(capture("标题", "正文")).unwrap();
    assert!(note.label_source.is_none());
    assert_eq!(note.enrich_state, EnrichState::Skipped);
    assert!(
        captures
            .list_link_label_candidates(LabelSource::Webview, true, None)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn tags_and_capture_tag_links_obey_foreign_keys() {
    let db = Database::in_memory().unwrap();
    let captures = db.captures();
    let tags = db.tags();
    let created = captures.create(capture("Tagged", "body")).unwrap();
    let tag = tags.create("Reading", Some("#3b82f6")).unwrap();

    tags.set_capture_tags(&created.id, std::slice::from_ref(&tag.id))
        .unwrap();
    assert_eq!(tags.for_capture(&created.id).unwrap(), vec![tag.clone()]);
    assert_eq!(tags.get(&tag.id).unwrap(), Some(tag.clone()));
    assert_eq!(tags.list().unwrap(), vec![tag.clone()]);
    assert!(
        tags.set_capture_tags("missing-capture", std::slice::from_ref(&tag.id))
            .is_err()
    );

    captures.delete(&created.id).unwrap();
    assert!(tags.for_capture(&created.id).unwrap().is_empty());
    assert!(tags.delete(&tag.id).unwrap());
}

#[test]
fn archive_many_updates_only_unique_requested_captures() {
    let db = Database::in_memory().unwrap();
    let captures = db.captures();
    let first = captures.create(capture("First", "body")).unwrap();
    let second = captures.create(capture("Second", "body")).unwrap();
    let untouched = captures.create(capture("Untouched", "body")).unwrap();

    assert_eq!(
        captures
            .set_archived_many(
                &[
                    first.id.clone(),
                    first.id.clone(),
                    second.id.clone(),
                    "missing".into()
                ],
                true,
            )
            .unwrap(),
        2
    );
    assert!(
        captures
            .get(&first.id)
            .unwrap()
            .unwrap()
            .archived_at
            .is_some()
    );
    assert!(
        captures
            .get(&second.id)
            .unwrap()
            .unwrap()
            .archived_at
            .is_some()
    );
    assert!(
        captures
            .get(&untouched.id)
            .unwrap()
            .unwrap()
            .archived_at
            .is_none()
    );

    assert_eq!(
        captures
            .set_archived_many(&[first.id.clone(), second.id.clone()], false)
            .unwrap(),
        2
    );
    assert!(
        captures
            .get(&first.id)
            .unwrap()
            .unwrap()
            .archived_at
            .is_none()
    );
    assert!(
        captures
            .get(&second.id)
            .unwrap()
            .unwrap()
            .archived_at
            .is_none()
    );
    assert_eq!(captures.set_archived_many(&[], true).unwrap(), 0);
}

/// 阶段 4：硬删除按 200 一批提交，重复与缺失的 id 不影响计数，关联标签一并清掉。
#[test]
fn delete_many_removes_requested_captures_and_cascades_tags() {
    let db = Database::in_memory().unwrap();
    let captures = db.captures();
    let tags = db.tags();
    let tag = tags.create("rust", None).unwrap();

    let mut ids = Vec::new();
    for index in 0..205 {
        let created = captures
            .create(capture(&format!("Capture {index}"), "body"))
            .unwrap();
        ids.push(created.id);
    }
    let kept = captures.create(capture("Kept", "body")).unwrap();
    tags.set_capture_tags(&ids[0], std::slice::from_ref(&tag.id))
        .unwrap();

    assert_eq!(
        captures
            .delete_many(&[
                ids[0].clone(),
                ids[0].clone(),
                ids[5].clone(),
                "missing".into()
            ])
            .unwrap(),
        2
    );
    assert_eq!(captures.get(&ids[0]).unwrap(), None);
    assert_eq!(captures.get(&ids[5]).unwrap(), None);
    assert!(tags.for_capture(&ids[0]).unwrap().is_empty());
    // 标签本身还在，只是关联随行一起清掉。
    assert_eq!(tags.get(&tag.id).unwrap(), Some(tag.clone()));
    assert_eq!(captures.get(&kept.id).unwrap(), Some(kept.clone()));
    assert_eq!(captures.delete_many(&[]).unwrap(), 0);

    // 跨分块边界的一批（204 个 id，其中一个上一步已删掉）全部清完。
    assert_eq!(captures.delete_many(&ids[1..]).unwrap(), ids.len() - 2,);
    assert_eq!(captures.counts(None).unwrap().all, 1);
}

/// 阶段 1：多标签 AND 筛选与键集分页共存，列表与搜索结果都批量回填标签。
#[test]
fn capture_pages_and_search_filter_and_backfill_tags() {
    fn sorted(mut ids: Vec<String>) -> Vec<String> {
        ids.sort();
        ids
    }

    let db = Database::in_memory().unwrap();
    let captures = db.captures();
    let tags = db.tags();
    let rust = tags.create("rust", None).unwrap();
    let design = tags.create("设计", None).unwrap();
    let sqlite = tags.create("sqlite", None).unwrap();

    // 标签组合：{rust}、{rust, 设计}、{rust, 设计, sqlite}、{}。
    let mut ids = Vec::new();
    for title in ["only rust", "rust and design", "all three", "no tags"] {
        ids.push(captures.create(capture(title, "body")).unwrap().id);
    }
    tags.set_capture_tags(&ids[0], std::slice::from_ref(&rust.id))
        .unwrap();
    tags.set_capture_tags(&ids[1], &[rust.id.clone(), design.id.clone()])
        .unwrap();
    tags.set_capture_tags(
        &ids[2],
        &[rust.id.clone(), design.id.clone(), sqlite.id.clone()],
    )
    .unwrap();

    let page_with = |tag_ids: Vec<String>, cursor: Option<KeysetCursor>, limit: u32| {
        captures
            .page(&CapturePageQuery {
                archived: None,
                kind: None,
                repo_id: None,
                tag_ids,
                sort: CaptureSort::Updated,
                cursor,
                limit,
            })
            .unwrap()
    };
    let ids_of = |page: &CapturePage| {
        page.captures
            .iter()
            .map(|capture| capture.id.clone())
            .collect::<Vec<_>>()
    };

    // 逐条 EXISTS 是 AND：单标签 3 条、双标签 2 条、三标签 1 条。
    assert_eq!(
        sorted(ids_of(&page_with(vec![rust.id.clone()], None, 50))),
        sorted(vec![ids[0].clone(), ids[1].clone(), ids[2].clone()])
    );
    assert_eq!(
        sorted(ids_of(&page_with(
            vec![rust.id.clone(), design.id.clone()],
            None,
            50
        ))),
        sorted(vec![ids[1].clone(), ids[2].clone()])
    );
    assert_eq!(
        ids_of(&page_with(
            vec![rust.id.clone(), design.id.clone(), sqlite.id.clone()],
            None,
            50
        )),
        vec![ids[2].clone()]
    );
    assert!(
        page_with(vec!["missing-tag".into()], None, 50)
            .captures
            .is_empty()
    );
    assert_eq!(
        page_with(vec![], None, 50).captures.len(),
        4,
        "空 tagIds 表示不筛标签"
    );

    // 标签在同一连接上回填，集合与 `for_capture` 一致；无标签的行保持空。
    let page = page_with(vec![], None, 50);
    let two = page.captures.iter().find(|c| c.id == ids[1]).unwrap();
    assert_eq!(
        sorted(two.tags.iter().map(|tag| tag.id.clone()).collect()),
        sorted(
            tags.for_capture(&ids[1])
                .unwrap()
                .iter()
                .map(|tag| tag.id.clone())
                .collect()
        )
    );
    assert!(
        page.captures
            .iter()
            .find(|c| c.id == ids[3])
            .unwrap()
            .tags
            .is_empty()
    );

    // AND 条件叠在 cursor 之前：两页合起来不重不漏。
    let first = page_with(vec![rust.id.clone()], None, 2);
    assert!(first.has_more);
    assert_eq!(first.captures.len(), 2);
    let cursor = KeysetCursor::parse(first.next_cursor.as_deref().unwrap()).unwrap();
    let second = page_with(vec![rust.id.clone()], Some(cursor), 2);
    assert!(!second.has_more);
    let mut walked = ids_of(&first);
    walked.extend(ids_of(&second));
    assert_eq!(walked.len(), 3);
    assert_eq!(
        walked
            .iter()
            .collect::<std::collections::HashSet<_>>()
            .len(),
        3,
        "分页不能重复或漏行"
    );

    // 搜索结果同样是 CaptureSummary，标签不能恒为空。
    let searched = captures.search("rust").unwrap();
    assert_eq!(searched.len(), 2);
    let found = searched.iter().find(|c| c.id == ids[1]).unwrap();
    assert_eq!(found.tags.len(), 2, "搜索结果也要回填标签");
}

/// 阶段 1：计数列表、撞名不自动合并、合并去重关联、删除由 FK 级联清理。
#[test]
fn tag_repository_manages_counts_rename_merge_and_cascade() {
    let db = Database::in_memory().unwrap();
    let captures = db.captures();
    let tags = db.tags();
    let rust = tags.create("rust", None).unwrap();
    let design = tags.create("设计", None).unwrap();
    let unused = tags.create("unused", None).unwrap();

    let a = captures.create(capture("A", "body")).unwrap();
    let b = captures.create(capture("B", "body")).unwrap();
    let c = captures.create(capture("C", "body")).unwrap();
    tags.set_capture_tags(&a.id, &[rust.id.clone(), design.id.clone()])
        .unwrap();
    tags.set_capture_tags(&b.id, std::slice::from_ref(&rust.id))
        .unwrap();
    tags.set_capture_tags(&c.id, std::slice::from_ref(&design.id))
        .unwrap();

    let counts = tags.list_with_counts().unwrap();
    assert_eq!(counts.len(), 3);
    assert_eq!(counts.iter().find(|t| t.id == rust.id).unwrap().count, 2);
    assert_eq!(counts.iter().find(|t| t.id == design.id).unwrap().count, 2);
    assert_eq!(counts.iter().find(|t| t.id == unused.id).unwrap().count, 0);
    assert_eq!(counts.last().unwrap().id, unused.id, "0 次标签排在最后");

    // 撞名返回 InvalidData，文案是给前端直接展示的合并提示。
    let error = tags.rename(&design.id, " RUST ").unwrap_err();
    match error {
        DbError::InvalidData(message) => assert!(
            message.contains("已存在") && message.contains("合并"),
            "unexpected message: {message}"
        ),
        other => panic!("expected InvalidData, got {other:?}"),
    }
    assert_eq!(tags.get(&design.id).unwrap().unwrap().name, "设计");
    assert_eq!(tags.rename(&design.id, "设计稿").unwrap().name, "设计稿");

    // a 同时挂两个标签：INSERT OR IGNORE 去重，合并后每条只剩一条 rust 关联。
    tags.merge(&design.id, &rust.id).unwrap();
    assert!(tags.get(&design.id).unwrap().is_none());
    for id in [&a.id, &b.id, &c.id] {
        let attached = tags.for_capture(id).unwrap();
        assert_eq!(attached.len(), 1, "每条只留一条 rust 关联");
        assert_eq!(attached[0].id, rust.id);
    }
    let counts = tags.list_with_counts().unwrap();
    assert_eq!(counts.len(), 2);
    assert_eq!(counts.iter().find(|t| t.id == rust.id).unwrap().count, 3);
    assert!(tags.merge(&unused.id, &unused.id).is_ok(), "自合并是空操作");
    assert!(matches!(
        tags.merge(&unused.id, "missing-tag"),
        Err(DbError::NotFound(_))
    ));

    // 删标签由 CASCADE 清掉关联，随手记本身不受影响。
    assert!(tags.delete(&rust.id).unwrap());
    for id in [&a.id, &b.id, &c.id] {
        assert!(tags.for_capture(id).unwrap().is_empty());
        assert!(captures.get(id).unwrap().is_some());
    }
    assert_eq!(tags.list_with_counts().unwrap().len(), 1);
    assert!(!tags.delete("missing-tag").unwrap());
}

/// 新建撞名：返回可操作的提示而不是 SQL 约束错误，库里也不会多出一行。
#[test]
fn tag_repository_rejects_duplicate_names_on_create() {
    let db = Database::in_memory().unwrap();
    let tags = db.tags();
    let created = tags.create(" Rust ", None).unwrap();
    assert_eq!(created.name, "Rust", "入库前会 trim");

    let error = tags.create("rust", None).unwrap_err();
    match error {
        DbError::InvalidData(message) => {
            assert!(message.contains("已存在"), "unexpected message: {message}")
        }
        other => panic!("expected InvalidData, got {other:?}"),
    }
    assert_eq!(tags.list().unwrap().len(), 1, "撞名不应留下多余标签");
}

/// 阶段 1：迁移 0011 的反查索引生效，按 tag_id 反查走索引而不是全表扫。
#[test]
fn capture_tags_reverse_lookup_uses_the_tag_index() {
    let db = Database::in_memory().unwrap();
    db.migrate().unwrap();
    let capture = db.captures().create(capture("indexed", "body")).unwrap();
    let tag = db.tags().create("indexed-tag", None).unwrap();
    db.tags()
        .set_capture_tags(&capture.id, std::slice::from_ref(&tag.id))
        .unwrap();

    db.with_connection(|connection| {
        let mut statement = connection
            .prepare("EXPLAIN QUERY PLAN SELECT capture_id FROM capture_tags WHERE tag_id = ?1")
            .unwrap();
        let plan = statement
            .query_map([tag.id.as_str()], |row| row.get::<_, String>(3))
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap()
            .join(" | ");
        assert!(plan.contains("capture_tags_tag"), "query plan: {plan}");
        Ok(())
    })
    .unwrap();
}

#[test]
fn repo_workspace_upserts_threads_releases_and_counts_by_relation() {
    let db = Database::in_memory().unwrap();
    let repos = db.github_repos();
    let repo = repos.create("owner", "project").unwrap();

    let mut updated = repo.clone();
    updated.description = Some("本地优先的信息收件箱".into());
    updated.language = Some("Rust".into());
    updated.readme_summary = Some("README 摘要".into());
    updated.last_synced_at = Some("2026-11-25T00:00:00Z".into());
    updated.meta_synced_at = Some("2026-11-25T00:00:00Z".into());

    let first = thread(&repo.id, 1, ThreadState::Open);
    let merged = GithubThread {
        state: ThreadState::Merged,
        review_requested: false,
        reviewed: true,
        ..thread(&repo.id, 2, ThreadState::Merged)
    };
    let release = release(&repo.id);

    let writes = repos
        .apply_sync(
            &updated,
            &[first.clone(), merged.clone()],
            std::slice::from_ref(&release),
        )
        .unwrap();
    assert_eq!(writes.threads_upserted, 2);
    assert_eq!(writes.releases_upserted, 1);

    // 同一批内容再写一次，没有任何行变化。
    let writes = repos
        .apply_sync(
            &updated,
            &[first.clone(), merged.clone()],
            std::slice::from_ref(&release),
        )
        .unwrap();
    assert_eq!(
        writes.threads_upserted, 0,
        "unchanged threads must not write"
    );
    assert_eq!(writes.releases_upserted, 0);

    // 状态变化才算变化，并且 (repo, kind, number) 不会产生重复行。
    let closed = GithubThread {
        state: ThreadState::Closed,
        ..first.clone()
    };
    let writes = repos.apply_sync(&updated, &[closed], &[]).unwrap();
    assert_eq!(writes.threads_upserted, 1);

    let page = db
        .github_threads()
        .page(&ThreadQuery {
            repo_id: repo.id.clone(),
            kind: None,
            state: None,
            relationship: None,
            cursor: None,
            limit: 10,
        })
        .unwrap();
    assert_eq!(page.threads.len(), 2);

    let reviews = db
        .github_threads()
        .page(&ThreadQuery {
            repo_id: repo.id.clone(),
            kind: Some(ThreadKind::PullRequest),
            state: None,
            relationship: Some(ThreadRelationship::Reviewed),
            cursor: None,
            limit: 10,
        })
        .unwrap();
    assert_eq!(reviews.threads.len(), 1);
    assert_eq!(reviews.threads[0].number, 2);

    let detail = repos.detail(&repo.id).unwrap().unwrap();
    assert_eq!(detail.repo.readme_summary.as_deref(), Some("README 摘要"));
    assert_eq!(
        detail.counts.open_pull_requests, 0,
        "both threads are closed"
    );
    assert_eq!(detail.counts.releases, 1);

    // 随手记可以挂到仓库下，并在详情里单独计数。
    let attached = db
        .captures()
        .create(NewCapture {
            repo_id: Some(repo.id.clone()),
            ..capture("仓库笔记", "记一条")
        })
        .unwrap();
    assert_eq!(attached.repo_id.as_deref(), Some(repo.id.as_str()));
    let captures = db
        .captures()
        .page(&CapturePageQuery {
            archived: None,
            kind: None,
            repo_id: Some(repo.id.clone()),
            tag_ids: Vec::new(),
            sort: CaptureSort::Updated,
            cursor: None,
            limit: 10,
        })
        .unwrap();
    assert_eq!(captures.captures, vec![CaptureSummary::from(&attached)]);
    assert_eq!(repos.counts(&repo.id).unwrap().captures, 1);

    assert_eq!(
        db.github_releases().list_for_repo(&repo.id).unwrap().len(),
        1
    );

    // 删除仓库会连带清掉线程与 Release，随手记保留但解除关联。
    assert!(repos.delete(&repo.id).unwrap());
    assert!(db.github_threads().get(&first.id).unwrap().is_none());
    assert!(
        db.github_releases()
            .list_for_repo(&repo.id)
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        db.captures().get(&attached.id).unwrap().unwrap().repo_id,
        None
    );
}

#[test]
fn thread_comments_are_replaced_in_order_and_cascade_with_the_thread() {
    let db = Database::in_memory().unwrap();
    let repos = db.github_repos();
    let repo = repos.create("owner", "project").unwrap();
    let pr = thread(&repo.id, 7, ThreadState::Open);
    repos
        .apply_sync(&repo, std::slice::from_ref(&pr), &[])
        .unwrap();

    let comment = |github_id: i64, created_at: &str, body: &str| GithubThreadComment {
        id: Uuid::new_v4().to_string(),
        thread_id: pr.id.clone(),
        github_id,
        author: Some("someone".into()),
        body: body.into(),
        url: format!("https://github.com/owner/project/pull/7#issuecomment-{github_id}"),
        created_at: created_at.into(),
        updated_at: created_at.into(),
        synced_at: "2026-11-25T01:00:00Z".into(),
    };

    // 传入顺序故意打乱，读出来必须按创建时间升序。
    let comments = vec![
        comment(2, "2026-11-25T00:02:00Z", "第二条"),
        comment(1, "2026-11-25T00:01:00Z", "第一条"),
    ];
    db.github_threads()
        .replace_comments(&pr.id, &comments, "2026-11-25T01:00:00Z")
        .unwrap();

    let detail = db.github_threads().get(&pr.id).unwrap().unwrap();
    assert_eq!(
        detail.comments_synced_at.as_deref(),
        Some("2026-11-25T01:00:00Z")
    );
    assert_eq!(
        detail
            .comments
            .iter()
            .map(|comment| comment.github_id)
            .collect::<Vec<_>>(),
        vec![1, 2],
        "comments are ordered by created_at"
    );

    // 再次替换：GitHub 侧删除的评论不能残留。
    db.github_threads()
        .replace_comments(
            &pr.id,
            &[comment(1, "2026-11-25T00:01:00Z", "改过的正文")],
            "2026-11-25T02:00:00Z",
        )
        .unwrap();
    let detail = db.github_threads().get(&pr.id).unwrap().unwrap();
    assert_eq!(detail.comments.len(), 1);
    assert_eq!(detail.comments[0].body, "改过的正文");

    // 删除仓库连带删除线程与评论。
    repos.delete(&repo.id).unwrap();
    let remaining: i64 = db
        .with_connection(|connection| {
            Ok(
                connection.query_row("SELECT COUNT(*) FROM github_thread_comments", [], |row| {
                    row.get(0)
                })?,
            )
        })
        .unwrap();
    assert_eq!(remaining, 0);
}

#[test]
fn thread_pages_use_keyset_cursors_without_duplicates() {
    let db = Database::in_memory().unwrap();
    let repos = db.github_repos();
    let repo = repos.create("owner", "project").unwrap();
    let mut updated = repo.clone();
    updated.last_synced_at = Some("2026-11-25T00:00:00Z".into());

    let threads = (1..=5)
        .map(|number| GithubThread {
            updated_at: format!("2026-11-2{number}T00:00:00Z"),
            ..thread(&repo.id, number, ThreadState::Open)
        })
        .collect::<Vec<_>>();
    repos.apply_sync(&updated, &threads, &[]).unwrap();

    let mut collected: Vec<ThreadSummary> = Vec::new();
    let mut cursor: Option<KeysetCursor> = None;
    loop {
        let page = db
            .github_threads()
            .page(&ThreadQuery {
                repo_id: repo.id.clone(),
                kind: None,
                state: None,
                relationship: None,
                cursor: cursor.clone(),
                limit: 2,
            })
            .unwrap();
        collected.extend(page.threads);
        match page.next_cursor {
            Some(next) if page.has_more => cursor = KeysetCursor::parse(&next),
            _ => break,
        }
    }
    assert_eq!(collected.len(), 5);
    let numbers = collected
        .iter()
        .map(|entry| entry.number)
        .collect::<Vec<_>>();
    assert_eq!(numbers, vec![5, 4, 3, 2, 1], "newest first, no duplicates");
}

#[test]
fn sync_runs_can_finish_and_list_latest() {
    let db = Database::in_memory().unwrap();
    let runs = db.sync_runs();
    let run = runs
        .create(NewSyncRun {
            source: "github".into(),
            started_at: "2026-11-24T00:00:00Z".into(),
        })
        .unwrap();
    assert_eq!(run.status, SyncRunStatus::Running);
    let mut finished = run.clone();
    finished.status = SyncRunStatus::Succeeded;
    finished.finished_at = Some("2026-11-24T00:00:03Z".into());
    runs.update(&finished).unwrap();
    assert_eq!(
        runs.get(&run.id).unwrap().unwrap().status,
        SyncRunStatus::Succeeded
    );
    assert_eq!(runs.list_latest("github", 10).unwrap().len(), 1);
}

#[test]
fn body_migration_splits_long_summaries_and_indexes_body() {
    let connection = rusqlite::Connection::open_in_memory().unwrap();
    connection
        .execute_batch(include_str!("../../../migrations/0001_initial.sql"))
        .unwrap();
    let long_summary = "alpha ".repeat(100);
    connection
        .execute(
            "INSERT INTO items(id, kind, source, summary) VALUES ('a', 'note', 'manual', ?1)",
            [&long_summary],
        )
        .unwrap();

    connection
        .execute_batch(include_str!("../../../migrations/0002_item_body.sql"))
        .unwrap();

    let (body, summary): (Option<String>, Option<String>) = connection
        .query_row(
            "SELECT body, summary FROM items WHERE id = 'a'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(body.as_deref(), Some(long_summary.as_str()));

    let summary = summary.unwrap();
    assert_eq!(
        summary.chars().count(),
        201,
        "200 characters plus an ellipsis"
    );
    assert!(summary.ends_with('…'));

    // 重建后的 FTS 覆盖正文，正文里的词也能命中。
    let hits: i64 = connection
        .query_row(
            "SELECT COUNT(*) FROM items_fts WHERE items_fts MATCH ?1",
            ["\"alpha\""],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(hits, 1);
}

#[test]
fn workspace_migration_moves_github_items_out_of_the_inbox() {
    let connection = rusqlite::Connection::open_in_memory().unwrap();
    connection
        .execute_batch(include_str!("../../../migrations/0001_initial.sql"))
        .unwrap();
    connection
        .execute_batch(include_str!("../../../migrations/0002_item_body.sql"))
        .unwrap();
    connection
        .execute_batch(
            "INSERT INTO github_repos(id, owner, name) VALUES ('repo', 'owner', 'project');
             INSERT INTO github_events(id, repo_id, source_event_id, event_type, payload_json, occurred_at)
                 VALUES ('event', 'repo', 'issue:1', 'issue', '{\"number\":1}', '2026-11-24T00:00:00Z');
             INSERT INTO items(id, kind, source, title) VALUES ('gh', 'github', 'github:owner/project', 'PR #1');
             INSERT INTO items(id, kind, source, note) VALUES ('note', 'note', 'manual', '保留');",
        )
        .unwrap();

    connection
        .execute_batch(include_str!("../../../migrations/0003_repo_workspace.sql"))
        .unwrap();

    let github_items: i64 = connection
        .query_row(
            "SELECT COUNT(*) FROM items WHERE kind = 'github'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(github_items, 0, "legacy GitHub items are removed");
    let remaining: i64 = connection
        .query_row("SELECT COUNT(*) FROM items WHERE id = 'note'", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(remaining, 1, "personal items survive");

    let legacy_events: i64 = connection
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'github_events'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(legacy_events, 0, "github_events is dropped");

    let threads: i64 = connection
        .query_row("SELECT COUNT(*) FROM github_threads", [], |row| row.get(0))
        .unwrap();
    assert_eq!(threads, 0);
    let repo_columns: i64 = connection
        .query_row(
            "SELECT COUNT(*) FROM pragma_table_info('github_repos')
             WHERE name = 'custom_description'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(repo_columns, 1);
    let item_columns: i64 = connection
        .query_row(
            "SELECT COUNT(*) FROM pragma_table_info('items') WHERE name = 'repo_id'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(item_columns, 1);
}

#[test]
fn capture_migration_maps_status_note_body_and_tags() {
    let connection = rusqlite::Connection::open_in_memory().unwrap();
    connection
        .execute_batch("PRAGMA foreign_keys = ON;")
        .unwrap();
    for migration in [
        include_str!("../../../migrations/0001_initial.sql"),
        include_str!("../../../migrations/0002_item_body.sql"),
        include_str!("../../../migrations/0003_repo_workspace.sql"),
    ] {
        connection.execute_batch(migration).unwrap();
    }
    connection
        .execute_batch(
            "INSERT INTO tags(id, name) VALUES ('tag', 'Reading');
             INSERT INTO items(id, kind, source, title, note, status)
                 VALUES ('note', 'note', 'manual', 'Note', 'searchable body', 'pending');
             INSERT INTO items(id, kind, source, url, title, summary, note, status)
                 VALUES ('link', 'link', 'clipboard', 'https://example.com', 'Link', '摘要', '备注', 'archived');
             INSERT INTO items(id, kind, source, note, status)
                 VALUES ('processed', 'note', 'manual', 'processed body', 'processed');
             INSERT INTO item_tags(item_id, tag_id) VALUES ('note', 'tag');",
        )
        .unwrap();

    connection
        .execute_batch(include_str!("../../../migrations/0005_capture_module.sql"))
        .unwrap();

    let items_table: i64 = connection
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'items'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(items_table, 0, "items is renamed to captures");
    let status_column: i64 = connection
        .query_row(
            "SELECT COUNT(*) FROM pragma_table_info('captures') WHERE name = 'status'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(status_column, 0, "status is removed");

    let (body, note, summary, archived_at): (
        Option<String>,
        Option<String>,
        Option<String>,
        Option<String>,
    ) = connection
        .query_row(
            "SELECT body, note, summary, archived_at FROM captures WHERE id = 'note'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .unwrap();
    assert_eq!(body.as_deref(), Some("searchable body"));
    assert_eq!(note, None);
    assert_eq!(summary.as_deref(), Some("searchable body"));
    assert_eq!(archived_at, None, "pending becomes active");

    let (body, note, source, archived_at): (
        Option<String>,
        Option<String>,
        String,
        Option<String>,
    ) = connection
        .query_row(
            "SELECT body, note, source, archived_at FROM captures WHERE id = 'link'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .unwrap();
    assert_eq!(body, None);
    assert_eq!(note.as_deref(), Some("备注"));
    assert_eq!(source, "quick_capture");
    assert!(archived_at.is_some(), "archived keeps its timestamp");

    let archived_at: Option<String> = connection
        .query_row(
            "SELECT archived_at FROM captures WHERE id = 'processed'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(archived_at, None, "processed becomes active");

    let fts_hits: i64 = connection
        .query_row(
            "SELECT COUNT(*) FROM captures_fts WHERE captures_fts MATCH ?1",
            ["\"searchable\""],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(fts_hits, 1, "FTS is rebuilt against captures");

    let tag_links: i64 = connection
        .query_row(
            "SELECT COUNT(*) FROM capture_tags WHERE capture_id = 'note' AND tag_id = 'tag'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(tag_links, 1, "tag links survive the rename");
}

fn new_task(title: &str, origin_kind: Option<&str>, origin_id: Option<&str>) -> NewTask {
    NewTask {
        title: title.into(),
        note: None,
        origin_kind: origin_kind.map(Into::into),
        origin_id: origin_id.map(Into::into),
    }
}

#[test]
fn task_repository_tracks_status_counts_and_completion_time() {
    let db = Database::in_memory().unwrap();
    let tasks = db.tasks();

    let first = tasks
        .create(new_task("写阶段二", Some("manual"), None))
        .unwrap();
    let second = tasks
        .create(new_task("整理文档", Some("manual"), None))
        .unwrap();
    assert_eq!(first.status, TaskStatus::Open);
    assert_eq!(first.completed_at, None);

    let page = tasks
        .page(&TaskPageQuery {
            status: None,
            cursor: None,
            limit: 50,
        })
        .unwrap();
    assert_eq!(page.tasks.len(), 2);
    assert!(!page.has_more);

    let done = tasks
        .set_status(&first.id, TaskStatus::Done)
        .unwrap()
        .unwrap();
    let completed_at = done.completed_at.clone().expect("completing stamps a time");
    let done_again = tasks
        .set_status(&first.id, TaskStatus::Done)
        .unwrap()
        .unwrap();
    assert_eq!(
        done_again.completed_at,
        Some(completed_at),
        "completing twice keeps the first completion time"
    );

    let cancelled = tasks
        .set_status(&first.id, TaskStatus::Cancelled)
        .unwrap()
        .unwrap();
    assert_eq!(cancelled.status, TaskStatus::Cancelled);
    assert_eq!(cancelled.completed_at, None, "cancelling clears completion");

    let reopened = tasks
        .set_status(&first.id, TaskStatus::Open)
        .unwrap()
        .unwrap();
    assert_eq!(reopened.status, TaskStatus::Open);
    assert_eq!(reopened.completed_at, None);

    let updated = tasks
        .update(&second.id, "整理发布说明", Some("改标题"))
        .unwrap()
        .unwrap();
    assert_eq!(updated.title, "整理发布说明");
    assert_eq!(updated.note.as_deref(), Some("改标题"));

    let counts = tasks.counts().unwrap();
    assert_eq!(
        (counts.all, counts.open, counts.done, counts.cancelled),
        (2, 2, 0, 0)
    );

    let done_page = tasks
        .page(&TaskPageQuery {
            status: Some(TaskStatus::Done),
            cursor: None,
            limit: 50,
        })
        .unwrap();
    assert!(done_page.tasks.is_empty(), "status filter runs in SQL");

    assert!(
        tasks
            .set_status("missing", TaskStatus::Done)
            .unwrap()
            .is_none()
    );
    assert!(
        tasks.create(new_task("   ", Some("manual"), None)).is_err(),
        "blank titles are rejected"
    );
}

#[test]
fn task_origin_index_allows_only_one_task_per_inbox_message() {
    let db = Database::in_memory().unwrap();
    let tasks = db.tasks();
    let origin = new_task("来自收件箱", Some("inbox"), Some("message-1"));

    let created = tasks.create(origin.clone()).unwrap();
    assert_eq!(created.origin_kind.as_deref(), Some("inbox"));
    assert!(
        tasks.create(origin).is_err(),
        "the unique index blocks a second task for the same message"
    );

    let manual = new_task("手动待办", Some("manual"), Some("message-1"));
    assert!(
        tasks.create(manual).is_ok(),
        "the unique index only covers inbox origins"
    );
}

/// 单条动作的入参：写成 `&[id.clone()]` 会被 clippy 判成多余的克隆。
fn only(id: &str) -> Vec<String> {
    vec![id.to_owned()]
}

fn inbox_message(external_id: &str, title: &str, updated_at: &str) -> NewInboxMessage {
    NewInboxMessage {
        source_id: MANUAL_SOURCE_ID.into(),
        external_id: external_id.into(),
        external_updated_at: Some(updated_at.into()),
        category: "mention".into(),
        title: title.into(),
        summary: Some("摘要".into()),
        body: None,
        url: Some(format!("https://example.com/{external_id}")),
        actor: Some("reviewer".into()),
        occurred_at: Some(updated_at.into()),
        related_kind: None,
        related_id: None,
        payload_json: None,
    }
}

/// 忽略隐含已读，远端也要收到「已读」意图；撤销要把它从队列里撤掉。
#[test]
fn dismissing_a_github_message_queues_the_remote_read_and_undo_cancels_it() {
    let db = Database::in_memory().unwrap();
    let github = db.inbox_sources().ensure_github().unwrap();
    let message = db
        .inbox_messages()
        .ingest(NewInboxMessage {
            source_id: github.id.clone(),
            ..inbox_message("9001", "被提及", "2026-11-26T01:00:00.000Z")
        })
        .unwrap()
        .message;

    crate::application::inbox::apply_action(&db, InboxAction::Dismiss, &only(&message.id)).unwrap();
    assert_eq!(
        db.inbox_read_back().remove_unread().unwrap(),
        0,
        "a dismissed message is already read, so unread cleanup keeps its remote write"
    );
    let queued = db
        .inbox_read_back()
        .due("2100-01-01T00:00:00.000Z", 10)
        .unwrap();
    assert_eq!(queued.len(), 1, "dismiss enqueues the remote read");
    assert_eq!(queued[0].message_id, message.id);

    crate::application::inbox::undo_action(&db, InboxAction::Dismiss, &only(&message.id), &[])
        .unwrap();
    assert!(
        db.inbox_read_back()
            .due("2100-01-01T00:00:00.000Z", 10)
            .unwrap()
            .is_empty(),
        "undoing a dismiss cancels the queued read"
    );
}

#[test]
fn inbox_repository_dedupes_messages_and_converts_once() {
    let db = Database::in_memory().unwrap();
    let sources = db.inbox_sources();
    let source = sources.ensure_manual().unwrap();
    assert_eq!(source.id, MANUAL_SOURCE_ID);
    assert_eq!(sources.ensure_manual().unwrap().id, source.id);
    assert_eq!(sources.list().unwrap().len(), 1, "manual source is reused");

    let messages = db.inbox_messages();
    let created = messages
        .ingest(inbox_message(
            "notice-1",
            "被 @ 了",
            "2026-11-26T01:00:00.000Z",
        ))
        .unwrap()
        .message;
    assert_eq!(created.triaged_at, None);

    let updated = messages
        .ingest(inbox_message(
            "notice-1",
            "被 @ 了（更新）",
            "2026-11-26T02:00:00.000Z",
        ))
        .unwrap()
        .message;
    assert_eq!(updated.id, created.id, "the same key updates in place");
    assert_eq!(updated.title, "被 @ 了（更新）");
    assert_eq!(messages.counts(None, None).unwrap().all, 1);

    messages.set_read(&updated.id, true).unwrap();
    let unchanged = messages
        .ingest(inbox_message(
            "notice-1",
            "被 @ 了（更新）",
            "2026-11-26T02:00:00.000Z",
        ))
        .unwrap()
        .message;
    assert!(
        unchanged.read_at.is_some(),
        "a sync without new progress keeps the message read"
    );

    let task = messages
        .apply_action(InboxAction::Task, &only(&updated.id))
        .unwrap()
        .task_ids
        .pop()
        .expect("conversion returns the created task id");
    let task = db.tasks().get(&task).unwrap().unwrap();
    assert_eq!(task.origin_id.as_deref(), Some(updated.id.as_str()));

    let triaged = messages.get(&updated.id).unwrap().unwrap();
    assert_eq!(triaged.triage_outcome, Some(TriageOutcome::Task));
    assert_eq!(triaged.triage_ref_id.as_deref(), Some(task.id.as_str()));
    assert_eq!(
        triaged.read_at, unchanged.read_at,
        "triage keeps read state"
    );

    let repeat = messages
        .apply_action(InboxAction::Task, &only(&updated.id))
        .unwrap();
    assert!(
        repeat.applied_ids.is_empty() && repeat.task_ids.is_empty() && repeat.skipped == 1,
        "a second conversion is skipped instead of creating another task"
    );
    assert_eq!(
        db.tasks().counts().unwrap().all,
        1,
        "only one task exists after a repeated conversion"
    );

    let dismissed = messages
        .ingest(inbox_message(
            "notice-2",
            "可以忽略",
            "2026-11-26T03:00:00.000Z",
        ))
        .unwrap()
        .message;
    let dismissed = messages.dismiss(&dismissed.id).unwrap().unwrap();
    assert_eq!(dismissed.triage_outcome, Some(TriageOutcome::Dismissed));
    assert!(
        dismissed.read_at.is_some(),
        "dismiss marks the message read so it stops counting as unread"
    );

    let counts = messages.counts(None, None).unwrap();
    assert_eq!(
        (counts.all, counts.pending),
        (2, 0),
        "both messages are triaged, so nothing is pending"
    );

    let refreshed = messages
        .ingest(inbox_message(
            "notice-2",
            "可以忽略（更新）",
            "2026-11-26T04:00:00.000Z",
        ))
        .unwrap()
        .message;
    assert_eq!(
        refreshed.triage_outcome,
        Some(TriageOutcome::Dismissed),
        "re-ingest does not revive a dismissed message"
    );
}

/// 状态轴：四个 Tab 各自对应一段 SQL，计数与 Tab 无关、只随来源与分类变化。
#[test]
fn inbox_scope_splits_the_tabs_and_counts_add_up() {
    let db = Database::in_memory().unwrap();
    let manual = db.inbox_sources().ensure_manual().unwrap();
    let github = db.inbox_sources().ensure_github().unwrap();
    let messages = db.inbox_messages();

    let mention = messages
        .ingest(inbox_message("axis-1", "提及", "2026-11-26T01:00:00.000Z"))
        .unwrap()
        .message;
    let dismissed = messages
        .ingest(inbox_message("axis-2", "忽略", "2026-11-26T02:00:00.000Z"))
        .unwrap()
        .message;
    let converted = messages
        .ingest(inbox_message(
            "axis-3",
            "转待办",
            "2026-11-26T03:00:00.000Z",
        ))
        .unwrap()
        .message;
    let release = messages
        .ingest(NewInboxMessage {
            source_id: github.id.clone(),
            category: "release".into(),
            ..inbox_message("axis-4", "发布", "2026-11-26T04:00:00.000Z")
        })
        .unwrap()
        .message;

    messages.dismiss(&dismissed.id).unwrap();
    messages
        .apply_action(InboxAction::Task, &only(&converted.id))
        .unwrap();
    messages.set_read(&mention.id, true).unwrap();

    let all = messages.counts(None, None).unwrap();
    assert_eq!(
        (all.all, all.pending, all.task, all.dismissed, all.unread),
        (4, 2, 1, 1, 2),
        "the three outcome buckets add up to all; dismiss and read both clear unread"
    );

    let manual_only = messages.counts(Some(&manual.id), None).unwrap();
    assert_eq!(
        (
            manual_only.all,
            manual_only.pending,
            manual_only.task,
            manual_only.dismissed,
            manual_only.unread
        ),
        (3, 1, 1, 1, 1),
        "counts follow the source filter"
    );

    let mentions = messages.counts(None, Some("mention")).unwrap();
    assert_eq!(
        (
            mentions.all,
            mentions.pending,
            mentions.task,
            mentions.dismissed
        ),
        (3, 1, 1, 1),
        "counts follow the category filter"
    );

    let page = |scope: InboxScope| {
        messages
            .page(&InboxPageQuery {
                scope,
                cursor: None,
                limit: 50,
            })
            .unwrap()
    };
    let ids = |query: &crate::domain::InboxPage| {
        query
            .messages
            .iter()
            .map(|message| message.id.clone())
            .collect::<Vec<_>>()
    };

    let pending = page(InboxScope::default());
    assert_eq!(ids(&pending), vec![release.id.clone(), mention.id.clone()]);

    let task = page(InboxScope {
        tab: InboxTab::Task,
        ..InboxScope::default()
    });
    assert_eq!(ids(&task), vec![converted.id.clone()]);

    let only_dismissed = page(InboxScope {
        tab: InboxTab::Dismissed,
        ..InboxScope::default()
    });
    assert_eq!(ids(&only_dismissed), vec![dismissed.id.clone()]);

    let unread = page(InboxScope {
        tab: InboxTab::All,
        unread_only: true,
        source_id: Some(manual.id.clone()),
        ..InboxScope::default()
    });
    assert_eq!(
        ids(&unread),
        vec![converted.id.clone()],
        "dismiss implies read; only the converted-but-unread message is left"
    );

    let everything = page(InboxScope {
        tab: InboxTab::All,
        ..InboxScope::default()
    });
    assert_eq!(
        everything.messages.len(),
        4,
        "the all tab applies no status condition"
    );
}

/// 批量动作：只统计真正改变的行，撤销回到原状态，解绑后能再次转换。
#[test]
fn inbox_actions_only_count_the_rows_they_change_and_can_be_undone() {
    let db = Database::in_memory().unwrap();
    db.inbox_sources().ensure_manual().unwrap();
    let messages = db.inbox_messages();
    let first = messages
        .ingest(inbox_message("act-1", "第一条", "2026-11-26T01:00:00.000Z"))
        .unwrap()
        .message;
    let second = messages
        .ingest(inbox_message("act-2", "第二条", "2026-11-26T02:00:00.000Z"))
        .unwrap()
        .message;

    let read = messages
        .apply_action(InboxAction::Read, &[first.id.clone(), second.id.clone()])
        .unwrap();
    assert_eq!(read.applied_ids, vec![first.id.clone(), second.id.clone()]);
    assert_eq!(read.skipped, 0);

    // 第二次标已读不改变任何行，所以不进 `applied_ids`：撤销才不会把它翻回未读。
    let again = messages
        .apply_action(InboxAction::Read, &[first.id.clone(), "missing".into()])
        .unwrap();
    assert!(again.applied_ids.is_empty());
    assert_eq!(again.skipped, 2);

    let undone = messages
        .undo_action(InboxAction::Read, &only(&first.id), &[])
        .unwrap();
    assert_eq!(undone.applied_ids, vec![first.id.clone()]);
    assert_eq!(messages.get(&first.id).unwrap().unwrap().read_at, None);

    let dismissed = messages
        .apply_action(InboxAction::Dismiss, &[first.id.clone(), second.id.clone()])
        .unwrap();
    assert_eq!(dismissed.applied_ids.len(), 2);
    assert_eq!(messages.counts(None, None).unwrap().pending, 0);

    let restored = messages
        .undo_action(
            InboxAction::Dismiss,
            &[first.id.clone(), second.id.clone()],
            &[],
        )
        .unwrap();
    assert_eq!(restored.applied_ids.len(), 2);
    assert_eq!(
        messages.counts(None, None).unwrap().pending,
        2,
        "undoing a dismissal puts both messages back to pending"
    );

    let converted = messages
        .apply_action(InboxAction::Task, &only(&first.id))
        .unwrap();
    let task_id = converted.task_ids.first().cloned().unwrap();
    assert_eq!(
        db.tasks()
            .get(&task_id)
            .unwrap()
            .unwrap()
            .origin_id
            .as_deref(),
        Some(first.id.as_str())
    );

    // 撤销「转待办」是解绑保留：待办还在，origin_id 置空，唯一索引不再拦第二次转换。
    let unbound = messages
        .undo_action(InboxAction::Task, &only(&first.id), &only(&task_id))
        .unwrap();
    assert_eq!(unbound.applied_ids, vec![first.id.clone()]);
    let task = db.tasks().get(&task_id).unwrap().unwrap();
    assert_eq!(task.origin_id, None, "the task is kept without a binding");
    assert_eq!(task.origin_kind.as_deref(), Some("inbox"));
    assert_eq!(messages.get(&first.id).unwrap().unwrap().triaged_at, None);

    let reconverted = messages
        .apply_action(InboxAction::Task, &only(&first.id))
        .unwrap();
    assert_eq!(reconverted.applied_ids, vec![first.id.clone()]);
    assert_eq!(db.tasks().counts().unwrap().all, 2);
}

/// 「选择全部 N 条」：条数对不上就一条都不改，对得上才按筛选解析 id。
#[test]
fn inbox_scope_actions_guard_on_the_expected_count() {
    let db = Database::in_memory().unwrap();
    db.inbox_sources().ensure_manual().unwrap();
    let messages = db.inbox_messages();
    for (index, category) in ["mention", "mention", "release"].iter().enumerate() {
        let _ = messages
            .ingest(NewInboxMessage {
                category: (*category).into(),
                ..inbox_message(
                    &format!("scope-{index}"),
                    &format!("消息 {index}"),
                    &format!("2026-11-26T0{index}:00:00.000Z"),
                )
            })
            .unwrap();
    }
    let scope = InboxScope::default();
    assert_eq!(messages.count_scope(&scope).unwrap(), 3);

    let stale = messages
        .apply_action_scope(InboxAction::Dismiss, &scope, 2)
        .unwrap();
    assert_eq!(stale.stale_count, Some(3));
    assert!(stale.applied_ids.is_empty());
    assert_eq!(
        messages.counts(None, None).unwrap().pending,
        3,
        "a stale count changes nothing"
    );

    let applied = messages
        .apply_action_scope(InboxAction::Dismiss, &scope, 3)
        .unwrap();
    assert_eq!(applied.applied_ids.len(), 3);
    assert_eq!(applied.stale_count, None);
    assert_eq!(messages.counts(None, None).unwrap().dismissed, 3);

    // 筛选到这个分类已经没有行了：确认时说是 3 条，实际 0 条，仍然一条都不改。
    let empty_scope = InboxScope {
        category: Some("mail".into()),
        ..InboxScope::default()
    };
    let empty = messages
        .apply_action_scope(InboxAction::Read, &empty_scope, 3)
        .unwrap();
    assert_eq!(empty.stale_count, Some(0));
}

/// 老用户的库停在 v5：打开时必须补上 0006 / 0007，而不是要求重建。
#[test]
fn opening_a_v5_database_applies_the_task_and_inbox_migrations() {
    let temp_dir = std::env::temp_dir().join(format!("tomatodesk-v5-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&temp_dir).unwrap();
    let database_path = temp_dir.join("tomatodesk.sqlite3");

    {
        let connection = rusqlite::Connection::open(&database_path).unwrap();
        connection
            .execute_batch(
                "CREATE TABLE schema_migrations (
                     version INTEGER PRIMARY KEY,
                     name TEXT NOT NULL,
                     applied_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
                 );",
            )
            .unwrap();
        for sql in [
            include_str!("../../../migrations/0001_initial.sql"),
            include_str!("../../../migrations/0002_item_body.sql"),
            include_str!("../../../migrations/0003_repo_workspace.sql"),
            include_str!("../../../migrations/0004_thread_comments.sql"),
            include_str!("../../../migrations/0005_capture_module.sql"),
        ] {
            connection.execute_batch(sql).unwrap();
        }
        for (version, name) in [
            (1, "initial_schema"),
            (2, "item_body"),
            (3, "repo_workspace"),
            (4, "thread_comments"),
            (5, "capture_module"),
        ] {
            connection
                .execute(
                    "INSERT INTO schema_migrations(version, name) VALUES (?1, ?2)",
                    (version, name),
                )
                .unwrap();
        }
    }

    let database = Database::open(&database_path).unwrap();
    assert_eq!(
        database.migrated_to(),
        Some(15),
        "opening a v5 database lands on the latest version"
    );
    assert_eq!(database.tasks().counts().unwrap().all, 0);
    assert!(database.inbox_sources().list().unwrap().is_empty());
    let created = database
        .tasks()
        .create(new_task("升级后的第一条待办", Some("manual"), None))
        .unwrap();
    assert_eq!(created.status, TaskStatus::Open);
    drop(database);

    let reopened = Database::open(&database_path).unwrap();
    assert_eq!(reopened.migrated_to(), None, "nothing left to migrate");
    assert_eq!(reopened.tasks().counts().unwrap().all, 1);
    drop(reopened);
    std::fs::remove_dir_all(temp_dir).unwrap();
}

/// 老用户的库停在 v12：打开时补上 0013，`app_settings` 立即可用，原有数据不受影响。
#[test]
fn opening_a_v12_database_adds_app_settings() {
    let temp_dir = std::env::temp_dir().join(format!("tomatodesk-v12-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&temp_dir).unwrap();
    let database_path = temp_dir.join("tomatodesk.sqlite3");

    {
        let connection = rusqlite::Connection::open(&database_path).unwrap();
        connection
            .execute_batch(
                "CREATE TABLE schema_migrations (
                     version INTEGER PRIMARY KEY,
                     name TEXT NOT NULL,
                     applied_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
                 );",
            )
            .unwrap();
        let legacy = [
            (
                1,
                "initial_schema",
                include_str!("../../../migrations/0001_initial.sql"),
            ),
            (
                2,
                "item_body",
                include_str!("../../../migrations/0002_item_body.sql"),
            ),
            (
                3,
                "repo_workspace",
                include_str!("../../../migrations/0003_repo_workspace.sql"),
            ),
            (
                4,
                "thread_comments",
                include_str!("../../../migrations/0004_thread_comments.sql"),
            ),
            (
                5,
                "capture_module",
                include_str!("../../../migrations/0005_capture_module.sql"),
            ),
            (
                6,
                "tasks",
                include_str!("../../../migrations/0006_tasks.sql"),
            ),
            (
                7,
                "inbox_module",
                include_str!("../../../migrations/0007_inbox_module.sql"),
            ),
            (
                8,
                "inbox_read_back",
                include_str!("../../../migrations/0008_inbox_read_back.sql"),
            ),
            (
                9,
                "inbox_v06",
                include_str!("../../../migrations/0009_inbox_v06.sql"),
            ),
            (
                10,
                "capture_label_source",
                include_str!("../../../migrations/0010_capture_label_source.sql"),
            ),
            (
                11,
                "capture_tags_index",
                include_str!("../../../migrations/0011_capture_tags_index.sql"),
            ),
            (
                12,
                "agent",
                include_str!("../../../migrations/0012_agent.sql"),
            ),
        ];
        for (version, name, sql) in legacy {
            connection.execute_batch(sql).unwrap();
            connection
                .execute(
                    "INSERT INTO schema_migrations(version, name) VALUES (?1, ?2)",
                    (version, name),
                )
                .unwrap();
        }
        connection
            .execute(
                "INSERT INTO captures(id, kind, source, title, body, created_at, updated_at)
                 VALUES ('legacy-capture', 'note', 'manual', '升级前写的', '正文',
                         '2026-11-30T00:00:00.000Z', '2026-11-30T00:00:00.000Z')",
                [],
            )
            .unwrap();
    }

    let database = Database::open(&database_path).unwrap();
    assert_eq!(
        database.migrated_to(),
        Some(15),
        "opening a v12 database lands on the latest version"
    );
    // 新表空着就是默认全开，不需要预置一行。
    assert_eq!(database.settings().get(DATA_SCOPES_KEY).unwrap(), None);
    database
        .settings()
        .set(DATA_SCOPES_KEY, r#"{"captures":false}"#)
        .unwrap();
    assert_eq!(
        database.settings().get(DATA_SCOPES_KEY).unwrap().as_deref(),
        Some(r#"{"captures":false}"#)
    );
    // 迁移不能碰旧数据。
    assert!(database.captures().get("legacy-capture").unwrap().is_some());
    drop(database);

    let reopened = Database::open(&database_path).unwrap();
    assert_eq!(reopened.migrated_to(), None, "nothing left to migrate");
    assert!(reopened.captures().get("legacy-capture").unwrap().is_some());
    drop(reopened);
    std::fs::remove_dir_all(temp_dir).unwrap();
}

/// 0009 之前的库没有来源标记：0010 要把历史链接标成 `url`，
/// 标题缺失的留 `pending`，笔记不参与补全。
#[test]
fn opening_a_v9_database_marks_existing_label_sources() {
    let temp_dir = std::env::temp_dir().join(format!("tomatodesk-v9-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&temp_dir).unwrap();
    let database_path = temp_dir.join("tomatodesk.sqlite3");

    {
        let connection = rusqlite::Connection::open(&database_path).unwrap();
        connection
            .execute_batch(
                "CREATE TABLE schema_migrations (
                     version INTEGER PRIMARY KEY,
                     name TEXT NOT NULL,
                     applied_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
                 );",
            )
            .unwrap();
        let legacy = [
            (
                1,
                "initial_schema",
                include_str!("../../../migrations/0001_initial.sql"),
            ),
            (
                2,
                "item_body",
                include_str!("../../../migrations/0002_item_body.sql"),
            ),
            (
                3,
                "repo_workspace",
                include_str!("../../../migrations/0003_repo_workspace.sql"),
            ),
            (
                4,
                "thread_comments",
                include_str!("../../../migrations/0004_thread_comments.sql"),
            ),
            (
                5,
                "capture_module",
                include_str!("../../../migrations/0005_capture_module.sql"),
            ),
            (
                6,
                "tasks",
                include_str!("../../../migrations/0006_tasks.sql"),
            ),
            (
                7,
                "inbox_module",
                include_str!("../../../migrations/0007_inbox_module.sql"),
            ),
            (
                8,
                "inbox_read_back",
                include_str!("../../../migrations/0008_inbox_read_back.sql"),
            ),
            (
                9,
                "inbox_v06",
                include_str!("../../../migrations/0009_inbox_v06.sql"),
            ),
        ];
        for (version, name, sql) in legacy {
            connection.execute_batch(sql).unwrap();
            connection
                .execute(
                    "INSERT INTO schema_migrations(version, name) VALUES (?1, ?2)",
                    (version, name),
                )
                .unwrap();
        }
        connection
            .execute_batch(
                "INSERT INTO captures(id, kind, source, url, title, summary) VALUES
                     ('link-titled', 'link', 'quick_capture',
                      'https://zhuanlan.zhihu.com/p/1', 'p / 1 · zhihu.com', 'zhihu.com'),
                     ('link-empty', 'link', 'quick_capture',
                      'https://example.com/a', NULL, NULL),
                     ('note-1', 'note', 'quick_capture', NULL, '笔记', '摘要');",
            )
            .unwrap();
    }

    let database = Database::open(&database_path).unwrap();
    let titled = database.captures().get("link-titled").unwrap().unwrap();
    assert_eq!(titled.label_source, Some(LabelSource::Url));
    assert_eq!(titled.enrich_state, EnrichState::Resolved);

    let empty = database.captures().get("link-empty").unwrap().unwrap();
    assert_eq!(empty.label_source, Some(LabelSource::Url));
    assert_eq!(empty.enrich_state, EnrichState::Pending);

    let note = database.captures().get("note-1").unwrap().unwrap();
    assert!(note.label_source.is_none());
    assert_eq!(note.enrich_state, EnrichState::Skipped);

    drop(database);
    std::fs::remove_dir_all(temp_dir).unwrap();
}

#[test]
fn github_inbox_source_tracks_cursor_and_lookup_helpers_find_local_rows() {
    let db = Database::in_memory().unwrap();
    let sources = db.inbox_sources();
    let source = sources.ensure_github().unwrap();
    assert_eq!(source.kind, InboxSourceKind::Github);
    assert_eq!(sources.ensure_github().unwrap().id, source.id);
    assert_eq!(sources.list().unwrap().len(), 1, "github source is reused");

    assert_eq!(sources.cursor(&source.id).unwrap(), None);
    sources
        .mark_failed(&source.id, "GitHub Token 缺少 notifications 权限")
        .unwrap();
    assert_eq!(
        sources
            .get(&source.id)
            .unwrap()
            .unwrap()
            .last_error
            .as_deref(),
        Some("GitHub Token 缺少 notifications 权限")
    );

    sources
        .mark_synced(
            &source.id,
            Some("2026-11-26T10:00:00Z"),
            "2026-11-26T10:00:01Z",
        )
        .unwrap();
    let synced = sources.get(&source.id).unwrap().unwrap();
    assert_eq!(
        synced.last_error, None,
        "a successful sync clears the error"
    );
    assert_eq!(
        synced.last_synced_at.as_deref(),
        Some("2026-11-26T10:00:01Z")
    );
    assert_eq!(
        sources.cursor(&source.id).unwrap().as_deref(),
        Some("2026-11-26T10:00:00Z")
    );

    // 失败不清游标：下一次仍从上次成功的位置继续。
    sources.mark_failed(&source.id, "限流").unwrap();
    assert_eq!(
        sources.cursor(&source.id).unwrap().as_deref(),
        Some("2026-11-26T10:00:00Z")
    );

    let repo = db.github_repos().create("TencentCloud", "Octop").unwrap();
    let mut updated = repo.clone();
    updated.last_synced_at = Some("2026-11-26T00:00:00Z".into());
    db.github_repos()
        .apply_sync(&updated, &[thread(&repo.id, 482, ThreadState::Open)], &[])
        .unwrap();

    assert_eq!(
        db.github_repos()
            .find_id("tencentcloud", "octop")
            .unwrap()
            .as_deref(),
        Some(repo.id.as_str()),
        "owner and name match case insensitively"
    );
    assert_eq!(db.github_repos().find_id("other", "octop").unwrap(), None);

    let thread_id = db
        .github_threads()
        .find_id(&repo.id, 482)
        .unwrap()
        .expect("synced thread is found by number");
    assert_eq!(db.github_threads().find_id(&repo.id, 999).unwrap(), None);
    assert!(db.github_threads().get(&thread_id).unwrap().is_some());
}

#[test]
fn task_projection_resolves_the_inbox_source_kind_without_a_second_query() {
    let db = Database::in_memory().unwrap();
    let github = db.inbox_sources().ensure_github().unwrap();
    let message = db
        .inbox_messages()
        .ingest(NewInboxMessage {
            source_id: github.id.clone(),
            ..inbox_message(
                "notice-projection",
                "来自通知的待办",
                "2026-11-26T10:00:00Z",
            )
        })
        .unwrap()
        .message;

    let tasks = db.tasks();
    let from_inbox = tasks
        .create(new_task("来自通知的待办", Some("inbox"), Some(&message.id)))
        .unwrap();
    assert_eq!(from_inbox.origin_source_kind.as_deref(), Some("github"));

    let manual = tasks
        .create(new_task("手动建的", Some("manual"), None))
        .unwrap();
    assert_eq!(
        manual.origin_source_kind, None,
        "a manual task has no inbox source to resolve"
    );

    // 列表投影与详情投影共用 TASK_FIELDS，这里确认分页查询也带上来源类型。
    let page = tasks
        .page(&TaskPageQuery {
            status: None,
            cursor: None,
            limit: 10,
        })
        .unwrap();
    let listed = page
        .tasks
        .iter()
        .find(|task| task.id == from_inbox.id)
        .expect("the converted task is in the page");
    assert_eq!(listed.origin_source_kind.as_deref(), Some("github"));
}

#[test]
fn read_back_queue_retries_then_blocks_and_follows_token_changes() {
    let db = Database::in_memory().unwrap();
    let source = db.inbox_sources().ensure_github().unwrap();
    let messages = db.inbox_messages();
    let message = messages
        .ingest(NewInboxMessage {
            source_id: source.id.clone(),
            ..inbox_message("9001", "通知", "2026-11-26T10:00:00Z")
        })
        .unwrap()
        .message;

    let queue = db.inbox_read_back();
    queue
        .enqueue_github(&message.id, &source.id, "9001")
        .unwrap();
    queue
        .enqueue_github(&message.id, &source.id, "9001")
        .unwrap();
    let due = queue.due("2999-01-01T00:00:00Z", 10).unwrap();
    assert_eq!(due.len(), 1, "repeated reads reuse the same queue row");
    assert_eq!(due[0].attempts, 0);
    assert!(
        queue.due("2000-01-01T00:00:00Z", 10).unwrap().is_empty(),
        "rows scheduled in the future are not due yet"
    );

    queue
        .mark_retry(
            &due[0].id,
            1,
            "2026-11-26T10:05:00Z",
            "网络超时",
            ReadBackErrorKind::Transient,
        )
        .unwrap();
    assert!(queue.due("2026-11-26T10:00:00Z", 10).unwrap().is_empty());
    let due = queue.due("2026-11-26T10:06:00Z", 10).unwrap();
    assert_eq!(due[0].attempts, 1);
    assert_eq!(due[0].last_error.as_deref(), Some("网络超时"));
    assert_eq!(due[0].last_error_kind, Some(ReadBackErrorKind::Transient));

    // 认证失败转 blocked，不再自动到期。
    queue
        .mark_blocked(&due[0].id, 2, "Token 无效", ReadBackErrorKind::Auth)
        .unwrap();
    let status = queue.status().unwrap();
    assert_eq!((status.pending, status.blocked), (0, 1));
    assert_eq!(status.last_error.as_deref(), Some("Token 无效"));

    // 重新保存 Token：blocked 回到 pending 并把退避归零。
    assert_eq!(queue.reset_blocked().unwrap(), 1);
    let status = queue.status().unwrap();
    assert_eq!((status.pending, status.blocked), (1, 0));
    assert_eq!(status.last_error, None);

    // 同步把消息重新变成未读时，旧的已读意图作废。
    messages.set_read(&message.id, false).unwrap();
    assert_eq!(queue.remove_unread().unwrap(), 1);
    assert_eq!(queue.status().unwrap().pending, 0);

    // 删除 Token 丢弃 pending，保留 blocked 供「重新授权」提示。
    queue
        .enqueue_github(&message.id, &source.id, "9001")
        .unwrap();
    assert_eq!(queue.clear_pending().unwrap(), 1);
    queue
        .enqueue_github(&message.id, &source.id, "9001")
        .unwrap();
    let id = queue.due("2999-01-01T00:00:00Z", 10).unwrap()[0].id.clone();
    queue
        .mark_blocked(&id, 3, "缺少 notifications 权限", ReadBackErrorKind::Auth)
        .unwrap();
    assert_eq!(queue.clear_pending().unwrap(), 0);
    assert_eq!(queue.status().unwrap().blocked, 1);

    // 写入成功后删行，队列回到空。
    queue.remove(&id).unwrap();
    let status = queue.status().unwrap();
    assert_eq!((status.pending, status.blocked), (0, 0));
    assert_eq!(status.last_error, None);
}

#[test]
fn email_read_back_rows_keep_uid_metadata_and_are_isolated_from_the_token() {
    let db = Database::in_memory().unwrap();
    let id = account_id("me@qq.com", "imap.qq.com");
    let config = EmailConfig::new("me@qq.com", ("imap.qq.com", 993, EmailTls::Implicit), None);
    db.inbox_sources()
        .upsert_email(&id, "me@qq.com", &config.to_json())
        .unwrap();

    let messages = db.inbox_messages();
    let message = messages
        .ingest(NewInboxMessage {
            source_id: id.clone(),
            payload_json: Some(r#"{"uid":42,"uidValidity":7}"#.into()),
            ..inbox_message("m1@example.com", "邮件", "2026-11-26T10:00:00Z")
        })
        .unwrap()
        .message;
    // 历史数据没有 UID：入队时会静默跳过。
    let legacy = messages
        .ingest(NewInboxMessage {
            source_id: id.clone(),
            ..inbox_message("m2@example.com", "历史邮件", "2026-11-26T09:00:00Z")
        })
        .unwrap()
        .message;

    let queue = db.inbox_read_back();
    queue.enqueue_email_seen(&message.id).unwrap();
    queue.enqueue_email_seen(&message.id).unwrap();
    queue.enqueue_email_seen(&legacy.id).unwrap();

    let due = queue
        .due_action("2999-01-01T00:00:00Z", ReadBackAction::EmailSeen, 10)
        .unwrap();
    assert_eq!(due.len(), 1, "重复标已读复用同一行，没有 UID 的不入队");
    assert_eq!(due[0].action, ReadBackAction::EmailSeen);
    assert_eq!((due[0].uid, due[0].uid_validity), (Some(42), Some(7)));
    assert!(
        queue
            .due_action("2999-01-01T00:00:00Z", ReadBackAction::GithubRead, 10)
            .unwrap()
            .is_empty(),
        "两种动作各取各的"
    );

    // 删除 GitHub Token 不能顺手清掉邮件意图。
    assert_eq!(queue.clear_pending().unwrap(), 0);
    assert_eq!(queue.status().unwrap().pending, 1);
    assert!(!queue.has_blocked(ReadBackAction::EmailSeen).unwrap());
}

#[test]
fn email_accounts_round_trip_config_and_survive_soft_delete() {
    let db = Database::in_memory().unwrap();
    let sources = db.inbox_sources();
    let id = account_id("me@qq.com", "imap.qq.com");
    let config = EmailConfig::new("me@qq.com", ("imap.qq.com", 993, EmailTls::Implicit), None);

    let created = sources
        .upsert_email(&id, "me@qq.com", &config.to_json())
        .unwrap();
    assert_eq!(created.kind, InboxSourceKind::Email);
    assert!(created.enabled);
    assert_eq!(sources.count_configured_email().unwrap(), 1);

    // 幂等：同一 id 再保存只更新配置，不新增行，created_at 不变。
    let updated = EmailConfig::new(
        "me@qq.com",
        ("imap.qq.com", 143, EmailTls::Starttls),
        Some("Archive"),
    );
    let again = sources
        .upsert_email(&id, "me@qq.com", &updated.to_json())
        .unwrap();
    assert_eq!(again.created_at, created.created_at);
    let rows = sources.list_email().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(EmailConfig::parse(&rows[0].config_json).unwrap(), updated);
    assert_eq!(
        sources.config(&id).unwrap().as_deref(),
        Some(updated.to_json().as_str())
    );

    // 游标：写入后能读回，显式清空与「重新保存配置」都会归零。
    sources
        .mark_synced(
            &id,
            Some(r#"{"uidValidity":1,"lastUid":42}"#),
            "2026-11-26T12:00:00Z",
        )
        .unwrap();
    assert!(sources.cursor(&id).unwrap().is_some());
    sources.clear_cursor(&id).unwrap();
    assert_eq!(sources.cursor(&id).unwrap(), None);

    sources
        .mark_synced(
            &id,
            Some(r#"{"uidValidity":1,"lastUid":42}"#),
            "2026-11-26T12:00:00Z",
        )
        .unwrap();
    sources
        .upsert_email(&id, "me@qq.com", &updated.to_json())
        .unwrap();
    assert_eq!(sources.cursor(&id).unwrap(), None);

    // 软停用：不占名额，但来源行与历史消息都保留。
    let message = db
        .inbox_messages()
        .ingest(NewInboxMessage {
            source_id: id.clone(),
            ..inbox_message("mail-1", "一封邮件", "2026-11-26T10:00:00Z")
        })
        .unwrap()
        .message;
    sources.set_enabled(&id, false).unwrap();
    assert_eq!(sources.count_configured_email().unwrap(), 0);
    assert!(db.inbox_messages().get(&message.id).unwrap().is_some());
    assert!(!sources.list_email().unwrap()[0].source.enabled);

    // 重新保存同一账户等于重新启用：回到 enabled=1 且游标为空。
    let reenabled = sources
        .upsert_email(&id, "me@qq.com", &updated.to_json())
        .unwrap();
    assert!(reenabled.enabled);
    assert_eq!(sources.count_configured_email().unwrap(), 1);

    // 多账户：不同主机派生出不同来源，互不覆盖。
    let other = account_id("me@163.com", "imap.163.com");
    let other_config = EmailConfig::new(
        "me@163.com",
        ("imap.163.com", 993, EmailTls::Implicit),
        None,
    );
    sources
        .upsert_email(&other, "me@163.com", &other_config.to_json())
        .unwrap();
    assert_eq!(sources.count_configured_email().unwrap(), 2);
    assert_eq!(sources.list_email().unwrap().len(), 2);
    assert_eq!(
        EmailConfig::parse(&sources.config(&other).unwrap().unwrap()),
        Some(other_config)
    );
}

fn rule_form(title_contains: Option<&str>, category: Option<&str>) -> InboxRuleForm {
    InboxRuleForm {
        id: None,
        filter: InboxRuleFilter {
            source_id: None,
            category: category.map(Into::into),
            actor_contains: None,
            title_contains: title_contains.map(Into::into),
        },
        action: InboxRuleAction::Dismiss,
        enabled: true,
    }
}

/// 规则本身：空条件在写入口就被拒绝，创建顺序决定「谁先命中」。
#[test]
fn inbox_rules_reject_empty_conditions_and_list_in_creation_order() {
    let db = Database::in_memory().unwrap();
    let rules = db.inbox_rules();

    let error = rules.upsert(rule_form(None, None)).unwrap_err();
    assert!(
        matches!(error, DbError::InvalidData(_)),
        "an empty rule would swallow the whole inbox"
    );

    let first = rules.upsert(rule_form(Some("Dependabot"), None)).unwrap();
    let second = rules.upsert(rule_form(Some("CI"), None)).unwrap();
    assert_eq!(
        rules
            .list()
            .unwrap()
            .iter()
            .map(|rule| rule.id.clone())
            .collect::<Vec<_>>(),
        vec![first.id.clone(), second.id.clone()],
        "the list keeps creation order even inside the same millisecond"
    );
    assert_eq!((first.hit_count, first.enabled), (0, true));

    // 更新只改条件、动作与开关，命中统计保留。
    let updated = rules
        .upsert(InboxRuleForm {
            id: Some(first.id.clone()),
            filter: InboxRuleFilter {
                title_contains: Some("Renovate".into()),
                ..InboxRuleFilter::default()
            },
            action: InboxRuleAction::Read,
            enabled: false,
        })
        .unwrap();
    assert_eq!(updated.title_contains.as_deref(), Some("Renovate"));
    assert_eq!(updated.action, InboxRuleAction::Read);
    assert!(!updated.enabled);
    assert_eq!(
        rules.enabled().unwrap().len(),
        1,
        "only enabled rules are loaded when ingesting"
    );

    assert!(rules.delete(&first.id).unwrap());
    assert!(
        !rules.delete(&first.id).unwrap(),
        "deleting twice reports no row"
    );
    assert_eq!(rules.list().unwrap().len(), 1);
}

/// 规则执行：动作与人工一致，额外记下「规则」与命中次数，撤销后清干净。
#[test]
fn applying_a_rule_marks_the_message_and_counts_one_hit() {
    let db = Database::in_memory().unwrap();
    let rules = db.inbox_rules();
    db.inbox_sources().ensure_manual().unwrap();
    let rule = rules.upsert(rule_form(Some("Dependabot"), None)).unwrap();
    let messages = db.inbox_messages();
    let message = messages
        .ingest(inbox_message(
            "rule-1",
            "Dependabot 升级了 serde",
            "2026-11-26T01:00:00.000Z",
        ))
        .unwrap()
        .message;

    let result = messages
        .apply_rule(&rule.id, InboxAction::Dismiss, &message.id)
        .unwrap();
    assert_eq!(result.applied_ids, vec![message.id.clone()]);

    let triaged = messages.get(&message.id).unwrap().unwrap();
    assert_eq!(triaged.triage_outcome, Some(TriageOutcome::Dismissed));
    assert_eq!(
        triaged.triage_by.as_deref(),
        Some("rule"),
        "the message is marked as handled by a rule"
    );
    let hit = rules.get(&rule.id).unwrap().unwrap();
    assert_eq!(hit.hit_count, 1);
    assert!(hit.last_hit_at.is_some());

    // 重复命中一条已经处理过的消息不算一次命中。
    let repeat = messages
        .apply_rule(&rule.id, InboxAction::Dismiss, &message.id)
        .unwrap();
    assert!(repeat.applied_ids.is_empty());
    assert_eq!(rules.get(&rule.id).unwrap().unwrap().hit_count, 1);

    // 撤销回到待处理，「规则」标记一并清掉；忽略时写的已读也一并回退。
    messages
        .undo_action(InboxAction::Dismiss, &only(&message.id), &[])
        .unwrap();
    let undone = messages.get(&message.id).unwrap().unwrap();
    assert_eq!(undone.triage_by, None);
    assert!(
        undone.read_at.is_none(),
        "undoing a dismiss returns the message to unread"
    );
    messages.dismiss(&message.id).unwrap();
    assert_eq!(messages.get(&message.id).unwrap().unwrap().triage_by, None);

    // 标已读不改处理状态，也不写「规则」标记；命中数照常累加。
    let unread = messages
        .ingest(inbox_message(
            "rule-2",
            "Dependabot 升级了 axum",
            "2026-11-26T02:00:00.000Z",
        ))
        .unwrap()
        .message;
    messages
        .apply_rule(&rule.id, InboxAction::Read, &unread.id)
        .unwrap();
    let read = messages.get(&unread.id).unwrap().unwrap();
    assert!(read.read_at.is_some());
    assert_eq!(read.triaged_at, None, "marking read is not triage");
    assert_eq!(read.triage_by, None);
    assert_eq!(rules.get(&rule.id).unwrap().unwrap().hit_count, 2);
}

/// 试跑：只算最近 14 天，命中数与「真正会被改动」的待处理数分开报。
#[test]
fn rule_preview_splits_recent_matches_from_pending_ones() {
    let db = Database::in_memory().unwrap();
    db.inbox_sources().ensure_manual().unwrap();
    let messages = db.inbox_messages();

    let pending = messages
        .ingest(inbox_message(
            "preview-1",
            "Dependabot 升级了 serde",
            "2026-11-26T01:00:00.000Z",
        ))
        .unwrap()
        .message;
    let dismissed = messages
        .ingest(inbox_message(
            "preview-2",
            "Dependabot 升级了 vite",
            "2026-11-26T02:00:00.000Z",
        ))
        .unwrap()
        .message;
    messages
        .ingest(inbox_message(
            "preview-3",
            "Renovate 升级了 react",
            "2026-11-26T03:00:00.000Z",
        ))
        .unwrap();
    // 14 天以前的命中不计入试跑窗口：历史积压不应该把数字放大。
    messages
        .ingest(inbox_message(
            "preview-4",
            "Dependabot 升级了 tokio",
            "2026-10-01T00:00:00.000Z",
        ))
        .unwrap();
    messages.dismiss(&dismissed.id).unwrap();

    let preview = db
        .inbox_rules()
        .preview(&InboxRuleFilter {
            title_contains: Some("dependabot".into()),
            ..InboxRuleFilter::default()
        })
        .unwrap();
    assert_eq!(
        (preview.match_count, preview.pending_count),
        (2, 1),
        "match count includes handled rows, pending count is what a rule would touch"
    );
    assert_eq!(
        preview.sample_titles,
        vec!["Dependabot 升级了 serde".to_owned()],
        "samples only list rows the rule would change"
    );

    assert_eq!(
        db.inbox_rules()
            .preview(&InboxRuleFilter::default())
            .unwrap(),
        InboxRulePreview::default(),
        "an empty filter previews nothing instead of everything"
    );

    // 分类条件同样是「且」：命中题目但分类不符就不算。
    let release_only = db
        .inbox_rules()
        .preview(&InboxRuleFilter {
            title_contains: Some("Dependabot".into()),
            category: Some("release".into()),
            ..InboxRuleFilter::default()
        })
        .unwrap();
    assert_eq!(
        (release_only.match_count, release_only.pending_count),
        (0, 0)
    );
    assert!(pending.triaged_at.is_none());
}

/// 老用户的库停在 v13：打开时补上 0014，旧描述符降级成 `custom`、`env` 为空，
/// 命令与探测结果保持原样——升级不该把「上次探测失败」洗成「未知」。
#[test]
fn opening_a_v13_database_adds_provider_launch_columns() {
    let temp_dir = std::env::temp_dir().join(format!("tomatodesk-v13-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&temp_dir).unwrap();
    let database_path = temp_dir.join("tomatodesk.sqlite3");

    {
        let connection = rusqlite::Connection::open(&database_path).unwrap();
        connection
            .execute_batch(
                "CREATE TABLE schema_migrations (
                     version INTEGER PRIMARY KEY,
                     name TEXT NOT NULL,
                     applied_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
                 );",
            )
            .unwrap();
        let legacy = [
            (
                1,
                "initial_schema",
                include_str!("../../../migrations/0001_initial.sql"),
            ),
            (
                2,
                "item_body",
                include_str!("../../../migrations/0002_item_body.sql"),
            ),
            (
                3,
                "repo_workspace",
                include_str!("../../../migrations/0003_repo_workspace.sql"),
            ),
            (
                4,
                "thread_comments",
                include_str!("../../../migrations/0004_thread_comments.sql"),
            ),
            (
                5,
                "capture_module",
                include_str!("../../../migrations/0005_capture_module.sql"),
            ),
            (
                6,
                "tasks",
                include_str!("../../../migrations/0006_tasks.sql"),
            ),
            (
                7,
                "inbox_module",
                include_str!("../../../migrations/0007_inbox_module.sql"),
            ),
            (
                8,
                "inbox_read_back",
                include_str!("../../../migrations/0008_inbox_read_back.sql"),
            ),
            (
                9,
                "inbox_v06",
                include_str!("../../../migrations/0009_inbox_v06.sql"),
            ),
            (
                10,
                "capture_label_source",
                include_str!("../../../migrations/0010_capture_label_source.sql"),
            ),
            (
                11,
                "capture_tags_index",
                include_str!("../../../migrations/0011_capture_tags_index.sql"),
            ),
            (
                12,
                "agent",
                include_str!("../../../migrations/0012_agent.sql"),
            ),
            (
                13,
                "app_settings",
                include_str!("../../../migrations/0013_app_settings.sql"),
            ),
        ];
        for (version, name, sql) in legacy {
            connection.execute_batch(sql).unwrap();
            connection
                .execute(
                    "INSERT INTO schema_migrations(version, name) VALUES (?1, ?2)",
                    (version, name),
                )
                .unwrap();
        }
        // v13 的形状：没有 harness / env_json 两列。
        connection
            .execute(
                "INSERT INTO agent_providers(
                     id, kind, label, command, args_json, cwd, endpoint, mcp_injection,
                     readonly, enabled, probe_status, last_error)
                 VALUES ('fake', 'acp', '假 Agent', 'fake-acp-agent.exe', '[]',
                         'C:/tmp/sandbox', 'chat', 'acp', 1, 1, 'failed', '上一次探测失败')",
                [],
            )
            .unwrap();
    }

    let database = Database::open(&database_path).unwrap();
    assert_eq!(
        database.migrated_to(),
        Some(15),
        "opening a v13 database lands on the latest version"
    );
    let provider = database
        .agent_providers()
        .get("fake")
        .unwrap()
        .expect("旧描述符还在");
    // 旧库没有 harness 概念：降级成 custom，行为与接真实 harness 之前一致。
    assert_eq!(provider.harness, crate::domain::agent::HarnessKind::Custom);
    assert!(provider.env.is_empty());
    assert_eq!(provider.command, "fake-acp-agent.exe");
    // 探测结果不会被迁移抹掉。
    assert_eq!(
        provider.probe_status,
        crate::domain::agent::ProbeStatus::Failed
    );
    assert_eq!(provider.last_error.as_deref(), Some("上一次探测失败"));
    drop(database);

    // 新列可写可读：保存一个带 env 的描述符，重新打开后仍在。
    let database = Database::open(&database_path).unwrap();
    let mut provider = database.agent_providers().get("fake").unwrap().unwrap();
    provider.harness = crate::domain::agent::HarnessKind::TomatoAgent;
    provider.env = vec![crate::domain::agent::ProviderEnv::new(
        "TOMATODESK_LOG_LEVEL",
        "debug",
    )];
    database.agent_providers().upsert(&provider).unwrap();
    drop(database);

    let reopened = Database::open(&database_path).unwrap();
    assert_eq!(reopened.migrated_to(), None, "nothing left to migrate");
    let stored = reopened.agent_providers().get("fake").unwrap().unwrap();
    assert_eq!(
        stored.harness,
        crate::domain::agent::HarnessKind::TomatoAgent
    );
    assert_eq!(stored.env.len(), 1);
    assert_eq!(stored.env[0].name, "TOMATODESK_LOG_LEVEL");
    drop(reopened);
    std::fs::remove_dir_all(temp_dir).unwrap();
}
