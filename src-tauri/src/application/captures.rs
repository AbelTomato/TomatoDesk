use std::{
    sync::OnceLock,
    time::{Duration, Instant},
};

use reqwest::Url;
use tauri::{AppHandle, Emitter};
use tokio::sync::Semaphore;

use crate::{
    domain::{Capture, CaptureKind, EnrichState, LabelSource, NewCapture, excerpt},
    infrastructure::{
        browser_fetch::{self, Landing},
        db::{Database, DbResult},
        link_label::{LinkLabels, labels_from_url, labels_with_metadata},
        web_metadata::{WebMetadata, fetch_web_metadata, fetch_web_text},
    },
    platform,
};

/// 后台 HTTP 抓取最多同时跑两个：连续收集时不应该把网络和内存一起打满。
const MAX_CONCURRENT_ENRICH: usize = 2;
/// 隐藏窗口全局只开一个：每个 profile 占 7–15 MB，多开只会互相拖慢。
const MAX_CONCURRENT_BROWSER: usize = 1;
/// 超过这个耗时单独记一行，方便看出慢在 HTTP 还是慢在窗口。
const SLOW_ENRICH: Duration = Duration::from_secs(5);
/// 正文写回门槛。
///
/// 低于这个长度的「正文」基本都是「请登录后查看」这类拦截段落或加载占位，
/// 缓存进去之后就不会再回源，用户看到的是一段假正文——比空着更糟。
/// 代价是确实很短的页面会被判成没抓到，此时用户还能打开原链接。
pub(crate) const MIN_BODY_CHARS: usize = 200;

/// 抓到可读的标签。
const ENRICHED_EVENT: &str = "capture-enriched";
/// 抓取失败或需要登录，界面据此把状态显示出来并提供重试。
const ENRICH_FAILED_EVENT: &str = "capture-enrich-failed";
/// 正文已写回，详情页据此刷新正文区。
const BODY_READY_EVENT: &str = "capture-body-ready";
/// 没拿到可信正文（含需要登录），详情页据此给出提示而不是一直转圈。
const BODY_FAILED_EVENT: &str = "capture-body-failed";

/// 入库结果：记录已经可以读，链接类再带一个待补全的地址。
pub(crate) struct Captured {
    pub capture: Capture,
    pub pending_link: Option<Url>,
}

/// 一次补全的结果，决定要不要通知界面刷新那一行。
enum EnrichOutcome {
    /// 标签或状态已落库。
    Done,
    /// 站点要求登录，等用户点开可见窗口。
    NeedLogin,
    /// 抓不到：超时、网络失败或拦截页。
    Failed,
    /// 用户已接管标题，后台不再动它。
    Skipped,
}

impl EnrichOutcome {
    fn as_str(&self) -> &'static str {
        match self {
            Self::Done => "done",
            Self::NeedLogin => "need_login",
            Self::Failed => "failed",
            Self::Skipped => "skipped",
        }
    }
}

/// 随手记入库不等网页抓取：链接先用站点与路径兜底，标题与摘要交给后台补全。
pub(crate) fn capture_clipboard_content(
    database: &Database,
    value: String,
    note: Option<String>,
) -> DbResult<Captured> {
    if let Some(url) = parse_web_url(&value) {
        let stored_url = url.to_string();
        // 抓取失败时也不能留空的标题和摘要：列表里所有链接记录长得一样，
        // 用户就无法分辨。站点、路径和查询词足以在没有元数据时区分它们。
        let labels = labels_from_url(&url);
        let capture = database.captures().create(NewCapture {
            kind: CaptureKind::Link,
            source: "quick_capture".into(),
            url: Some(stored_url),
            title: Some(labels.title),
            summary: Some(labels.summary),
            note,
            body: None,
            repo_id: None,
            // 兜底标签来自 URL；补全成功后按来源升级，不会把用户改过的标题改回去。
            label_source: Some(LabelSource::Url),
            enrich_state: EnrichState::Pending,
        })?;
        return Ok(Captured {
            capture,
            pending_link: Some(url),
        });
    }

    // 笔记类：原文进 body，摘要从正文压出来，note 留给用户补充说明。
    let summary = excerpt(&value);
    let capture = database.captures().create(NewCapture {
        kind: CaptureKind::Note,
        source: "quick_capture".into(),
        url: None,
        title: None,
        summary,
        note: None,
        body: Some(value),
        repo_id: None,
        label_source: None,
        enrich_state: EnrichState::Skipped,
    })?;
    Ok(Captured {
        capture,
        pending_link: None,
    })
}

