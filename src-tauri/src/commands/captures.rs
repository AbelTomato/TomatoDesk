use reqwest::Url;
use serde::Serialize;
use tauri::{AppHandle, State};

use crate::{
    application,
    domain::{
        Capture, CaptureBody, CaptureCounts, CaptureKind, CapturePage, CaptureSummary, EnrichState,
        LabelSource, NewCapture,
    },
    infrastructure::{db::Database, web_metadata::fetch_web_text},
};

use super::{
    dto::{
        ArchiveCapturesInput, CountCapturesInput, CreateCaptureInput, DeleteCapturesInput, IdInput,
        ListCapturesPageInput, SearchCapturesInput, UpdateCaptureInput, parse_input,
    },
    error::{CommandError, CommandResult},
};

/** 删除结果：只回真正删掉的行数，缺失的 id 不算失败。 */
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeleteCapturesResult {
    pub deleted: usize,
}

/** 比较标题/摘要时忽略首尾空格并把空串视作 null：前端保存会 trim，直接比原值会误判。 */
fn normalized_label(value: &Option<String>) -> Option<&str> {
    value
        .as_deref()
        .map(str::trim)
        .filter(|text| !text.is_empty())
}

pub(super) fn create_capture_in(
    database: &Database,
    input: CreateCaptureInput,
) -> CommandResult<Capture> {
    let input = input.validate()?;
    // 笔记类没有正文时，把 note 当作正文；这样仓库页等旧调用点不需要改语义。
    let (note, body) = match input.kind {
        CaptureKind::Note if input.body.is_none() => (None, input.note),
        _ => (input.note, input.body),
    };
    // 显式建链接时标题由调用方给定，视为人工来源；没给标题就还是 URL 推导值。
    let has_title = input
        .title
        .as_deref()
        .is_some_and(|title| !title.trim().is_empty());
    let (label_source, enrich_state) = match input.kind {
        CaptureKind::Link if has_title => (Some(LabelSource::Manual), EnrichState::Skipped),
        CaptureKind::Link => (Some(LabelSource::Url), EnrichState::Skipped),
        CaptureKind::Note => (None, EnrichState::Skipped),
    };
    database
        .captures()
        .create(NewCapture {
            kind: input.kind,
            source: input.source,
            url: input.url,
            title: input.title,
            summary: input.summary,
            note,
            body,
            repo_id: input.repo_id,
            label_source,
            enrich_state,
        })
        .map_err(Into::into)
}

pub(super) fn get_capture_in(database: &Database, input: IdInput) -> CommandResult<Capture> {
    let input = input.validate()?;
    database
        .captures()
        .get(&input.id)
        .map_err(CommandError::from)?
        .ok_or_else(|| CommandError::not_found("capture"))
}

pub(super) fn list_captures_page_in(
    database: &Database,
    input: ListCapturesPageInput,
) -> CommandResult<CapturePage> {
    let query = input.into_query()?;
    database.captures().page(&query).map_err(Into::into)
}

pub(super) fn count_captures_in(
    database: &Database,
    input: CountCapturesInput,
) -> CommandResult<CaptureCounts> {
    database.captures().counts(input.kind).map_err(Into::into)
}

pub(super) fn update_capture_in(
    database: &Database,
    input: UpdateCaptureInput,
) -> CommandResult<Capture> {
    let input = input.validate()?;
    let mut capture = get_capture_in(
        database,
        IdInput {
            id: input.id.clone(),
        },
    )?;
    // 用户改过标题或摘要才归人工所有：后台补全不能再覆盖，也不该继续提示「未能抓取」。
    // 「只改备注」或「打开详情原样保存」不能被判成人工改动，链接从此不再补全。
    let labels_edited = normalized_label(&capture.title) != normalized_label(&input.title)
        || normalized_label(&capture.summary) != normalized_label(&input.summary);
    // 链接正文由回源维护；切换成链接的同一请求也不能覆盖正文。
    if input.kind == CaptureKind::Note {
        capture.body = (!input.body.is_empty()).then_some(input.body);
    }
    capture.kind = input.kind;
    capture.source = input.source;
    capture.url = input.url;
    capture.title = input.title;
    capture.summary = input.summary;
    capture.note = input.note;
    if capture.kind == CaptureKind::Note {
        capture.label_source = None;
        capture.enrich_state = EnrichState::Skipped;
    } else if labels_edited {
        capture.label_source = Some(LabelSource::Manual);
        capture.enrich_state = EnrichState::Skipped;
    }

    if !database
        .captures()
        .update(&capture)
        .map_err(CommandError::from)?
    {
        return Err(CommandError::not_found("capture"));
    }
    get_capture_in(database, IdInput { id: capture.id })
}

