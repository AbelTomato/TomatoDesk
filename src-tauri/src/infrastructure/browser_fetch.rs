//! 隐藏 WebView 抓取：用独立 profile 打开页面，读标题与描述后关掉窗口。
//!
//! 为什么单独一套 profile：与主窗口共用 WebView2 会话会让抓取和用户正常浏览互相影响，
//! 而且登录墙站点需要用户自己登录一次。profile 固定放在 `<数据目录>/browser-profile`，
//! 用户在可见登录窗口里登录后，隐藏窗口复用同一份会话。
//!
//! 标题事件会多次触发且可能早于 SPA 渲染，所以要等标题静默 800 ms 再读；总耗时上限 20 秒。

use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use reqwest::Url;
use serde::Deserialize;
use tauri::{AppHandle, WebviewWindow};
use tokio::sync::oneshot;

/// 标题多久没变才算稳定：太短会抓到 SPA 的中间态标题，太长会拖慢每次抓取。
const TITLE_SETTLE: Duration = Duration::from_millis(800);
const TITLE_POLL: Duration = Duration::from_millis(200);
const TOTAL_TIMEOUT: Duration = Duration::from_secs(20);
/// 读 `og:description` 的额外等待；拿不到描述不影响标题。
const SCRAPE_TIMEOUT: Duration = Duration::from_secs(3);

/// 一次抓取的结果。标题与描述都可能带上站点自己的模板文字，写库前由调用方再清洗。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BrowserPage {
    /// 关闭前的最终地址（跟随重定向后）。
    pub url: Url,
    pub title: String,
    pub description: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BrowserFetchError {
    /// 窗口建不出来：WebView2 不可用，或应用正在退出。
    Unavailable,
    /// 超时前没有拿到非空标题。
    Timeout,
}

#[derive(Default)]
struct TitleState {
    title: String,
    changed_at: Option<Instant>,
}

/// 打开隐藏窗口加载 `url`，读到标题后关掉窗口返回。
///
/// 调用方负责串行化（全局并发 1）：同一时刻开两个隐藏窗口既抢内存，也会让
/// 标题事件互相干扰。
pub async fn fetch_page(app: &AppHandle, url: &Url) -> Result<BrowserPage, BrowserFetchError> {
    let state = Arc::new(Mutex::new(TitleState::default()));
    let window = {
        let state = Arc::clone(&state);
        crate::platform::create_fetch_window(app, url, move |title| {
            if let Ok(mut state) = state.lock() {
                state.title = title;
                state.changed_at = Some(Instant::now());
            }
        })
        .map_err(|_| BrowserFetchError::Unavailable)?
    };

    let result = read_page(&window, &state, url).await;
    // 无论成功失败都要关窗：留着隐藏窗口会占住 profile 和几十兆内存。
    let _ = window.close();
    result
}

async fn read_page(
    window: &WebviewWindow,
    state: &Arc<Mutex<TitleState>>,
    fallback_url: &Url,
) -> Result<BrowserPage, BrowserFetchError> {
    let title = wait_for_stable_title(state)
        .await
        .ok_or(BrowserFetchError::Timeout)?;
    let scraped = scrape(window).await;
    let final_url = window.url().unwrap_or_else(|_| fallback_url.clone());

    // 优先用 JS 读到的 `document.title`：标题事件可能停在中间态，JS 读的是当下值。
    let title = scraped
        .as_ref()
        .map(|scraped| scraped.title.trim())
        .filter(|value| !value.is_empty())
        .map(ToOwned::to_owned)
        .unwrap_or(title);
    let description = scraped.and_then(|scraped| {
        let description = scraped.description.trim();
        (!description.is_empty()).then(|| description.to_owned())
    });

    Ok(BrowserPage {
        url: final_url,
        title,
        description,
    })
}

/// 轮询标题状态，等到「非空且 800 ms 没再变」为止。
///
/// 超时也把最后一次读到的标题带出去：有些页面全程不改标题，至少还能用它判断登录墙。
async fn wait_for_stable_title(state: &Arc<Mutex<TitleState>>) -> Option<String> {
    let deadline = Instant::now() + TOTAL_TIMEOUT;
    loop {
        tokio::time::sleep(TITLE_POLL).await;
        let snapshot = state
            .lock()
            .ok()
            .map(|state| (state.title.clone(), state.changed_at));
        if let Some((title, changed_at)) = &snapshot
            && !title.trim().is_empty()
            && changed_at.is_some_and(|at| at.elapsed() >= TITLE_SETTLE)
        {
            return Some(title.clone());
        }
        if Instant::now() >= deadline {
            return snapshot
                .map(|(title, _)| title)
                .filter(|title| !title.trim().is_empty());
        }
    }
}