/// 后台补全刚存下的链接。
pub(crate) fn enrich_link_capture(database: Database, app: AppHandle, capture: Capture, url: Url) {
    spawn_enrichment(database, app, capture.id, url, None);
}

/// 用户点「重试」：先把状态改回 pending 让界面立刻有反馈，再派发一次补全。
pub(crate) fn retry_link_enrichment(
    database: &Database,
    app: &AppHandle,
    capture: &Capture,
    url: Url,
) -> DbResult<()> {
    database
        .captures()
        .set_enrich_state(&capture.id, EnrichState::Pending)?;
    spawn_enrichment(database.clone(), app.clone(), capture.id.clone(), url, None);
    Ok(())
}

/// 打开可见的登录窗口；用户关掉窗口后，如果记录仍在等登录就自动重试一次。
///
/// 只重试一次：登录失败或站点仍拦截时状态会重新落成 `need_login`，由用户决定是否再来。
pub(crate) fn open_login_window(
    database: Database,
    app: AppHandle,
    capture: &Capture,
    url: Url,
) -> Result<(), String> {
    let capture_id = capture.id.clone();
    let retry_app = app.clone();
    let retry_url = url.clone();
    platform::open_browser_login(
        &app,
        &url,
        Some(Box::new(move || {
            spawn_enrichment(
                database.clone(),
                retry_app.clone(),
                capture_id.clone(),
                retry_url.clone(),
                Some(EnrichState::NeedLogin),
            );
        })),
    )
    .map_err(|error| format!("打开登录窗口失败：{error}"))
}

/// 正文是否够格当正文写回。
///
/// 只按长度判断，不做内容识别：拦截段落的措辞会变，长度是唯一稳定的信号。
pub(crate) fn is_usable_body(text: &str) -> bool {
    text.trim().chars().count() >= MIN_BODY_CHARS
}

/// 一次正文抓取的结论，决定要不要发事件、发哪一个。
enum BodyOutcome {
    /// 刚抓到并写回。
    Fetched,
    /// 已有正文或不是链接类，什么都没做。
    Idle,
    /// 站点要求登录，这一轮不抓。
    NeedLogin,
    /// 抓了，但没拿到可信正文。
    Failed,
}

/// 派发一次正文抓取：先 HTTP，不够长再开隐藏窗口。
///
/// 与标题补全分开派发：标题决定这一行怎么显示，正文只在用户显式要求时抓，
/// 不该因为用户点开详情就开浏览器。
pub(crate) fn spawn_body_fetch(database: Database, app: AppHandle, capture_id: String) {
    tauri::async_runtime::spawn(async move {
        match read_capture_body(&database, &app, &capture_id).await {
            // `Idle` 也发 ready：前端已经在等结果，静默会让按钮永远停在「读取中」。
            BodyOutcome::Fetched | BodyOutcome::Idle => {
                let _ = app.emit(BODY_READY_EVENT, &capture_id);
            }
            BodyOutcome::NeedLogin | BodyOutcome::Failed => {
                let _ = app.emit(BODY_FAILED_EVENT, &capture_id);
            }
        }
    });
}

/// 分层读正文：本地 > 无会话 HTTP > 带会话的隐藏窗口。
///
/// 顺序不能反：大多数博客 HTTP 就够，为一条正文开窗口要付几秒和几十兆内存；
/// 但登录墙站点对无会话请求一律 403，只有 WebView 带着用户自己的 cookie 才给内容。
async fn read_capture_body(database: &Database, app: &AppHandle, capture_id: &str) -> BodyOutcome {
    let started = Instant::now();
    let outcome = resolve_body(database, app, capture_id, started).await;
    log_enrich(
        app,
        capture_id,
        format!(
            "正文结束 {} 耗时={}ms",
            match outcome {
                BodyOutcome::Fetched => "fetched",
                BodyOutcome::Idle => "idle",
                BodyOutcome::NeedLogin => "need_login",
                BodyOutcome::Failed => "failed",
            },
            started.elapsed().as_millis()
        ),
    );
    outcome
}

