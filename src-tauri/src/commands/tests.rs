use serde_json::json;

use crate::{
    commands::{
        captures,
        dto::{
            ApplyInboxActionInput, ArchiveCapturesInput, CountCapturesInput,
            CountInboxMessagesInput, CreateCaptureInput, CreateTagInput, CreateTaskInput,
            DeleteCapturesInput, IdInput, InboxRuleFilterInput, InboxScopeInput,
            IngestInboxMessageInput, ListCapturesPageInput, ListInboxMessagesInput,
            ListRepoThreadsInput, ListTasksPageInput, MergeTagsInput, RenameAgentConversationInput,
            RenameTagInput, SaveInboxRuleInput, SearchCapturesInput, SetCaptureTagsInput,
            UndoInboxActionInput, UpdateCaptureInput, UpdateRepoMetaInput, UpdateTaskInput,
        },
        error::CommandErrorCode,
        inbox, repos, tags, tasks,
    },
    domain::{
        CaptureKind, CaptureSort, CaptureSummary, EnrichState, InboxSourceKind, LabelSource,
        TaskStatus, TriageOutcome,
    },
    infrastructure::db::Database,
};

#[test]
fn capture_commands_support_create_list_search_update_and_archive() {
    let database = Database::in_memory().unwrap();
    let created = captures::create_capture_in(
        &database,
        CreateCaptureInput {
            kind: CaptureKind::Note,
            source: " manual ".into(),
            url: None,
            title: Some("Rust handbook".into()),
            summary: None,
            note: None,
            body: Some("save this".into()),
            repo_id: None,
        },
    )
    .unwrap();

    assert_eq!(created.source, "manual");
    assert_eq!(created.body.as_deref(), Some("save this"));
    assert_eq!(
        captures::get_capture_in(
            &database,
            IdInput {
                id: created.id.clone()
            }
        )
        .unwrap(),
        created
    );
    let page = captures::list_captures_page_in(
        &database,
        ListCapturesPageInput {
            tag_ids: None,
            archived: None,
            kind: None,
            repo_id: None,
            sort: None,
            cursor: None,
            limit: None,
        },
    )
    .unwrap();
    assert_eq!(page.captures, vec![CaptureSummary::from(&created)]);
    assert!(!page.has_more);
    assert_eq!(page.next_cursor, None);
    assert_eq!(
        captures::search_captures_in(
            &database,
            SearchCapturesInput {
                query: "handbook".into()
            }
        )
        .unwrap(),
        vec![CaptureSummary::from(&created)]
    );

    let updated = captures::update_capture_in(
        &database,
        UpdateCaptureInput {
            id: created.id.clone(),
            kind: CaptureKind::Link,
            source: "quick_capture".into(),
            url: Some("https://example.com".into()),
            title: Some("Example".into()),
            summary: None,
            note: None,
            body: "updated note body".into(),
        },
    )
    .unwrap();
    assert_eq!(updated.kind, CaptureKind::Link);
    assert_eq!(updated.body.as_deref(), Some("save this"));
    assert!(
        captures::search_captures_in(
            &database,
            SearchCapturesInput {
                query: "handbook".into()
            }
        )
        .unwrap()
        .is_empty()
    );

    let archived = captures::archive_capture_in(
        &database,
        IdInput {
            id: created.id.clone(),
        },
    )
    .unwrap();
    assert!(archived.archived_at.is_some());
    assert!(
        captures::list_captures_page_in(
            &database,
            ListCapturesPageInput {
                tag_ids: None,
                archived: Some(false),
                kind: None,
                repo_id: None,
                sort: None,
                cursor: None,
                limit: None,
            },
        )
        .unwrap()
        .captures
        .is_empty()
    );
    assert_eq!(
        captures::list_captures_page_in(
            &database,
            ListCapturesPageInput {
                tag_ids: None,
                archived: Some(true),
                kind: None,
                repo_id: None,
                sort: None,
                cursor: None,
                limit: None,
            },
        )
        .unwrap()
        .captures
        .len(),
        1
    );

    let restored = captures::restore_capture_in(
        &database,
        IdInput {
            id: created.id.clone(),
        },
    )
    .unwrap();
    assert_eq!(restored.archived_at, None);
}

#[test]
fn bulk_capture_archive_deduplicates_ids_and_validates_empty_targets() {
    let database = Database::in_memory().unwrap();
    let first = captures::create_capture_in(
        &database,
        CreateCaptureInput {
            kind: CaptureKind::Note,
            source: "manual".into(),
            url: None,
            title: Some("First".into()),
            summary: None,
            note: None,
            body: Some("body".into()),
            repo_id: None,
        },
    )
    .unwrap();
    let second = captures::create_capture_in(
        &database,
        CreateCaptureInput {
            kind: CaptureKind::Note,
            source: "manual".into(),
            url: None,
            title: Some("Second".into()),
            summary: None,
            note: None,
            body: Some("body".into()),
            repo_id: None,
        },
    )
    .unwrap();

    assert_eq!(
        captures::archive_captures_in(
            &database,
            ArchiveCapturesInput {
                ids: vec![first.id.clone(), first.id.clone(), second.id.clone()],
                archived: true,
            },
        )
        .unwrap(),
        2
    );
    assert!(
        captures::get_capture_in(
            &database,
            IdInput {
                id: first.id.clone()
            }
        )
        .unwrap()
        .archived_at
        .is_some()
    );

    assert_eq!(
        captures::archive_captures_in(
            &database,
            ArchiveCapturesInput {
                ids: vec![first.id.clone(), second.id.clone()],
                archived: false,
            },
        )
        .unwrap(),
        2
    );
    let error = captures::archive_captures_in(
        &database,
        ArchiveCapturesInput {
            ids: Vec::new(),
            archived: true,
        },
    )
    .unwrap_err();
    assert_eq!(error.code, CommandErrorCode::Validation);
}

/// 阶段 4：删除命令回实际删除数；重复删除返回 0 而不是报错，空 id 仍然拦截。
#[test]
fn delete_captures_reports_deleted_count_and_validates_ids() {
    let database = Database::in_memory().unwrap();
    let first = captures::create_capture_in(
        &database,
        CreateCaptureInput {
            kind: CaptureKind::Note,
            source: "manual".into(),
            url: None,
            title: Some("First".into()),
            summary: None,
            note: None,
            body: Some("body".into()),
            repo_id: None,
        },
    )
    .unwrap();
    let second = captures::create_capture_in(
        &database,
        CreateCaptureInput {
            kind: CaptureKind::Note,
            source: "manual".into(),
            url: None,
            title: Some("Second".into()),
            summary: None,
            note: None,
            body: Some("body".into()),
            repo_id: None,
        },
    )
    .unwrap();

    let deleted = captures::delete_captures_in(
        &database,
        DeleteCapturesInput {
            ids: vec![first.id.clone(), first.id.clone(), second.id.clone()],
        },
    )
    .unwrap();
    assert_eq!(deleted.deleted, 2);
    assert_eq!(database.captures().counts(None).unwrap().all, 0);

    // 单条删除也走同一条命令；已经删掉的记录只回 0，不报错。
    assert_eq!(
        captures::delete_captures_in(
            &database,
            DeleteCapturesInput {
                ids: vec![first.id.clone()],
            },
        )
        .unwrap()
        .deleted,
        0
    );

    for ids in [Vec::new(), vec![" ".to_owned()]] {
        let error =
            captures::delete_captures_in(&database, DeleteCapturesInput { ids }).unwrap_err();
        assert_eq!(error.code, CommandErrorCode::Validation);
    }
}