pub(super) fn archive_capture_in(database: &Database, input: IdInput) -> CommandResult<Capture> {
    let capture = get_capture_in(database, input)?;
    if !database
        .captures()
        .set_archived(&capture.id, true)
        .map_err(CommandError::from)?
    {
        return Err(CommandError::not_found("capture"));
    }
    get_capture_in(database, IdInput { id: capture.id })
}

pub(super) fn restore_capture_in(database: &Database, input: IdInput) -> CommandResult<Capture> {
    let capture = get_capture_in(database, input)?;
    if !database
        .captures()
        .set_archived(&capture.id, false)
        .map_err(CommandError::from)?
    {
        return Err(CommandError::not_found("capture"));
    }
    get_capture_in(database, IdInput { id: capture.id })
}

pub(super) fn archive_captures_in(
    database: &Database,
    input: ArchiveCapturesInput,
) -> CommandResult<usize> {
    let input = input.validate()?;
    database
        .captures()
        .set_archived_many(&input.ids, input.archived)
        .map_err(Into::into)
}

/// 硬删除：不可逆，单条删除也走这条路（`ids.len() == 1`）。
///
/// 不因缺失 id 报错：另一端已经删掉的行不该挡住整批操作，
/// 调用方拿到的 `deleted` 会比请求条数少，界面据此自行收敛本地列表。
pub(super) fn delete_captures_in(
    database: &Database,
    input: DeleteCapturesInput,
) -> CommandResult<DeleteCapturesResult> {
    let input = input.validate()?;
    let deleted = database
        .captures()
        .delete_many(&input.ids)
        .map_err(CommandError::from)?;
    Ok(DeleteCapturesResult { deleted })
}

pub(super) fn search_captures_in(
    database: &Database,
    input: SearchCapturesInput,
) -> CommandResult<Vec<CaptureSummary>> {
    let input = input.validate()?;
    database.captures().search(&input.query).map_err(Into::into)
}

/// 详情正文按需加载：本地有就返回，链接类为空时回源抓一次并写回缓存，
/// 笔记类只返回本地正文，不触发网络请求。
///
/// 这里是打开面板的快路径，只走 HTTP；拿到的文本过短视为拦截段落丢弃，
/// 不写回——写进去之后就不会再回源，用户看到的是假正文。
/// 需要带会话读全文时走 `fetch_capture_body`。
pub(super) async fn get_capture_body_in(
    database: &Database,
    input: IdInput,
) -> CommandResult<CaptureBody> {
    let input = input.validate()?;
    let body = database
        .captures()
        .get_body(&input.id)
        .map_err(CommandError::from)?
        .ok_or_else(|| CommandError::not_found("capture"))?;

    if body
        .body
        .as_deref()
        .is_some_and(|value| !value.trim().is_empty())
    {
        return Ok(body);
    }
    if body.kind != CaptureKind::Link {
        return Ok(body);
    }
    let Some(url) = body
        .url
        .as_deref()
        .and_then(|value| Url::parse(value).ok())
        .filter(|url| matches!(url.scheme(), "http" | "https"))
    else {
        return Ok(body);
    };
    let Some(text) = fetch_web_text(&url).await else {
        return Ok(body);
    };
    if !application::captures::is_usable_body(&text) {
        return Ok(body);
    }
    database
        .captures()
        .set_body(&body.id, &text)
        .map_err(CommandError::from)?;
    Ok(CaptureBody {
        body: Some(text),
        ..body
    })
}

#[tauri::command]
pub fn create_capture(
    database: State<'_, Database>,
    input: Option<serde_json::Value>,
) -> CommandResult<Capture> {
    create_capture_in(&database, parse_input(input)?)
}

#[tauri::command]
pub fn get_capture(
    database: State<'_, Database>,
    input: Option<serde_json::Value>,
) -> CommandResult<Capture> {
    get_capture_in(&database, parse_input(input)?)
}

#[tauri::command]
pub fn list_captures_page(
    database: State<'_, Database>,
    input: Option<serde_json::Value>,
) -> CommandResult<CapturePage> {
    list_captures_page_in(&database, parse_input(input)?)
}

#[tauri::command]
pub fn count_captures(
    database: State<'_, Database>,
    input: Option<serde_json::Value>,
) -> CommandResult<CaptureCounts> {
    let input = match input {
        Some(value) => serde_json::from_value(value)
            .map_err(|_| CommandError::validation("input is invalid"))?,
        None => CountCapturesInput::default(),
    };
    count_captures_in(&database, input)
}

#[tauri::command]
pub async fn get_capture_body(
    database: State<'_, Database>,
    input: Option<serde_json::Value>,
) -> CommandResult<CaptureBody> {
    get_capture_body_in(&database, parse_input(input)?).await
}