async fn resolve_body(
    database: &Database,
    app: &AppHandle,
    capture_id: &str,
    started: Instant,
) -> BodyOutcome {
    let Ok(Some(body)) = database.captures().get_body(capture_id) else {
        log_enrich(app, capture_id, "正文跳过：找不到记录");
        return BodyOutcome::Idle;
    };
    // 已有正文就不动：可能是用户之前抓的，也可能是笔记原文。
    if body
        .body
        .as_deref()
        .is_some_and(|value| !value.trim().is_empty())
    {
        return BodyOutcome::Idle;
    }
    if body.kind != CaptureKind::Link {
        return BodyOutcome::Idle;
    }
    let Some(url) = body
        .url
        .as_deref()
        .and_then(|value| Url::parse(value).ok())
        .filter(|url| matches!(url.scheme(), "http" | "https"))
    else {
        log_enrich(app, capture_id, "正文跳过：没有可抓取的链接");
        return BodyOutcome::Failed;
    };

    // 标题都没落定时正文必然也不对；等登录的情况更应该先去登录，而不是再开一个窗口。
    // `skipped` 不拦：用户手动改过标题时状态就是它，标题与正文是两件事。
    let state = database
        .captures()
        .get(capture_id)
        .ok()
        .flatten()
        .map(|capture| capture.enrich_state);
    match state {
        Some(EnrichState::NeedLogin) => {
            log_enrich(app, capture_id, "正文跳过：标题仍在等登录");
            return BodyOutcome::NeedLogin;
        }
        Some(EnrichState::Pending) => {
            log_enrich(app, capture_id, "正文跳过：标题还在抓");
            return BodyOutcome::Idle;
        }
        _ => {}
    }
    log_enrich(app, capture_id, format!("正文开始 url={url}"));

    // 第一层：无会话 HTTP。够长就直接用，不为一条正文开窗口。
    match fetch_web_text(&url).await {
        Some(text) if is_usable_body(&text) => {
            log_enrich(
                app,
                capture_id,
                format!(
                    "正文 HTTP 命中 长度={} 耗时={}ms",
                    text.chars().count(),
                    started.elapsed().as_millis()
                ),
            );
            return match database.captures().set_body(capture_id, &text) {
                Ok(_) => BodyOutcome::Fetched,
                Err(error) => {
                    log_enrich(app, capture_id, format!("正文写回失败 {error:?}"));
                    BodyOutcome::Failed
                }
            };
        }
        Some(text) => log_enrich(
            app,
            capture_id,
            format!(
                "正文 HTTP 过短 长度={} 改走浏览器",
                text.trim().chars().count()
            ),
        ),
        None => log_enrich(app, capture_id, "正文 HTTP 未取到内容 改走浏览器"),
    }

    // 第二层：带会话的隐藏窗口。名额与标题补全共用，串行排队。
    let Ok(_permit) = browser_slots().acquire().await else {
        log_enrich(app, capture_id, "正文浏览器名额不可用");
        return BodyOutcome::Failed;
    };
    match browser_fetch::fetch_article(app, &url).await {
        Ok(page) => {
            let landing = browser_fetch::classify_landing(&url, &page.url, &page.title);
            let length = page
                .content
                .as_deref()
                .map(|content| content.chars().count())
                .unwrap_or_default();
            log_enrich(
                app,
                capture_id,
                format!(
                    "正文浏览器 落地={} 分类={landing:?} 长度={length} 耗时={}ms",
                    page.url,
                    started.elapsed().as_millis()
                ),
            );
            if landing != Landing::Same {
                // 落地页不是同一条内容，正文属于别的页面，宁可空着。
                return match landing {
                    Landing::LoginWall => BodyOutcome::NeedLogin,
                    _ => BodyOutcome::Failed,
                };
            }
            let Some(content) = page.content.filter(|content| is_usable_body(content)) else {
                return BodyOutcome::Failed;
            };
            match database.captures().set_body(capture_id, &content) {
                Ok(_) => BodyOutcome::Fetched,
                Err(error) => {
                    log_enrich(app, capture_id, format!("正文写回失败 {error:?}"));
                    BodyOutcome::Failed
                }
            }
        }
        Err(error) => {
            log_enrich(
                app,
                capture_id,
                format!(
                    "正文浏览器失败 {error:?} 耗时={}ms",
                    started.elapsed().as_millis()
                ),
            );
            BodyOutcome::Failed
        }
    }
}