/// 阶段 1：标签管理四个命令的行为与错误形状，合并/删除直接回新的计数列表。
#[test]
fn tag_commands_expose_counts_rename_merge_and_delete() {
    let database = Database::in_memory().unwrap();
    let capture = captures::create_capture_in(
        &database,
        CreateCaptureInput {
            kind: CaptureKind::Note,
            source: "manual".into(),
            url: None,
            title: Some("Tagged".into()),
            summary: None,
            note: None,
            body: Some("body".into()),
            repo_id: None,
        },
    )
    .unwrap();
    let rust = tags::create_tag_in(
        &database,
        CreateTagInput {
            name: "rust".into(),
            color: None,
        },
    )
    .unwrap();
    let design = tags::create_tag_in(
        &database,
        CreateTagInput {
            name: "设计".into(),
            color: None,
        },
    )
    .unwrap();

    tags::set_capture_tags_in(
        &database,
        SetCaptureTagsInput {
            capture_id: capture.id.clone(),
            tag_ids: vec![rust.id.clone()],
        },
    )
    .unwrap();

    let counts = tags::list_tags_with_counts_in(&database).unwrap();
    assert_eq!(counts.len(), 2);
    assert_eq!(counts[0].id, rust.id, "按次数降序");
    assert_eq!(counts[0].count, 1);
    assert_eq!(counts[1].count, 0);

    // 撞名：validation，且提示可引导去合并而不是重试。
    let error = tags::rename_tag_in(
        &database,
        RenameTagInput {
            id: design.id.clone(),
            name: "RUST".into(),
        },
    )
    .unwrap_err();
    assert_eq!(error.code, CommandErrorCode::Validation);
    assert_eq!(
        serde_json::to_value(error).unwrap(),
        json!({ "code": "validation", "message": "这个标签名已存在，可合并到它" })
    );
    let renamed = tags::rename_tag_in(
        &database,
        RenameTagInput {
            id: design.id.clone(),
            name: " 设计稿 ".into(),
        },
    )
    .unwrap();
    assert_eq!(renamed.name, "设计稿");

    // 合并返回新的计数列表，from 标签消失。
    let counts = tags::merge_tags_in(
        &database,
        MergeTagsInput {
            from_id: design.id.clone(),
            to_id: rust.id.clone(),
        },
    )
    .unwrap();
    assert_eq!(counts.len(), 1);
    assert_eq!(counts[0].count, 1);
    assert!(
        tags::list_tags_in(&database)
            .unwrap()
            .iter()
            .all(|tag| tag.id != design.id)
    );

    // 自合并在命令层被挡住。
    let error = tags::merge_tags_in(
        &database,
        MergeTagsInput {
            from_id: rust.id.clone(),
            to_id: rust.id.clone(),
        },
    )
    .unwrap_err();
    assert_eq!(error.code, CommandErrorCode::Validation);

    // 删除返回新的计数列表，关联被级联清理。
    let counts = tags::delete_tag_in(
        &database,
        IdInput {
            id: rust.id.clone(),
        },
    )
    .unwrap();
    assert!(counts.is_empty());
    assert!(
        tags::get_capture_tags_in(
            &database,
            IdInput {
                id: capture.id.clone()
            }
        )
        .unwrap()
        .is_empty()
    );
}

/// 阶段 1：tagIds 去重、空值与上限校验，命令层也带回行内标签。
#[test]
fn capture_page_input_validates_tag_ids() {
    let database = Database::in_memory().unwrap();
    let capture = captures::create_capture_in(
        &database,
        CreateCaptureInput {
            kind: CaptureKind::Note,
            source: "manual".into(),
            url: None,
            title: Some("Tagged".into()),
            summary: None,
            note: None,
            body: Some("body".into()),
            repo_id: None,
        },
    )
    .unwrap();
    let rust = tags::create_tag_in(
        &database,
        CreateTagInput {
            name: "rust".into(),
            color: None,
        },
    )
    .unwrap();
    tags::set_capture_tags_in(
        &database,
        SetCaptureTagsInput {
            capture_id: capture.id.clone(),
            tag_ids: vec![rust.id.clone()],
        },
    )
    .unwrap();

    let input = |tag_ids: Option<Vec<String>>| ListCapturesPageInput {
        tag_ids,
        archived: None,
        kind: None,
        repo_id: None,
        sort: None,
        cursor: None,
        limit: None,
    };

    let page = captures::list_captures_page_in(
        &database,
        input(Some(vec![rust.id.clone(), rust.id.clone()])),
    )
    .unwrap();
    assert_eq!(page.captures.len(), 1, "重复 id 去重后仍是同一个 AND 条件");
    assert_eq!(page.captures[0].id, capture.id);
    assert_eq!(page.captures[0].tags.len(), 1, "命令层也带回行内标签");

    let error =
        captures::list_captures_page_in(&database, input(Some(vec!["  ".into()]))).unwrap_err();
    assert_eq!(error.code, CommandErrorCode::Validation);

    let too_many = (0..=100).map(|index| format!("tag-{index}")).collect();
    let error = captures::list_captures_page_in(&database, input(Some(too_many))).unwrap_err();
    assert_eq!(error.code, CommandErrorCode::Validation);
}

#[test]
fn capture_and_tag_commands_reject_invalid_input_with_a_stable_error_shape() {
    let database = Database::in_memory().unwrap();
    let error = captures::create_capture_in(
        &database,
        CreateCaptureInput {
            kind: CaptureKind::Note,
            source: "  ".into(),
            url: None,
            title: None,
            summary: None,
            note: None,
            body: Some("note".into()),
            repo_id: None,
        },
    )
    .unwrap_err();

    assert_eq!(error.code, CommandErrorCode::Validation);
    assert_eq!(
        serde_json::to_value(error).unwrap(),
        json!({ "code": "validation", "message": "source cannot be empty" })
    );

    let error = tags::create_tag_in(
        &database,
        CreateTagInput {
            name: " ".into(),
            color: None,
        },
    )
    .unwrap_err();
    assert_eq!(error.code, CommandErrorCode::Validation);
}

#[test]
fn tag_commands_create_list_and_replace_capture_tags() {
    let database = Database::in_memory().unwrap();
    let capture = captures::create_capture_in(
        &database,
        CreateCaptureInput {
            kind: CaptureKind::Note,
            source: "manual".into(),
            url: None,
            title: Some("Tagged capture".into()),
            summary: None,
            note: None,
            body: Some("body".into()),
            repo_id: None,
        },
    )
    .unwrap();
    let tag = tags::create_tag_in(
        &database,
        CreateTagInput {
            name: " Reading ".into(),
            color: Some("#3b82f6".into()),
        },
    )
    .unwrap();

    assert_eq!(tag.name, "Reading");
    assert_eq!(tags::list_tags_in(&database).unwrap(), vec![tag.clone()]);
    assert_eq!(
        tags::set_capture_tags_in(
            &database,
            SetCaptureTagsInput {
                capture_id: capture.id.clone(),
                tag_ids: vec![tag.id.clone(), tag.id.clone()]
            },
        )
        .unwrap(),
        vec![tag]
    );

    let error = tags::set_capture_tags_in(
        &database,
        SetCaptureTagsInput {
            capture_id: capture.id,
            tag_ids: vec!["missing-tag".into()],
        },
    )
    .unwrap_err();
    assert_eq!(error.code, CommandErrorCode::NotFound);

    // 撞名与 rename 走同一条路径：Validation + 可操作的中文提示，而不是泛化的 Conflict。
    let error = tags::create_tag_in(
        &database,
        CreateTagInput {
            name: "reading".into(),
            color: None,
        },
    )
    .unwrap_err();
    assert_eq!(error.code, CommandErrorCode::Validation);
    assert!(error.message.contains("已存在"));
}

