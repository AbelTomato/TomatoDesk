use serde::{Deserialize, Serialize};
use std::str::FromStr;

use super::cursor::KeysetCursor;
use super::tag::TagRef;

/// 随手记列表沿用同一套键集游标编码。
pub type CaptureCursor = KeysetCursor;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CaptureKind {
    Note,
    Link,
}

impl CaptureKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Note => "note",
            Self::Link => "link",
        }
    }
}

impl FromStr for CaptureKind {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "note" => Ok(Self::Note),
            "link" => Ok(Self::Link),
            // 0003 已清空 GitHub 条目，但旧库的 CHECK 仍保留该取值。
            "github" => Err("github items are no longer supported".into()),
            _ => Err(format!("unknown capture kind: {value}")),
        }
    }
}

/// 链接标题与摘要的来源。声明顺序就是可信度顺序：只能向上升级，`manual` 永不被覆盖。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LabelSource {
    /// URL 推导：站点、路径与查询词，最低可信度。
    Url,
    /// 剪贴板里的 HTML 锚文本。
    Clipboard,
    /// 通用 HTTP 抓取的 `meta` / `og` 标签。
    HttpMeta,
    /// 站点适配器（oEmbed / 公开 API）。
    SiteApi,
    /// 内嵌浏览器的登录会话读到的页面标题。
    Webview,
    /// 用户自己改的标题，永不被后台覆盖。
    Manual,
}

impl LabelSource {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Url => "url",
            Self::Clipboard => "clipboard",
            Self::HttpMeta => "http_meta",
            Self::SiteApi => "site_api",
            Self::Webview => "webview",
            Self::Manual => "manual",
        }
    }

    /// 与 SQL 里的 `CASE` 保持一致：数字越大越可信，未知取值按不可覆盖处理。
    pub fn rank(self) -> i64 {
        self as i64
    }
}

impl FromStr for LabelSource {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "url" => Ok(Self::Url),
            "clipboard" => Ok(Self::Clipboard),
            "http_meta" => Ok(Self::HttpMeta),
            "site_api" => Ok(Self::SiteApi),
            "webview" => Ok(Self::Webview),
            "manual" => Ok(Self::Manual),
            _ => Err(format!("unknown label source: {value}")),
        }
    }
}

/// 链接补全的状态；失败与「需要登录」都要能被界面看到，不能静默退回兜底值。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EnrichState {
    /// 不是链接，或用户已接管标题，不需要补全。
    #[default]
    Skipped,
    /// 已入队，等待后台抓取。
    Pending,
    /// 已拿到可信标签（哪怕是 URL 推导）。
    Resolved,
    /// 抓取失败或超时，可重试。
    Failed,
    /// 站点要求登录，等用户点开可见窗口登录。
    NeedLogin,
}

impl EnrichState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Skipped => "skipped",
            Self::Pending => "pending",
            Self::Resolved => "resolved",
            Self::Failed => "failed",
            Self::NeedLogin => "need_login",
        }
    }
}

impl FromStr for EnrichState {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "skipped" => Ok(Self::Skipped),
            "pending" => Ok(Self::Pending),
            "resolved" => Ok(Self::Resolved),
            "failed" => Ok(Self::Failed),
            "need_login" => Ok(Self::NeedLogin),
            _ => Err(format!("unknown enrich state: {value}")),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CaptureSort {
    Updated,
    Created,
}

impl CaptureSort {
    /// 键集分页使用的排序列，只来自枚举，不接受外部字符串。
    pub fn column(self) -> &'static str {
        match self {
            Self::Updated => "updated_at",
            Self::Created => "created_at",
        }
    }
}