/// 从记录里取可抓取的链接；只接受 http / https。
pub(crate) fn capture_link_url(capture: &Capture) -> Option<Url> {
    capture
        .url
        .as_deref()
        .and_then(|value| Url::parse(value).ok())
        .filter(|url| matches!(url.scheme(), "http" | "https"))
}

/// 派发一次补全；`only_if` 用于登录窗口关闭后的「只在仍等登录时重试一次」。
fn spawn_enrichment(
    database: Database,
    app: AppHandle,
    capture_id: String,
    url: Url,
    only_if: Option<EnrichState>,
) {
    tauri::async_runtime::spawn(async move {
        if let Some(expected) = only_if {
            let Ok(Some(capture)) = database.captures().get(&capture_id) else {
                return;
            };
            if capture.enrich_state != expected {
                return;
            }
        }

        match enrich_capture(&database, &app, &capture_id, &url).await {
            EnrichOutcome::Done => {
                let _ = app.emit(ENRICHED_EVENT, capture_id);
            }
            EnrichOutcome::NeedLogin | EnrichOutcome::Failed => {
                let _ = app.emit(ENRICH_FAILED_EVENT, capture_id);
            }
            EnrichOutcome::Skipped => {}
        }
    });
}

/// 分层抓取：先走便宜的 HTTP + meta，拿不到真标题再开隐藏窗口。
///
/// 登录墙站点对无会话的 HTTP 一律 403，只有 WebView 带着用户自己的 cookie 才给内容；
/// 反过来，大多数博客用 HTTP 就够，不必为一条链接开窗口。
///
/// 每条都留一行诊断：库里 `enrich_failures` 只有一个计数，分不清是超时、
/// 窗口建不出来，还是被判成登录墙——而那三种的处理方式完全不同。
async fn enrich_capture(
    database: &Database,
    app: &AppHandle,
    capture_id: &str,
    url: &Url,
) -> EnrichOutcome {
    let started = Instant::now();
    let outcome = resolve_labels(database, app, capture_id, url, started).await;

    let elapsed = started.elapsed();
    log_enrich(
        app,
        capture_id,
        format!("结束 {} 耗时={}ms", outcome.as_str(), elapsed.as_millis()),
    );
    if elapsed >= SLOW_ENRICH {
        log_enrich(
            app,
            capture_id,
            format!("慢请求 耗时={}ms", elapsed.as_millis()),
        );
    }
    outcome
}