#[test]
fn request_dtos_reject_unknown_fields_and_missing_captures_use_not_found_errors() {
    assert!(
        serde_json::from_value::<CreateCaptureInput>(json!({
            "kind": "note",
            "source": "manual",
            "unexpected": true
        }))
        .is_err()
    );

    let error = super::dto::parse_input::<CreateCaptureInput>(Some(json!({
        "kind": "note",
        "source": "manual",
        "unexpected": true
    })))
    .unwrap_err();
    assert_eq!(error.code, CommandErrorCode::Validation);

    let database = Database::in_memory().unwrap();
    let error = captures::get_capture_in(
        &database,
        IdInput {
            id: "missing".into(),
        },
    )
    .unwrap_err();
    assert_eq!(error.code, CommandErrorCode::NotFound);
}

#[test]
fn capture_pages_walk_with_keyset_cursors_and_counts_match_the_rows() {
    let database = Database::in_memory().unwrap();
    let mut created_ids = Vec::new();
    for index in 0..5 {
        let created = captures::create_capture_in(
            &database,
            CreateCaptureInput {
                kind: CaptureKind::Note,
                source: "manual".into(),
                url: None,
                title: Some(format!("Capture {index}")),
                summary: None,
                note: None,
                body: Some(format!("body {index}")),
                repo_id: None,
            },
        )
        .unwrap();
        created_ids.push(created.id);
    }

    let mut collected = Vec::new();
    let mut cursor = None;
    let mut pages = 0;
    loop {
        let page = captures::list_captures_page_in(
            &database,
            ListCapturesPageInput {
                tag_ids: None,
                archived: None,
                kind: None,
                repo_id: None,
                sort: Some(CaptureSort::Updated),
                cursor: cursor.clone(),
                limit: Some(2),
            },
        )
        .unwrap();
        pages += 1;
        collected.extend(page.captures.into_iter().map(|capture| capture.id));
        match page.next_cursor {
            Some(next) if page.has_more => cursor = Some(next),
            _ => break,
        }
    }

    assert_eq!(pages, 3);
    assert_eq!(collected.len(), 5);
    let mut unique = collected.clone();
    unique.sort();
    unique.dedup();
    assert_eq!(unique.len(), 5);

    let counts = captures::count_captures_in(&database, CountCapturesInput::default()).unwrap();
    assert_eq!(counts.all, 5);
    assert_eq!(counts.active, 5);
    assert_eq!(counts.archived, 0);
    assert_eq!(
        created_ids.len(),
        counts.all as usize,
        "created rows and counted rows should agree"
    );
}

#[test]
fn capture_pages_reject_invalid_cursors_and_out_of_range_limits() {
    let database = Database::in_memory().unwrap();

    let error = captures::list_captures_page_in(
        &database,
        ListCapturesPageInput {
            tag_ids: None,
            archived: None,
            kind: None,
            repo_id: None,
            sort: None,
            cursor: Some("not-a-cursor".into()),
            limit: None,
        },
    )
    .unwrap_err();
    assert_eq!(error.code, CommandErrorCode::Validation);

    for limit in [0, 201] {
        let error = captures::list_captures_page_in(
            &database,
            ListCapturesPageInput {
                tag_ids: None,
                archived: None,
                kind: None,
                repo_id: None,
                sort: None,
                cursor: None,
                limit: Some(limit),
            },
        )
        .unwrap_err();
        assert_eq!(error.code, CommandErrorCode::Validation);
    }
}

#[test]
fn repo_commands_expose_meta_and_reject_missing_threads() {
    let database = Database::in_memory().unwrap();
    let repo = database.github_repos().create("owner", "project").unwrap();

    let summaries = repos::list_repos_in(&database).unwrap();
    assert_eq!(summaries.len(), 1);
    assert_eq!(summaries[0].open_pull_requests, 0);
    assert_eq!(summaries[0].description, None);

    // 自定义描述优先展示，空字符串等于清除。
    let detail = repos::update_repo_meta_in(
        &database,
        UpdateRepoMetaInput {
            id: repo.id.clone(),
            custom_description: Some("  我的项目  ".into()),
            custom_note: Some("".into()),
        },
    )
    .unwrap();
    assert_eq!(
        detail.repo.custom_description.as_deref(),
        Some("我的项目"),
        "values are trimmed"
    );
    assert_eq!(detail.repo.custom_note, None, "blank clears the note");
    assert_eq!(
        repos::list_repos_in(&database).unwrap()[0]
            .description
            .as_deref(),
        Some("我的项目")
    );

    let page = repos::list_repo_threads_in(
        &database,
        ListRepoThreadsInput {
            repo_id: repo.id.clone(),
            kind: None,
            state: None,
            relationship: None,
            cursor: None,
            limit: None,
        },
    )
    .unwrap();
    assert!(page.threads.is_empty());
    assert!(!page.has_more);

    let error = repos::list_repo_threads_in(
        &database,
        ListRepoThreadsInput {
            repo_id: repo.id,
            kind: None,
            state: None,
            relationship: None,
            cursor: Some("broken".into()),
            limit: None,
        },
    )
    .unwrap_err();
    assert_eq!(error.code, CommandErrorCode::Validation);

    let error = repos::get_thread_in(
        &database,
        IdInput {
            id: "missing".into(),
        },
    )
    .unwrap_err();
    assert_eq!(error.code, CommandErrorCode::NotFound);
}

#[test]
fn captures_can_be_scoped_to_a_repository() {
    let database = Database::in_memory().unwrap();
    let repo = database.github_repos().create("owner", "project").unwrap();
    let created = captures::create_capture_in(
        &database,
        CreateCaptureInput {
            kind: CaptureKind::Note,
            source: "repo".into(),
            url: None,
            title: Some("仓库笔记".into()),
            summary: None,
            note: None,
            body: Some("记一条".into()),
            repo_id: Some(repo.id.clone()),
        },
    )
    .unwrap();
    assert_eq!(created.repo_id.as_deref(), Some(repo.id.as_str()));

    let page = captures::list_captures_page_in(
        &database,
        ListCapturesPageInput {
            tag_ids: None,
            archived: None,
            kind: None,
            repo_id: Some(repo.id.clone()),
            sort: None,
            cursor: None,
            limit: None,
        },
    )
    .unwrap();
    assert_eq!(page.captures, vec![CaptureSummary::from(&created)]);

    let unscoped = captures::list_captures_page_in(
        &database,
        ListCapturesPageInput {
            tag_ids: None,
            archived: None,
            kind: None,
            repo_id: None,
            sort: None,
            cursor: None,
            limit: None,
        },
    )
    .unwrap();
    assert_eq!(
        unscoped.captures.len(),
        1,
        "the capture list still includes repo notes"
    );

    let updated = captures::update_capture_in(
        &database,
        UpdateCaptureInput {
            id: created.id.clone(),
            kind: CaptureKind::Note,
            source: "repo".into(),
            url: None,
            title: Some("仓库笔记".into()),
            summary: None,
            note: Some("改一条".into()),
            body: "更新正文".into(),
        },
    )
    .unwrap();
    assert_eq!(
        updated.repo_id.as_deref(),
        Some(repo.id.as_str()),
        "editing a capture keeps its repository association"
    );
}