/// 用浏览器读全文：立即返回当前正文，抓取在后台完成。
///
/// 不做成同步返回结果：带会话的抓取要建窗口、等渲染，十几秒都可能，详情页不该为此卡住。
/// 结果通过 `capture-body-ready` / `capture-body-failed` 事件推回。
#[tauri::command]
pub async fn fetch_capture_body(
    app: AppHandle,
    database: State<'_, Database>,
    input: Option<serde_json::Value>,
) -> CommandResult<CaptureBody> {
    let input = parse_input::<IdInput>(input)?.validate()?;
    let body = database
        .captures()
        .get_body(&input.id)
        .map_err(CommandError::from)?
        .ok_or_else(|| CommandError::not_found("capture"))?;

    let has_body = body
        .body
        .as_deref()
        .is_some_and(|value| !value.trim().is_empty());
    if body.kind == CaptureKind::Link && !has_body {
        let fetchable = body
            .url
            .as_deref()
            .and_then(|value| Url::parse(value).ok())
            .is_some_and(|url| matches!(url.scheme(), "http" | "https"));
        if !fetchable {
            return Err(CommandError::validation("这条随手记没有可读取的链接"));
        }
        application::captures::spawn_body_fetch(database.inner().clone(), app, body.id.clone());
    }
    Ok(body)
}

#[tauri::command]
pub fn update_capture(
    database: State<'_, Database>,
    input: Option<serde_json::Value>,
) -> CommandResult<Capture> {
    update_capture_in(&database, parse_input(input)?)
}

#[tauri::command]
pub fn archive_capture(
    database: State<'_, Database>,
    input: Option<serde_json::Value>,
) -> CommandResult<Capture> {
    archive_capture_in(&database, parse_input(input)?)
}

#[tauri::command]
pub fn restore_capture(
    database: State<'_, Database>,
    input: Option<serde_json::Value>,
) -> CommandResult<Capture> {
    restore_capture_in(&database, parse_input(input)?)
}

#[tauri::command]
pub fn archive_captures(
    database: State<'_, Database>,
    input: Option<serde_json::Value>,
) -> CommandResult<usize> {
    archive_captures_in(&database, parse_input(input)?)
}

#[tauri::command]
pub fn delete_captures(
    database: State<'_, Database>,
    input: Option<serde_json::Value>,
) -> CommandResult<DeleteCapturesResult> {
    delete_captures_in(&database, parse_input(input)?)
}

#[tauri::command]
pub fn search_captures(
    database: State<'_, Database>,
    input: Option<serde_json::Value>,
) -> CommandResult<Vec<CaptureSummary>> {
    search_captures_in(&database, parse_input(input)?)
}

/// 重新抓一次标题：登录墙站点在用户登录后走这条路径。
///
/// 立即把状态改成 pending 并返回，抓取结果通过 `capture-enriched` /
/// `capture-enrich-failed` 事件推给界面。
#[tauri::command]
pub fn retry_capture_enrich(
    app: AppHandle,
    database: State<'_, Database>,
    input: Option<serde_json::Value>,
) -> CommandResult<Capture> {
    let input = parse_input::<IdInput>(input)?.validate()?;
    let capture = get_capture_in(&database, IdInput { id: input.id })?;
    if capture.kind != CaptureKind::Link {
        return Err(CommandError::validation("只有链接类随手记需要抓取标题"));
    }
    let url = application::captures::capture_link_url(&capture)
        .ok_or_else(|| CommandError::validation("这条随手记没有可抓取的链接"))?;

    application::captures::retry_link_enrichment(&database, &app, &capture, url)
        .map_err(CommandError::from)?;
    get_capture_in(&database, IdInput { id: capture.id })
}

/// 打开可见的登录窗口，用户在窗口里自行登录；关闭窗口后自动重试一次抓取。
///
/// 与设置页那个入口同一条约束：**必须是 `async`**，否则 `build()` 会在 IPC 回调里
/// 同步执行，等于在 WebView2 事件回调里再建 WebView2，直接卡死主线程。
#[tauri::command]
pub async fn open_capture_login(
    app: AppHandle,
    database: State<'_, Database>,
    input: Option<serde_json::Value>,
) -> CommandResult<()> {
    let input = parse_input::<IdInput>(input)?.validate()?;
    let capture = get_capture_in(&database, IdInput { id: input.id })?;
    let url = application::captures::capture_link_url(&capture)
        .ok_or_else(|| CommandError::validation("这条随手记没有可抓取的链接"))?;

    let database = database.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        application::captures::open_login_window(database, app, &capture, url)
    })
    .await
    .map_err(|error| CommandError::internal(format!("打开登录窗口失败：{error}")))?
    .map_err(CommandError::internal)
}