async fn resolve_labels(
    database: &Database,
    app: &AppHandle,
    capture_id: &str,
    url: &Url,
    started: Instant,
) -> EnrichOutcome {
    log_enrich(app, capture_id, format!("开始 url={url}"));

    let missed = match http_labels(url).await {
        HttpProbe::Hit(labels) => {
            log_enrich(
                app,
                capture_id,
                format!(
                    "HTTP 命中 标题={:?} 耗时={}ms",
                    labels.title,
                    started.elapsed().as_millis()
                ),
            );
            return apply_labels(database, capture_id, &labels, LabelSource::HttpMeta);
        }
        HttpProbe::Miss(reason) => reason,
    };
    log_enrich(
        app,
        capture_id,
        format!(
            "HTTP 未命中：{missed} 耗时={}ms",
            started.elapsed().as_millis()
        ),
    );

    let Ok(_permit) = browser_slots().acquire().await else {
        log_enrich(app, capture_id, "浏览器名额不可用");
        return EnrichOutcome::Failed;
    };
    match browser_fetch::fetch_page(app, url).await {
        Ok(page) if page.title.trim().is_empty() => {
            log_enrich(
                app,
                capture_id,
                format!(
                    "浏览器空标题 落地={} 耗时={}ms",
                    page.url,
                    started.elapsed().as_millis()
                ),
            );
            mark(database, capture_id, EnrichState::Failed)
        }
        // 落地页不是同一条内容时一律不写标签：宁可显示「未能抓取」让用户手动改，
        // 也不能把登录页或站点首页的文案写进记录——那一步没有回退路径。
        Ok(page) => {
            let landing = browser_fetch::classify_landing(url, &page.url, &page.title);
            log_enrich(
                app,
                capture_id,
                format!(
                    "浏览器 落地={} 分类={landing:?} 标题={:?} 耗时={}ms",
                    page.url,
                    page.title,
                    started.elapsed().as_millis()
                ),
            );
            match landing {
                Landing::Same => {
                    let metadata = WebMetadata {
                        title: Some(page.title),
                        description: page.description,
                        canonical_url: None,
                        final_url: None,
                        excerpt: None,
                    };
                    let labels = labels_with_metadata(&page.url, &metadata);
                    apply_labels(database, capture_id, &labels, LabelSource::Webview)
                }
                Landing::LoginWall => mark(database, capture_id, EnrichState::NeedLogin),
                Landing::Foreign => mark(database, capture_id, EnrichState::Failed),
            }
        }
        Err(error) => {
            log_enrich(
                app,
                capture_id,
                format!(
                    "浏览器失败 {error:?} 耗时={}ms",
                    started.elapsed().as_millis()
                ),
            );
            mark(database, capture_id, EnrichState::Failed)
        }
    }
}

/// 第一层 HTTP 的结果：命中就带标签，没命中要说明为什么没命中。
enum HttpProbe {
    Hit(LinkLabels),
    /// 原因只进日志，不写库——它是一次诊断，不是记录的状态。
    Miss(&'static str),
}

/// 第一层抓取：HTTP 直接取页面 `meta` / `og`。标题为空或落地页不是同一条时视为没命中。
///
/// HTTP 同样跟随重定向，所以要看 `final_url`：元数据可能来自登录页或站点首页。
async fn http_labels(url: &Url) -> HttpProbe {
    let Ok(_permit) = enrich_slots().acquire().await else {
        return HttpProbe::Miss("抓取名额不可用");
    };
    let Some(metadata) = fetch_web_metadata(url).await else {
        return HttpProbe::Miss("HTTP 请求失败");
    };
    let title = metadata.title.as_deref().map(str::trim).unwrap_or_default();
    if title.is_empty() {
        return HttpProbe::Miss("标题为空");
    }

    let landed = metadata.final_url.as_ref().unwrap_or(url);
    match browser_fetch::classify_landing(url, landed, title) {
        // 登录墙交给带会话的浏览器层复判，这里不写标签。
        Landing::LoginWall => return HttpProbe::Miss("落地页是登录墙"),
        // 被踢回首页：标题是站点介绍，写进去就是污染，也不值得再开窗口。
        Landing::Foreign if browser_fetch::is_homepage(landed) => {
            return HttpProbe::Miss("被踢回站点首页");
        }
        // 站点自己搬了地址：标题仍然属于这条链接，标签按原地址生成。
        Landing::Foreign => return HttpProbe::Hit(labels_with_metadata(url, &metadata)),
        Landing::Same => {}
    }

    // 只有落地页确认是同一条内容时，声明的 canonical 才有资格参与校正标签。
    let canonical = metadata
        .canonical_url
        .as_deref()
        .and_then(|value| Url::parse(value).ok())
        .filter(|canonical| {
            browser_fetch::classify_landing(url, canonical, title) == Landing::Same
        });
    let page_url = canonical.unwrap_or_else(|| url.clone());
    HttpProbe::Hit(labels_with_metadata(&page_url, &metadata))
}

/// 诊断日志带上前缀，几条记录并发时能分清谁是谁。
fn log_enrich(app: &AppHandle, capture_id: &str, message: impl std::fmt::Display) {
    platform::log_enrich(app, &format!("{capture_id} {message}"));
}

/// 按来源升级写入；`manual` 或更高来源已经占位时不覆盖。只写标签，不改地址。
fn apply_labels(
    database: &Database,
    capture_id: &str,
    labels: &LinkLabels,
    source: LabelSource,
) -> EnrichOutcome {
    match database
        .captures()
        .upgrade_link_labels(capture_id, labels, source, false)
    {
        Ok(true) => {
            let _ = database
                .captures()
                .set_enrich_state(capture_id, EnrichState::Resolved);
            EnrichOutcome::Done
        }
        // 同层来源重复抓取（例如连续两次重试）：标签不变，但状态要落成 resolved。
        Ok(false) => match database.captures().get(capture_id) {
            Ok(Some(capture)) if capture.label_source == Some(LabelSource::Manual) => {
                let _ = database
                    .captures()
                    .set_enrich_state(capture_id, EnrichState::Skipped);
                EnrichOutcome::Skipped
            }
            Ok(Some(_)) => {
                let _ = database
                    .captures()
                    .set_enrich_state(capture_id, EnrichState::Resolved);
                EnrichOutcome::Done
            }
            _ => EnrichOutcome::Failed,
        },
        Err(_) => mark(database, capture_id, EnrichState::Failed),
    }
}

fn mark(database: &Database, capture_id: &str, state: EnrichState) -> EnrichOutcome {
    let _ = database.captures().set_enrich_state(capture_id, state);
    match state {
        EnrichState::NeedLogin => EnrichOutcome::NeedLogin,
        _ => EnrichOutcome::Failed,
    }
}

/// 并发上限是进程级的：抓取任务由命令层按需派发，不值得为它建一个 worker。
fn enrich_slots() -> &'static Semaphore {
    static SLOTS: OnceLock<Semaphore> = OnceLock::new();
    SLOTS.get_or_init(|| Semaphore::new(MAX_CONCURRENT_ENRICH))
}