#[test]
fn link_body_cannot_be_replaced_by_capture_edits() {
    let database = Database::in_memory().unwrap();
    let created = captures::create_capture_in(
        &database,
        CreateCaptureInput {
            kind: CaptureKind::Link,
            source: "quick_capture".into(),
            url: Some("https://example.com/article".into()),
            title: Some("Article".into()),
            summary: Some("Cached summary".into()),
            note: None,
            body: Some("grabbed body".into()),
            repo_id: None,
        },
    )
    .unwrap();

    let updated = captures::update_capture_in(
        &database,
        UpdateCaptureInput {
            id: created.id,
            kind: CaptureKind::Link,
            source: "quick_capture".into(),
            url: Some("https://example.com/article".into()),
            title: Some("Edited title".into()),
            summary: Some("Edited summary".into()),
            note: None,
            body: "manual body".into(),
        },
    )
    .unwrap();

    assert_eq!(updated.body.as_deref(), Some("grabbed body"));
}

#[test]
fn capture_edits_only_claim_manual_labels_when_text_really_changes() {
    let database = Database::in_memory().unwrap();
    let created = captures::create_capture_in(
        &database,
        CreateCaptureInput {
            kind: CaptureKind::Link,
            source: "quick_capture".into(),
            url: Some("https://example.com/article".into()),
            // 抓取写入的标题/摘要可能带首尾空格，前端保存会 trim。
            title: Some(" Article ".into()),
            summary: Some(" Summary ".into()),
            note: None,
            body: Some("grabbed body".into()),
            repo_id: None,
        },
    )
    .unwrap();

    // 后台补全写入的标题/摘要可能带首尾空格；把来源与状态还原成「待补全」以便观察误判。
    let mut stored = database.captures().get(&created.id).unwrap().unwrap();
    stored.title = Some(" Article ".into());
    stored.summary = Some(" Summary ".into());
    stored.label_source = Some(LabelSource::Url);
    stored.enrich_state = EnrichState::Pending;
    database.captures().update(&stored).unwrap();

    // 只改备注、标题/摘要按前端规则 trim 后提交：不该被判成人工改标签。
    let unchanged = captures::update_capture_in(
        &database,
        UpdateCaptureInput {
            id: created.id.clone(),
            kind: CaptureKind::Link,
            source: "quick_capture".into(),
            url: Some("https://example.com/article".into()),
            title: Some("Article".into()),
            summary: Some("Summary".into()),
            note: Some("只改备注".into()),
            body: "grabbed body".into(),
        },
    )
    .unwrap();
    assert_eq!(unchanged.label_source, Some(LabelSource::Url));
    assert_eq!(unchanged.enrich_state, EnrichState::Pending);

    // 真改标题才归人工所有，后台不再补全。
    let edited = captures::update_capture_in(
        &database,
        UpdateCaptureInput {
            id: created.id,
            kind: CaptureKind::Link,
            source: "quick_capture".into(),
            url: Some("https://example.com/article".into()),
            title: Some("Another title".into()),
            summary: Some("Summary".into()),
            note: Some("只改备注".into()),
            body: "grabbed body".into(),
        },
    )
    .unwrap();
    assert_eq!(edited.label_source, Some(LabelSource::Manual));
    assert_eq!(edited.enrich_state, EnrichState::Skipped);
}

#[test]
fn update_capture_rejects_oversized_body() {
    let input = UpdateCaptureInput {
        id: "capture-1".into(),
        kind: CaptureKind::Note,
        source: "quick_capture".into(),
        url: None,
        title: None,
        summary: None,
        note: None,
        body: "x".repeat(65_537),
    };
    assert!(
        input.validate().is_err(),
        "body longer than 65_536 chars is rejected"
    );
}

#[test]
fn task_commands_create_update_and_walk_the_status_flow() {
    let database = Database::in_memory().unwrap();
    let created = tasks::create_task_in(
        &database,
        CreateTaskInput {
            title: " 写阶段二测试 ".into(),
            note: Some("   ".into()),
        },
    )
    .unwrap();
    assert_eq!(created.title, "写阶段二测试");
    assert_eq!(created.note, None, "blank note is folded to None");
    assert_eq!(created.origin_kind.as_deref(), Some("manual"));
    assert_eq!(created.status, TaskStatus::Open);

    let updated = tasks::update_task_in(
        &database,
        UpdateTaskInput {
            id: created.id.clone(),
            title: "写接线测试".into(),
            note: Some("覆盖命令层".into()),
        },
    )
    .unwrap();
    assert_eq!(updated.title, "写接线测试");
    assert_eq!(updated.note.as_deref(), Some("覆盖命令层"));
    assert_eq!(updated.status, TaskStatus::Open, "editing keeps the status");

    let done = tasks::complete_task_in(
        &database,
        IdInput {
            id: created.id.clone(),
        },
    )
    .unwrap();
    assert_eq!(done.status, TaskStatus::Done);
    assert!(done.completed_at.is_some());

    let reopened = tasks::reopen_task_in(
        &database,
        IdInput {
            id: created.id.clone(),
        },
    )
    .unwrap();
    assert_eq!(reopened.status, TaskStatus::Open);
    assert_eq!(reopened.completed_at, None);

    let cancelled = tasks::cancel_task_in(
        &database,
        IdInput {
            id: created.id.clone(),
        },
    )
    .unwrap();
    assert_eq!(cancelled.status, TaskStatus::Cancelled);

    let counts = tasks::count_tasks_in(&database).unwrap();
    assert_eq!(
        (counts.all, counts.open, counts.done, counts.cancelled),
        (1, 0, 0, 1),
        "counts follow the current status"
    );

    let page = tasks::list_tasks_page_in(
        &database,
        ListTasksPageInput {
            status: Some(TaskStatus::Cancelled),
            cursor: None,
            limit: None,
        },
    )
    .unwrap();
    assert_eq!(page.tasks, vec![cancelled]);

    let error = tasks::update_task_in(
        &database,
        UpdateTaskInput {
            id: "missing".into(),
            title: "x".into(),
            note: None,
        },
    )
    .unwrap_err();
    assert_eq!(error.code, CommandErrorCode::NotFound);

    let error = tasks::create_task_in(
        &database,
        CreateTaskInput {
            title: "   ".into(),
            note: None,
        },
    )
    .unwrap_err();
    assert_eq!(error.code, CommandErrorCode::Validation);
    assert_eq!(error.message, "title cannot be empty");

    let error = tasks::list_tasks_page_in(
        &database,
        ListTasksPageInput {
            status: None,
            cursor: Some("not-a-cursor".into()),
            limit: None,
        },
    )
    .unwrap_err();
    assert_eq!(error.code, CommandErrorCode::Validation);

    let error = tasks::list_tasks_page_in(
        &database,
        ListTasksPageInput {
            status: None,
            cursor: None,
            limit: Some(0),
        },
    )
    .unwrap_err();
    assert_eq!(error.code, CommandErrorCode::Validation);
}