#[derive(Debug, Deserialize)]
struct Scraped {
    #[serde(default)]
    title: String,
    #[serde(default)]
    description: String,
}

/// `eval_with_callback` 在 Windows 上返回 JSON 序列化后的求值结果。
///
/// 页面里用 try/catch 兜住异常并统一返回字符串，因此结果可能是「JSON 字符串里再套一层
/// JSON」；这里两种形态都接受，解析失败只当没有描述，不影响标题。
fn parse_scrape(raw: &str) -> Option<Scraped> {
    let raw = raw.trim();
    if raw.is_empty() || raw == "null" {
        return None;
    }
    if let Ok(inner) = serde_json::from_str::<String>(raw) {
        return serde_json::from_str(&inner).ok();
    }
    serde_json::from_str(raw).ok()
}

async fn scrape(window: &WebviewWindow) -> Option<Scraped> {
    let (sender, receiver) = oneshot::channel();
    let sender = Arc::new(Mutex::new(Some(sender)));
    window
        .eval_with_callback(SCRAPE_SCRIPT, move |result| {
            if let Ok(mut slot) = sender.lock()
                && let Some(sender) = slot.take()
            {
                let _ = sender.send(result);
            }
        })
        .ok()?;
    let raw = tokio::time::timeout(SCRAPE_TIMEOUT, receiver)
        .await
        .ok()?
        .ok()?;
    parse_scrape(&raw)
}

/// 只读标题与描述：不注入任何依赖，页面本身被关掉就结束。
const SCRAPE_SCRIPT: &str = r#"(() => {
  try {
    const pick = (selector) => {
      const node = document.querySelector(selector);
      return node && typeof node.content === "string" ? node.content : "";
    };
    return JSON.stringify({
      title: document.title || "",
      description:
        pick('meta[property="og:description"]') ||
        pick('meta[name="description"]') ||
        pick('meta[property="twitter:description"]') ||
        ""
    });
  } catch (error) {
    return JSON.stringify({ title: "", description: "" });
  }
})()"#;

/// 登录墙最直接的信号：标题就是地址本身（知乎拦截页给的正是 `host/path`）。
///
/// 只比 `host + path` 与完整 URL 两种形态，不做「标题里是否含域名」这类模糊匹配，
/// 否则正常标题里带域名的文章会被误判成需要登录。
pub fn is_login_wall(url: &Url, title: &str) -> bool {
    let title = normalize(title);
    if title.is_empty() {
        return false;
    }
    let host = url.host_str().unwrap_or_default().trim_end_matches('.');
    let path = url.path();
    let candidates = [
        normalize(&format!("{host}{path}")),
        normalize(&format!("{}://{host}{path}", url.scheme())),
    ];
    candidates
        .iter()
        .any(|candidate| !candidate.is_empty() && candidate == &title)
}

fn normalize(value: &str) -> String {
    value
        .trim()
        .trim_end_matches('/')
        .to_ascii_lowercase()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn url(value: &str) -> Url {
        Url::parse(value).unwrap()
    }

    #[test]
    fn url_shaped_title_means_login_wall() {
        let url = url("https://zhuanlan.zhihu.com/p/687654321");
        assert!(is_login_wall(&url, "zhuanlan.zhihu.com/p/687654321"));
        assert!(is_login_wall(
            &url,
            "https://zhuanlan.zhihu.com/p/687654321/"
        ));
        assert!(is_login_wall(&url, "  ZHUANLAN.ZHIHU.COM/p/687654321 "));
    }

    #[test]
    fn real_title_is_not_a_login_wall() {
        let url = url("https://zhuanlan.zhihu.com/p/687654321");
        assert!(!is_login_wall(&url, "如何设计一个本地优先的随手记"));
        assert!(!is_login_wall(&url, "zhuanlan.zhihu.com 上的文章"));
        assert!(!is_login_wall(&url, ""));
    }

    #[test]
    fn scrape_result_accepts_double_encoded_json() {
        let plain = parse_scrape(r#"{"title":"标题","description":"摘要"}"#).unwrap();
        assert_eq!(plain.title, "标题");
        assert_eq!(plain.description, "摘要");

        let encoded = parse_scrape(r#""{\"title\":\"标题\",\"description\":\"\"}""#).unwrap();
        assert_eq!(encoded.title, "标题");
        assert!(encoded.description.is_empty());

        assert!(parse_scrape("null").is_none());
        assert!(parse_scrape("{}").is_some());
    }
}