fn browser_slots() -> &'static Semaphore {
    static SLOTS: OnceLock<Semaphore> = OnceLock::new();
    SLOTS.get_or_init(|| Semaphore::new(MAX_CONCURRENT_BROWSER))
}

/// 把一个用户输入的地址解析成可抓取的网页链接：只接受 http / https 且必须有主机名。
///
/// 设置页的「登录站点」也复用它，保证「能登录的站点」和「能抓取的链接」是同一套规则。
pub(crate) fn parse_web_url(value: &str) -> Option<Url> {
    if value.chars().any(char::is_whitespace) {
        return None;
    }

    let value = value.trim();
    if value.is_empty() {
        return None;
    }
    if !value.contains("://") && value.contains(':') {
        return None;
    }
    let candidate = if value.contains("://") {
        value.to_owned()
    } else {
        format!("https://{value}")
    };
    let url = Url::parse(&candidate).ok()?;
    if !matches!(url.scheme(), "http" | "https") {
        return None;
    }

    let host = url.host_str()?;
    (host.contains('.') || host.eq_ignore_ascii_case("localhost") || host.contains(':'))
        .then_some(url)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bare_host_is_stored_as_https_link() {
        assert_eq!(
            parse_web_url("example.com/posts/1").map(|url| url.to_string()),
            Some("https://example.com/posts/1".to_owned())
        );
    }

    #[test]
    fn non_web_input_is_kept_as_note() {
        assert!(parse_web_url("随手记一条想法").is_none());
        assert!(parse_web_url("mailto:someone@example.com").is_none());
        assert!(parse_web_url("example.com 后面跟空格").is_none());
    }

    #[test]
    fn interceptor_paragraph_is_not_usable_body() {
        assert!(!is_usable_body(""));
        assert!(!is_usable_body("   \n\t "));
        assert!(!is_usable_body("请登录后查看全文"));
        assert!(!is_usable_body(&"字".repeat(MIN_BODY_CHARS - 1)));
        // 阈值按字符计：中文 200 字是 600 字节，不能被字节数骗过。
        assert!(is_usable_body(&"字".repeat(MIN_BODY_CHARS)));
    }
}