fn inbox_input(
    external_id: &str,
    category: &str,
    title: &str,
    hour: u32,
) -> IngestInboxMessageInput {
    // 「昨天这个点」。写死日期会在 14 天试跑窗口滑过去之后变成定时炸弹。
    let occurred_at = format!(
        "{}{hour:02}:00:00.000Z",
        (chrono::Utc::now() - chrono::Duration::days(1)).format("%Y-%m-%dT")
    );
    IngestInboxMessageInput {
        external_id: external_id.into(),
        external_updated_at: Some(occurred_at.clone()),
        category: category.into(),
        title: title.into(),
        summary: Some("摘要".into()),
        body: None,
        url: Some(format!("https://example.com/{external_id}")),
        actor: Some("reviewer".into()),
        occurred_at: Some(occurred_at),
        related_kind: None,
        related_id: None,
        payload_json: None,
    }
}

#[test]
fn inbox_commands_ingest_triage_and_convert_exactly_once() {
    let database = Database::in_memory().unwrap();
    let mut ids = Vec::new();
    for (index, category) in ["mention", "ci_failed", "release"].iter().enumerate() {
        let message = inbox::ingest_inbox_message_in(
            &database,
            inbox_input(
                &format!("notice-{index}"),
                category,
                &format!("通知 {index}"),
                index as u32,
            ),
        )
        .unwrap();
        assert_eq!(message.read_at, None);
        assert_eq!(message.triaged_at, None);
        ids.push(message.id);
    }

    let counts =
        inbox::count_inbox_messages_in(&database, CountInboxMessagesInput::default()).unwrap();
    assert_eq!(
        (
            counts.all,
            counts.pending,
            counts.task,
            counts.dismissed,
            counts.unread
        ),
        (3, 3, 0, 0, 3),
        "every ingested message starts pending and unread"
    );

    let sources = inbox::list_inbox_sources_in(&database).unwrap();
    assert_eq!(sources.len(), 1, "manual source is reused across ingests");
    assert_eq!(sources[0].kind, InboxSourceKind::Manual);

    let read =
        inbox::mark_inbox_message_read_in(&database, IdInput { id: ids[0].clone() }).unwrap();
    assert!(
        read.read_at.is_some(),
        "read stamps read_at, not triaged_at"
    );
    assert_eq!(read.triaged_at, None);
    assert_eq!(
        inbox::count_inbox_messages_in(&database, CountInboxMessagesInput::default())
            .unwrap()
            .unread,
        2
    );

    let unread =
        inbox::mark_inbox_message_unread_in(&database, IdInput { id: ids[0].clone() }).unwrap();
    assert_eq!(unread.read_at, None);

    let page = inbox::list_inbox_messages_page_in(
        &database,
        ListInboxMessagesInput {
            tab: Some("pending".into()),
            unread_only: true,
            category: None,
            source_id: None,
            cursor: None,
            limit: Some(2),
        },
    )
    .unwrap();
    assert_eq!(page.messages.len(), 2);
    assert!(
        page.has_more,
        "three messages do not fit in one page of two"
    );
    let next = inbox::list_inbox_messages_page_in(
        &database,
        ListInboxMessagesInput {
            tab: Some("pending".into()),
            unread_only: true,
            category: None,
            source_id: None,
            cursor: page.next_cursor,
            limit: Some(2),
        },
    )
    .unwrap();
    assert_eq!(next.messages.len(), 1, "cursor walks to the last page");
    assert!(!next.has_more);

    let filtered = inbox::list_inbox_messages_page_in(
        &database,
        ListInboxMessagesInput {
            tab: Some("all".into()),
            unread_only: false,
            category: Some("release".into()),
            source_id: None,
            cursor: None,
            limit: None,
        },
    )
    .unwrap();
    assert_eq!(filtered.messages.len(), 1, "category filter reaches SQL");

    let dismissed =
        inbox::dismiss_inbox_message_in(&database, IdInput { id: ids[0].clone() }).unwrap();
    assert_eq!(dismissed.triage_outcome, Some(TriageOutcome::Dismissed));
    assert!(dismissed.triaged_at.is_some());
    assert!(
        dismissed.read_at.is_some(),
        "dismiss implies read, so the unread badge drops"
    );
    assert_eq!(
        inbox::count_inbox_messages_in(&database, CountInboxMessagesInput::default())
            .unwrap()
            .pending,
        2
    );

    let task =
        inbox::convert_inbox_message_to_task_in(&database, IdInput { id: ids[1].clone() }).unwrap();
    assert_eq!(task.title, "通知 1");
    assert_eq!(task.origin_kind.as_deref(), Some("inbox"));
    assert_eq!(task.origin_id.as_deref(), Some(ids[1].as_str()));
    assert_eq!(
        task.origin_source_kind.as_deref(),
        Some("manual"),
        "the task carries the source kind so the list can name it without a lookup"
    );
    assert_eq!(
        task.note.as_deref(),
        Some("摘要\n\nhttps://example.com/notice-1"),
        "the task note carries the summary and the source link"
    );

    let counts =
        inbox::count_inbox_messages_in(&database, CountInboxMessagesInput::default()).unwrap();
    assert_eq!(
        (
            counts.all,
            counts.pending,
            counts.task,
            counts.dismissed,
            counts.unread
        ),
        (3, 1, 1, 1, 2),
        "three tabs are exclusive and add up to all; dismiss clears unread too"
    );

    let list_tab = |tab: &str| {
        inbox::list_inbox_messages_page_in(
            &database,
            ListInboxMessagesInput {
                tab: Some(tab.into()),
                unread_only: false,
                category: None,
                source_id: None,
                cursor: None,
                limit: None,
            },
        )
        .unwrap()
    };
    assert_eq!(
        list_tab("pending").messages.len(),
        1,
        "only the untouched message stays pending"
    );
    assert_eq!(
        list_tab("task")
            .messages
            .first()
            .map(|item| item.id.as_str()),
        Some(ids[1].as_str())
    );
    assert_eq!(
        list_tab("dismissed")
            .messages
            .first()
            .map(|item| item.id.as_str()),
        Some(ids[0].as_str())
    );
    assert_eq!(list_tab("all").messages.len(), 3);

    let error = inbox::list_inbox_messages_page_in(
        &database,
        ListInboxMessagesInput {
            tab: Some("triaged".into()),
            unread_only: false,
            category: None,
            source_id: None,
            cursor: None,
            limit: None,
        },
    )
    .unwrap_err();
    assert_eq!(
        error.code,
        CommandErrorCode::Validation,
        "an unknown tab is rejected instead of silently falling back to all"
    );

    let again =
        inbox::convert_inbox_message_to_task_in(&database, IdInput { id: ids[1].clone() }).unwrap();
    assert_eq!(again.id, task.id, "repeat conversion returns the same task");

    let error = inbox::convert_inbox_message_to_task_in(&database, IdInput { id: ids[0].clone() })
        .unwrap_err();
    assert_eq!(
        error.code,
        CommandErrorCode::Validation,
        "a dismissed message cannot be converted"
    );

    let revived = inbox::ingest_inbox_message_in(
        &database,
        inbox_input("notice-0", "mention", "通知 0（更新）", 5),
    )
    .unwrap();
    assert_eq!(
        revived.triage_outcome,
        Some(TriageOutcome::Dismissed),
        "re-ingest keeps the triage result"
    );

    let error = inbox::ingest_inbox_message_in(
        &database,
        IngestInboxMessageInput {
            title: "   ".into(),
            ..inbox_input("notice-blank", "mention", "占位", 6)
        },
    )
    .unwrap_err();
    assert_eq!(error.code, CommandErrorCode::Validation);
    assert_eq!(error.message, "title cannot be empty");

    let error = inbox::ingest_inbox_message_in(
        &database,
        IngestInboxMessageInput {
            payload_json: Some("{not json".into()),
            ..inbox_input("notice-payload", "mention", "坏 payload", 7)
        },
    )
    .unwrap_err();
    assert_eq!(error.code, CommandErrorCode::Validation);
    assert_eq!(error.message, "payloadJson must be valid JSON");
}