/// 列表用的行投影：不含 body，保证首屏载荷只含索引字段。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CaptureSummary {
    pub id: String,
    pub kind: CaptureKind,
    pub source: String,
    pub url: Option<String>,
    pub title: Option<String>,
    pub summary: Option<String>,
    pub note: Option<String>,
    /// 挂在某个 GitHub 仓库下时指向该仓库，普通随手记为 `None`。
    pub repo_id: Option<String>,
    /// 归档时间；`None` 表示未归档。
    pub archived_at: Option<String>,
    /// 标题的来源；笔记类为 `None`。
    pub label_source: Option<LabelSource>,
    /// 补全状态，列表用来提示「抓取中 / 需要登录 / 未能抓取」。
    pub enrich_state: EnrichState,
    /// 列表行上的标签，按名字排序；由仓储批量回填，不在主查询里 JOIN。
    pub tags: Vec<TagRef>,
    pub created_at: String,
    pub updated_at: String,
}

impl From<&Capture> for CaptureSummary {
    fn from(capture: &Capture) -> Self {
        Self {
            id: capture.id.clone(),
            kind: capture.kind,
            source: capture.source.clone(),
            url: capture.url.clone(),
            title: capture.title.clone(),
            summary: capture.summary.clone(),
            note: capture.note.clone(),
            repo_id: capture.repo_id.clone(),
            archived_at: capture.archived_at.clone(),
            label_source: capture.label_source,
            enrich_state: capture.enrich_state,
            tags: Vec::new(),
            created_at: capture.created_at.clone(),
            updated_at: capture.updated_at.clone(),
        }
    }
}

/// 列表查询：归档筛选、类型、仓库、排序与键集游标全部下沉到 SQL。
#[derive(Debug, Clone)]
pub struct CapturePageQuery {
    /// `None` 表示全部；`Some(false)` 只看未归档；`Some(true)` 只看已归档。
    pub archived: Option<bool>,
    pub kind: Option<CaptureKind>,
    /// 只看挂在某个仓库下的随手记。
    pub repo_id: Option<String>,
    /// 同时带有这些标签（AND）；空表示不筛标签。
    pub tag_ids: Vec<String>,
    pub sort: CaptureSort,
    pub cursor: Option<CaptureCursor>,
    pub limit: u32,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CapturePage {
    pub captures: Vec<CaptureSummary>,
    pub next_cursor: Option<String>,
    pub has_more: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CaptureCounts {
    pub all: i64,
    pub active: i64,
    pub archived: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CaptureBody {
    pub id: String,
    pub kind: CaptureKind,
    pub url: Option<String>,
    pub body: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Capture {
    pub id: String,
    pub kind: CaptureKind,
    pub source: String,
    pub url: Option<String>,
    pub title: Option<String>,
    pub summary: Option<String>,
    pub note: Option<String>,
    pub body: Option<String>,
    pub repo_id: Option<String>,
    pub archived_at: Option<String>,
    pub label_source: Option<LabelSource>,
    pub enrich_state: EnrichState,
    /// 最近一次尝试补全的时间；从未尝试时为 `None`。
    pub enrich_attempted_at: Option<String>,
    /// 连续失败次数，供后续做按站点退避；成功一次即清零。
    pub enrich_failures: i64,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewCapture {
    pub kind: CaptureKind,
    pub source: String,
    pub url: Option<String>,
    pub title: Option<String>,
    pub summary: Option<String>,
    pub note: Option<String>,
    pub body: Option<String>,
    pub repo_id: Option<String>,
    /// 调用方明确知道标题来自哪一层时传入；普通笔记留 `None`。
    pub label_source: Option<LabelSource>,
    pub enrich_state: EnrichState,
}

/// 列表摘要统一截断长度，与迁移里的 `substr(..., 1, 200)` 保持一致。
pub const SUMMARY_MAX_CHARS: usize = 200;

/// 把正文压成一行短摘要：折叠空白后截断，超出部分用省略号收尾。
pub fn excerpt(text: &str) -> Option<String> {
    let collapsed = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.is_empty() {
        return None;
    }
    let mut excerpt = collapsed
        .chars()
        .take(SUMMARY_MAX_CHARS)
        .collect::<String>();
    if collapsed.chars().count() > SUMMARY_MAX_CHARS {
        excerpt.push('…');
    }
    Some(excerpt)
}