#[test]
fn inbox_counts_follow_category_but_not_the_active_tab() {
    let database = Database::in_memory().unwrap();
    for (index, category) in ["mention", "mention", "ci_failed"].iter().enumerate() {
        inbox::ingest_inbox_message_in(
            &database,
            inbox_input(
                &format!("count-{index}"),
                category,
                &format!("计数 {index}"),
                index as u32,
            ),
        )
        .unwrap();
    }

    let all =
        inbox::count_inbox_messages_in(&database, CountInboxMessagesInput::default()).unwrap();
    assert_eq!((all.all, all.pending), (3, 3));

    let mentions = inbox::count_inbox_messages_in(
        &database,
        CountInboxMessagesInput {
            source_id: None,
            category: Some("mention".into()),
        },
    )
    .unwrap();
    assert_eq!(
        (
            mentions.all,
            mentions.pending,
            mentions.task,
            mentions.dismissed
        ),
        (2, 2, 0, 0),
        "counts follow the category filter so tabs still add up to all"
    );

    let blank = inbox::count_inbox_messages_in(
        &database,
        CountInboxMessagesInput {
            source_id: Some("   ".into()),
            category: None,
        },
    )
    .unwrap();
    assert_eq!(blank.all, 3, "a blank source filter means no filter");
}

#[test]
fn get_inbox_message_returns_the_row_and_reports_missing_ids() {
    let database = Database::in_memory().unwrap();
    let created = inbox::ingest_inbox_message_in(
        &database,
        inbox_input("notice-get", "mention", "详情消息", 1),
    )
    .unwrap();

    let loaded = inbox::get_inbox_message_in(
        &database,
        IdInput {
            id: created.id.clone(),
        },
    )
    .expect("the message can be loaded by id");
    assert_eq!(loaded.id, created.id);
    assert_eq!(loaded.title, "详情消息");
    assert_eq!(loaded.source_id, created.source_id);

    let error = inbox::get_inbox_message_in(
        &database,
        IdInput {
            id: "missing".into(),
        },
    )
    .unwrap_err();
    assert_eq!(error.code, CommandErrorCode::NotFound);

    // 空 id 在校验层就被拒绝，不会落到 SQL。
    let error = inbox::get_inbox_message_in(&database, IdInput { id: "  ".into() }).unwrap_err();
    assert_eq!(error.code, CommandErrorCode::Validation);
}

#[test]
fn marking_a_notification_read_enqueues_the_write_back_and_unread_cancels_it() {
    let database = Database::in_memory().unwrap();
    let source = database.inbox_sources().ensure_github().unwrap();
    let message = database
        .inbox_messages()
        .ingest(crate::domain::NewInboxMessage {
            source_id: source.id.clone(),
            external_id: "4242".into(),
            external_updated_at: Some("2026-11-26T09:00:00Z".into()),
            category: "mention".into(),
            title: "评审请求".into(),
            summary: Some("TencentCloud/Octop · 请求你评审".into()),
            body: None,
            url: Some("https://github.com/TencentCloud/Octop/pull/482".into()),
            actor: None,
            occurred_at: Some("2026-11-26T09:00:00Z".into()),
            related_kind: None,
            related_id: None,
            payload_json: None,
        })
        .unwrap()
        .message;

    let read = inbox::mark_inbox_message_read_in(
        &database,
        IdInput {
            id: message.id.clone(),
        },
    )
    .unwrap();
    assert!(read.read_at.is_some(), "the local read state is written");
    assert_eq!(
        inbox::get_inbox_read_back_status_in(&database)
            .unwrap()
            .pending,
        1,
        "a github notification is queued for the remote write"
    );

    // 改回未读会撤销还没写出去的意图，避免远端被标已读、本地却显示未读。
    inbox::mark_inbox_message_unread_in(
        &database,
        IdInput {
            id: message.id.clone(),
        },
    )
    .unwrap();
    let status = inbox::get_inbox_read_back_status_in(&database).unwrap();
    assert_eq!((status.pending, status.blocked), (0, 0));

    // 人工来源没有远端可写，不入队。
    let manual =
        inbox::ingest_inbox_message_in(&database, inbox_input("manual-1", "mention", "手动", 1))
            .unwrap();
    inbox::mark_inbox_message_read_in(&database, IdInput { id: manual.id }).unwrap();
    assert_eq!(
        inbox::get_inbox_read_back_status_in(&database)
            .unwrap()
            .pending,
        0
    );
}

fn pending_scope() -> InboxScopeInput {
    InboxScopeInput {
        tab: Some("pending".into()),
        unread_only: false,
        category: None,
        source_id: None,
    }
}

#[test]
fn inbox_actions_apply_in_bulk_and_undo_through_the_command_layer() {
    let database = Database::in_memory().unwrap();
    let mut ids = Vec::new();
    for index in 0..3u32 {
        ids.push(
            inbox::ingest_inbox_message_in(
                &database,
                inbox_input(
                    &format!("bulk-{index}"),
                    "mention",
                    &format!("批量 {index}"),
                    index,
                ),
            )
            .unwrap()
            .id,
        );
    }

    let dismissed = inbox::apply_inbox_action_in(
        &database,
        ApplyInboxActionInput {
            action: "dismiss".into(),
            ids: Some(vec![ids[0].clone(), ids[1].clone(), ids[0].clone()]),
            scope: None,
            expected_count: None,
        },
    )
    .unwrap();
    assert_eq!(
        dismissed.applied_ids,
        vec![ids[0].clone(), ids[1].clone()],
        "duplicate ids are collapsed and each message is applied once"
    );
    assert_eq!(dismissed.skipped, 0);
    assert_eq!(
        inbox::count_inbox_messages_in(&database, CountInboxMessagesInput::default())
            .unwrap()
            .pending,
        1
    );

    let undone = inbox::undo_inbox_action_in(
        &database,
        UndoInboxActionInput {
            action: "dismiss".into(),
            ids: dismissed.applied_ids.clone(),
            task_ids: Vec::new(),
        },
    )
    .unwrap();
    assert_eq!(undone.applied_ids.len(), 2);
    assert_eq!(
        inbox::count_inbox_messages_in(&database, CountInboxMessagesInput::default())
            .unwrap()
            .pending,
        3,
        "undo puts the counts back where they started"
    );

    // 跨页「选择全部」：条数对不上先报实际数字，对得上才执行。
    let stale = inbox::apply_inbox_action_in(
        &database,
        ApplyInboxActionInput {
            action: "read".into(),
            ids: None,
            scope: Some(pending_scope()),
            expected_count: Some(1),
        },
    )
    .unwrap();
    assert_eq!(stale.stale_count, Some(3));
    assert!(stale.applied_ids.is_empty());

    let applied = inbox::apply_inbox_action_in(
        &database,
        ApplyInboxActionInput {
            action: "read".into(),
            ids: None,
            scope: Some(pending_scope()),
            expected_count: Some(3),
        },
    )
    .unwrap();
    assert_eq!(applied.applied_ids.len(), 3);
    assert_eq!(
        inbox::count_inbox_messages_in(&database, CountInboxMessagesInput::default())
            .unwrap()
            .unread,
        0
    );
}

#[test]
fn inbox_action_inputs_reject_ambiguous_or_unbounded_targets() {
    let both = ApplyInboxActionInput {
        action: "read".into(),
        ids: Some(vec!["message".into()]),
        scope: Some(pending_scope()),
        expected_count: None,
    }
    .validate()
    .unwrap_err();
    assert_eq!(both.code, CommandErrorCode::Validation);

    let neither = ApplyInboxActionInput {
        action: "read".into(),
        ids: None,
        scope: None,
        expected_count: None,
    }
    .validate()
    .unwrap_err();
    assert_eq!(neither.code, CommandErrorCode::Validation);

    let blank = ApplyInboxActionInput {
        action: "read".into(),
        ids: Some(vec!["  ".into()]),
        scope: None,
        expected_count: None,
    }
    .validate()
    .unwrap_err();
    assert_eq!(blank.message, "ids entry cannot be empty");

    let unknown = ApplyInboxActionInput {
        action: "archive".into(),
        ids: Some(vec!["message".into()]),
        scope: None,
        expected_count: None,
    }
    .validate()
    .unwrap_err();
    assert_eq!(unknown.code, CommandErrorCode::Validation);

    // 转待办只用勾选的 id，不接受跨页全选：撤销它只是解绑，待办会留下。
    let task_scope = ApplyInboxActionInput {
        action: "task".into(),
        ids: None,
        scope: Some(pending_scope()),
        expected_count: Some(3),
    }
    .validate()
    .unwrap_err();
    assert_eq!(task_scope.code, CommandErrorCode::Validation);

    let missing_expected = ApplyInboxActionInput {
        action: "dismiss".into(),
        ids: None,
        scope: Some(pending_scope()),
        expected_count: None,
    }
    .validate()
    .unwrap_err();
    assert_eq!(missing_expected.code, CommandErrorCode::Validation);

    let too_many = ApplyInboxActionInput {
        action: "task".into(),
        ids: Some((0..51).map(|index| format!("message-{index}")).collect()),
        scope: None,
        expected_count: None,
    }
    .validate()
    .unwrap_err();
    assert_eq!(too_many.code, CommandErrorCode::Validation);
}

fn dismiss_rule(title_contains: &str) -> SaveInboxRuleInput {
    SaveInboxRuleInput {
        id: None,
        source_id: None,
        category: None,
        actor_contains: None,
        title_contains: Some(title_contains.into()),
        action: "dismiss".into(),
        enabled: None,
    }
}

/// 规则验收：命中 2 条、留下 1 条待处理；关掉开关后新消息恢复正常。
#[test]
fn inbox_rules_triage_new_messages_and_can_be_switched_off() {
    let database = Database::in_memory().unwrap();

    // 空条件不能保存：一条没有条件的规则会吞掉整个收件箱。
    let error = inbox::save_inbox_rule_in(
        &database,
        SaveInboxRuleInput {
            id: None,
            source_id: None,
            category: None,
            actor_contains: None,
            title_contains: None,
            action: "dismiss".into(),
            enabled: None,
        },
    )
    .unwrap_err();
    assert_eq!(error.code, CommandErrorCode::Validation);

    let rule = inbox::save_inbox_rule_in(&database, dismiss_rule("Dependabot")).unwrap();
    assert!(rule.enabled);
    assert_eq!(rule.hit_count, 0);

    // 试跑：还没有消息时两个数都是 0。
    let preview = inbox::preview_inbox_rule_in(
        &database,
        InboxRuleFilterInput {
            title_contains: Some("Dependabot".into()),
            ..InboxRuleFilterInput::default()
        },
    )
    .unwrap();
    assert_eq!((preview.match_count, preview.pending_count), (0, 0));

    // 两条命中（其中一条小写，验证不区分大小写），一条不命中。
    let hit = inbox::ingest_inbox_message_in(
        &database,
        inbox_input("dep-1", "release", "Dependabot 升级了 serde", 1),
    )
    .unwrap();
    assert_eq!(hit.triage_outcome, Some(TriageOutcome::Dismissed));
    assert_eq!(
        hit.triage_by.as_deref(),
        Some("rule"),
        "入库即被规则处理，并标出来源"
    );
    let lowercase = inbox::ingest_inbox_message_in(
        &database,
        inbox_input("dep-2", "release", "dependabot 升级了 axum", 2),
    )
    .unwrap();
    assert_eq!(lowercase.triage_outcome, Some(TriageOutcome::Dismissed));
    let pending = inbox::ingest_inbox_message_in(
        &database,
        inbox_input("mention-1", "mention", "有人在 PR #490 里 @ 了你", 3),
    )
    .unwrap();
    assert_eq!(pending.triaged_at, None);

    let counts =
        inbox::count_inbox_messages_in(&database, CountInboxMessagesInput::default()).unwrap();
    assert_eq!(
        (counts.all, counts.pending, counts.dismissed),
        (3, 1, 2),
        "two messages are dismissed by the rule, one stays pending"
    );

    // 试跑报的是「还会被改动」的条数：两条都已经处理过，所以待处理是 0。
    let preview = inbox::preview_inbox_rule_in(
        &database,
        InboxRuleFilterInput {
            title_contains: Some("Dependabot".into()),
            ..InboxRuleFilterInput::default()
        },
    )
    .unwrap();
    assert_eq!((preview.match_count, preview.pending_count), (2, 0));

    // 重新同步同一条消息不是新消息：状态不被改写，命中数也不涨。
    let again = inbox::ingest_inbox_message_in(
        &database,
        inbox_input("dep-1", "release", "Dependabot 升级了 serde", 1),
    )
    .unwrap();
    assert_eq!(again.triage_outcome, Some(TriageOutcome::Dismissed));
    assert_eq!(
        inbox::list_inbox_rules_in(&database).unwrap()[0].hit_count,
        2
    );

    // 关掉开关：新消息回到待处理。
    inbox::save_inbox_rule_in(
        &database,
        SaveInboxRuleInput {
            id: Some(rule.id.clone()),
            enabled: Some(false),
            ..dismiss_rule("Dependabot")
        },
    )
    .unwrap();
    let after = inbox::ingest_inbox_message_in(
        &database,
        inbox_input("dep-3", "release", "Dependabot 升级了 tokio", 4),
    )
    .unwrap();
    assert_eq!(
        after.triaged_at, None,
        "switching the rule off restores the old behaviour"
    );

    let remaining = inbox::delete_inbox_rule_in(
        &database,
        IdInput {
            id: rule.id.clone(),
        },
    )
    .unwrap();
    assert!(remaining.is_empty());
    assert_eq!(
        inbox::delete_inbox_rule_in(&database, IdInput { id: rule.id })
            .unwrap_err()
            .code,
        CommandErrorCode::NotFound
    );
}

#[test]
fn rename_agent_conversation_input_trims_and_validates_title() {
    let input = super::dto::parse_input::<RenameAgentConversationInput>(Some(json!({
        "conversationId": " c1 ",
        "title": "  我的会话  "
    })))
    .unwrap();
    let (id, title) = input.validate().unwrap();
    assert_eq!(id, "c1");
    assert_eq!(title, "我的会话");

    let empty = super::dto::parse_input::<RenameAgentConversationInput>(Some(json!({
        "conversationId": "c1",
        "title": "   "
    })))
    .unwrap();
    assert_eq!(
        empty.validate().unwrap_err().code,
        CommandErrorCode::Validation
    );

    let long = super::dto::parse_input::<RenameAgentConversationInput>(Some(json!({
        "conversationId": "c1",
        "title": "字".repeat(81)
    })))
    .unwrap();
    assert_eq!(
        long.validate().unwrap_err().code,
        CommandErrorCode::Validation
    );
}

#[test]
fn router_provider_and_route_commands_save_independently() {
    use super::dto::{DeleteRouterProviderInput, SaveRouterProviderInput, SaveRouterRoutesInput};
    use crate::{
        application::agent::RouterConfigService,
        commands::agent,
        infrastructure::agent::router::{ProviderSection, RouteSection},
    };

    let dir = std::env::temp_dir().join(format!("tomatodesk-router-cmd-{}", uuid::Uuid::new_v4()));
    let service = RouterConfigService::new(dir.join("router.toml"), 18799);

    let mut relay = ProviderSection::new("relay");
    relay.base_url = "http://127.0.0.1:1/v1".into();
    let saved = agent::save_router_provider_in(
        &service,
        SaveRouterProviderInput {
            provider: relay,
            original_id: None,
            key: String::new(),
            clear_key: false,
            expected_hash: None,
        },
    )
    .expect("save provider");
    assert!(saved.saved, "{}", saved.message);

    let saved = agent::save_router_routes_in(
        &service,
        SaveRouterRoutesInput {
            routes: vec![RouteSection {
                model: "*".into(),
                chain: vec!["relay".into()],
            }],
            expected_hash: None,
        },
    )
    .expect("save routes");
    assert!(saved.saved, "{}", saved.message);

    let rejected = agent::delete_router_provider_in(
        &service,
        DeleteRouterProviderInput {
            provider_id: "relay".into(),
            expected_hash: None,
        },
    )
    .expect("delete should run");
    assert!(!rejected.saved);
    assert!(rejected.message.contains("变空"), "{}", rejected.message);

    let mut backup = ProviderSection::new("backup");
    backup.base_url = "http://127.0.0.1:2/v1".into();
    let saved = agent::save_router_provider_in(
        &service,
        SaveRouterProviderInput {
            provider: backup,
            original_id: None,
            key: String::new(),
            clear_key: false,
            expected_hash: None,
        },
    )
    .expect("save backup");
    assert!(saved.saved, "{}", saved.message);

    let saved = agent::save_router_routes_in(
        &service,
        SaveRouterRoutesInput {
            routes: vec![RouteSection {
                model: "*".into(),
                chain: vec!["relay".into(), "backup".into()],
            }],
            expected_hash: None,
        },
    )
    .expect("save routes");
    assert!(saved.saved, "{}", saved.message);

    let deleted = agent::delete_router_provider_in(
        &service,
        DeleteRouterProviderInput {
            provider_id: "relay".into(),
            expected_hash: None,
        },
    )
    .expect("delete should run");
    assert!(deleted.saved, "{}", deleted.message);
    let view = service.view().expect("view");
    assert_eq!(view.config.providers.len(), 1);
    assert_eq!(view.config.providers[0].id, "backup");
    assert_eq!(view.config.routes[0].chain, vec!["backup".to_string()]);
}

#[test]
fn router_partial_save_inputs_accept_camel_case_and_reject_bad_shapes() {
    use super::dto::{SaveRouterProviderInput, SaveRouterRoutesInput};

    let input = super::dto::parse_input::<SaveRouterProviderInput>(Some(json!({
        "provider": {
            "id": " relay ",
            "name": " Relay ",
            "base_url": " http://127.0.0.1:1/v1 "
        },
        "originalId": " old ",
        "key": "   ",
        "clearKey": false,
        "expectedHash": "abc"
    })))
    .unwrap();
    let validated = input.validate().unwrap();
    assert_eq!(validated.provider.id, "relay");
    assert_eq!(validated.provider.name.as_deref(), Some("Relay"));
    assert_eq!(validated.provider.base_url, "http://127.0.0.1:1/v1");
    assert_eq!(validated.original_id.as_deref(), Some("old"));
    assert_eq!(validated.key, "");
    assert!(!validated.clear_key);
    assert_eq!(validated.expected_hash.as_deref(), Some("abc"));

    let bad_url = super::dto::parse_input::<SaveRouterProviderInput>(Some(json!({
        "provider": { "id": "relay", "base_url": "ftp://example.com" }
    })))
    .unwrap();
    assert_eq!(
        bad_url.validate().unwrap_err().code,
        CommandErrorCode::Validation
    );

    let empty_chain = super::dto::parse_input::<SaveRouterRoutesInput>(Some(json!({
        "routes": [{ "model": " * ", "chain": ["  "] }]
    })))
    .unwrap();
    assert_eq!(
        empty_chain.validate().unwrap_err().code,
        CommandErrorCode::Validation
    );

    let routes = super::dto::parse_input::<SaveRouterRoutesInput>(Some(json!({
        "routes": [{ "model": " * ", "chain": [" relay "] }]
    })))
    .unwrap();
    let (routes, hash) = routes.validate().unwrap();
    assert_eq!(routes[0].model, "*");
    assert_eq!(routes[0].chain, vec!["relay".to_string()]);
    assert!(hash.is_none());
}

#[test]
fn agent_model_and_preference_inputs_validate_camel_case() {
    use super::dto::{
        SetAgentConversationModelInput, SetAgentLastModelInput, SetAgentProviderInput,
    };

    let input = super::dto::parse_input::<SetAgentConversationModelInput>(Some(json!({
        "conversationId": " c1 ",
        "model": " m2 "
    })))
    .unwrap();
    let (id, model) = input.validate().unwrap();
    assert_eq!(id, "c1");
    assert_eq!(model, "m2");

    let empty_model = super::dto::parse_input::<SetAgentConversationModelInput>(Some(json!({
        "conversationId": "c1",
        "model": "   "
    })))
    .unwrap();
    assert_eq!(
        empty_model.validate().unwrap_err().code,
        CommandErrorCode::Validation
    );

    let provider = super::dto::parse_input::<SetAgentProviderInput>(Some(json!({
        "providerId": " codex "
    })))
    .unwrap();
    assert_eq!(provider.validate().unwrap().as_deref(), Some("codex"));

    let auto = super::dto::parse_input::<SetAgentProviderInput>(Some(json!({}))).unwrap();
    assert!(auto.validate().unwrap().is_none());

    let last_model = super::dto::parse_input::<SetAgentLastModelInput>(Some(json!({
        "model": " m2 "
    })))
    .unwrap();
    assert_eq!(last_model.validate().unwrap(), "m2");

    let blank = super::dto::parse_input::<SetAgentLastModelInput>(Some(json!({
        "model": " "
    })))
    .unwrap();
    assert_eq!(
        blank.validate().unwrap_err().code,
        CommandErrorCode::Validation
    );
}
