//! 隐藏 WebView 抓取：用独立 profile 打开页面，读标题与描述后关掉窗口。
//!
//! 为什么单独一套 profile：与主窗口共用 WebView2 会话会让抓取和用户正常浏览互相影响，
//! 而且登录墙站点需要用户自己登录一次。profile 固定放在 `<数据目录>/browser-profile`，
//! 用户在可见登录窗口里登录后，隐藏窗口复用同一份会话。
//!
//! 标题事件会多次触发且可能早于 SPA 渲染，所以要等标题静默 800 ms 再读；总耗时上限 20 秒。
//!
//! 正文走同一套窗口（`fetch_article`）：登录墙站点只有带上用户自己的会话才给正文，
//! 纯 HTTP 永远拿不到。正文比标题更容易被异步渲染改写，所以额外等长度稳定。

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
/// 正文抓取的总预算。标题已经付过 800 ms 静默的钱，正文不需要再等满 20 秒。
const ARTICLE_TIMEOUT: Duration = Duration::from_secs(10);
/// 正文稳定判定：每 300 ms 读一次长度，连续两次相同即收。
const CONTENT_POLL: Duration = Duration::from_millis(300);
/// 读 `og:description` 的额外等待；拿不到描述不影响标题。
const SCRAPE_TIMEOUT: Duration = Duration::from_secs(3);

/// 一次抓取的结果。标题与描述都可能带上站点自己的模板文字，写库前由调用方再清洗。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BrowserPage {
    /// 关闭前的最终地址（跟随重定向后）。
    pub url: Url,
    pub title: String,
    pub description: Option<String>,
    /// 正文纯文本；只有 `fetch_article` 会填，抓标题时保持 `None`。
    pub content: Option<String>,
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
    let (window, state) = open_hidden_window(app, url)?;
    let result = read_page(&window, &state, url).await;
    // 无论成功失败都要关窗：留着隐藏窗口会占住 profile 和几十兆内存。
    let _ = window.close();
    result
}

/// 用同一套隐藏窗口读正文。
///
/// 与 `fetch_page` 的唯一区别是抽取脚本与稳定判定：标题靠事件，正文靠轮询长度。
/// 窗口、profile、并发约束完全复用，所以正文抓取和标题补全排的是同一个队。
pub async fn fetch_article(app: &AppHandle, url: &Url) -> Result<BrowserPage, BrowserFetchError> {
    let (window, state) = open_hidden_window(app, url)?;
    let result = read_article(&window, &state, url).await;
    let _ = window.close();
    result
}

/// 建隐藏窗口并挂上标题回调；两种抓取共用。
fn open_hidden_window(
    app: &AppHandle,
    url: &Url,
) -> Result<(WebviewWindow, Arc<Mutex<TitleState>>), BrowserFetchError> {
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
    Ok((window, state))
}

async fn read_page(
    window: &WebviewWindow,
    state: &Arc<Mutex<TitleState>>,
    fallback_url: &Url,
) -> Result<BrowserPage, BrowserFetchError> {
    let deadline = Instant::now() + TOTAL_TIMEOUT;
    let title = wait_for_stable_title(state, deadline)
        .await
        .ok_or(BrowserFetchError::Timeout)?;
    let scraped = scrape(window, SCRAPE_SCRIPT).await;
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
        content: None,
    })
}

/// 读正文：先等标题稳定（它决定这一页是不是我们要的那条），再等正文长度稳定。
///
/// 标题拿不到就直接超时——没有标题的页面既无法判断落地页归属，也基本不会是文章。
async fn read_article(
    window: &WebviewWindow,
    state: &Arc<Mutex<TitleState>>,
    fallback_url: &Url,
) -> Result<BrowserPage, BrowserFetchError> {
    let deadline = Instant::now() + ARTICLE_TIMEOUT;
    let title = wait_for_stable_title(state, deadline)
        .await
        .ok_or(BrowserFetchError::Timeout)?;
    let scraped = wait_for_stable_content(window, deadline).await;
    let final_url = window.url().unwrap_or_else(|_| fallback_url.clone());

    // 标题同样以 JS 当下值为准；正文脚本一次往返就把两者都带回来了。
    let title = scraped
        .as_ref()
        .map(|scraped| scraped.title.trim())
        .filter(|value| !value.is_empty())
        .map(ToOwned::to_owned)
        .unwrap_or(title);
    let content = scraped
        .map(|scraped| scraped.content.trim().to_owned())
        .filter(|value| !value.is_empty());

    Ok(BrowserPage {
        url: final_url,
        title,
        description: None,
        content,
    })
}

/// 轮询正文长度，连续两次相同就收；到点还没稳定就带上最后一次结果。
///
/// 只比长度不比值：正文是整段追加渲染的，长度不变基本意味着加载停了；
/// 而每轮都取全文再比较，300 ms 一次往返会白白搬运几十 KB。
/// 空正文不算稳定——那通常意味着还没渲染出 `article`，继续等。
async fn wait_for_stable_content(window: &WebviewWindow, deadline: Instant) -> Option<Scraped> {
    let mut last_len: Option<usize> = None;
    loop {
        let scraped = scrape(window, ARTICLE_SCRIPT).await;
        let len = scraped
            .as_ref()
            .map(|scraped| scraped.content.trim().chars().count())
            .unwrap_or_default();
        if len > 0 && last_len == Some(len) {
            return scraped;
        }
        last_len = Some(len);
        if Instant::now() >= deadline {
            return scraped.filter(|scraped| !scraped.content.trim().is_empty());
        }
        tokio::time::sleep(CONTENT_POLL).await;
    }
}

/// 轮询标题状态，等到「非空且 800 ms 没再变」为止。
///
/// 超时也把最后一次读到的标题带出去：有些页面全程不改标题，至少还能用它判断登录墙。
async fn wait_for_stable_title(
    state: &Arc<Mutex<TitleState>>,
    deadline: Instant,
) -> Option<String> {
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

#[derive(Debug, Default, Deserialize)]
struct Scraped {
    #[serde(default)]
    title: String,
    #[serde(default)]
    description: String,
    /// 正文纯文本；标题脚本不返回这个字段，缺省为空串。
    #[serde(default)]
    content: String,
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

async fn scrape(window: &WebviewWindow, script: &str) -> Option<Scraped> {
    let (sender, receiver) = oneshot::channel();
    let sender = Arc::new(Mutex::new(Some(sender)));
    window
        .eval_with_callback(script, move |result| {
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

/// 正文抽取：`article` → `main` → `[role=main]` → `body` 逐级退让，只取块级文本。
///
/// 用 `innerText` 而不是 `textContent`：前者受 CSS 影响，能排除折叠的评论区与推荐位，
/// 比 HTTP 版 `scraper` 的抽取干净。代价是它依赖布局，所以调用方要等长度稳定。
const ARTICLE_SCRIPT: &str = r#"(() => {
  const LIMIT = 20000;
  const BLOCKS = "h1,h2,h3,h4,p,li,blockquote,pre";
  try {
    let content = "";
    for (const root of ["article", "main", '[role="main"]', "body"]) {
      const node = document.querySelector(root);
      if (!node) continue;
      const lines = Array.from(node.querySelectorAll(BLOCKS))
        .map((el) => (el.innerText || "").replace(/\s+/g, " ").trim())
        .filter(Boolean);
      if (lines.length) {
        content = lines.join("\n");
        break;
      }
    }
    if (content.length > LIMIT) {
      // 截断点落在代理对中间会产生孤立代理项，JSON 就解析不出来了。
      let cut = LIMIT;
      const code = content.charCodeAt(cut - 1);
      if (code >= 0xd800 && code <= 0xdbff) cut -= 1;
      content = content.slice(0, cut);
    }
    return JSON.stringify({ title: document.title || "", description: "", content });
  } catch (error) {
    return JSON.stringify({ title: "", description: "", content: "" });
  }
})()"#;

/// 抓取看到的内容与用户保存的地址是什么关系。
///
/// 补全只能写标题和摘要，不能改地址；但先得判断拿到的是不是同一条内容。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Landing {
    /// 同一条内容：地址只差尾斜杠、查询串、http→https 或 `www.`/`m.` 前缀。
    Same,
    /// 站点要求登录或通过验证，拿到的不是正文。
    LoginWall,
    /// 跳到了别的页面（典型是站点首页），拿到的不是同一条内容。
    Foreign,
}

/// 判断落地页是否还是用户保存的那一条。
///
/// 顺序有意义：先把「标题就是地址」这条硬信号摘出去，再比地址。
/// 有些拦截页不改地址、只在原地把标题换成 URL，这种情况下地址比较会误判成 `Same`。
///
/// 剩下的判断只在地址已经变了的时候生效，所以标题词表可以收得很窄——
/// 正常文章标题里出现「安全验证」也不会被误判，因为同地址已经先返回了 `Same`。
pub fn classify_landing(original: &Url, landed: &Url, title: &str) -> Landing {
    if is_login_wall(landed, title) || is_login_wall(original, title) {
        return Landing::LoginWall;
    }
    if same_page(original, landed) {
        return Landing::Same;
    }
    if looks_like_auth_path(landed.path()) {
        return Landing::LoginWall;
    }
    if looks_like_block_page(title) {
        return Landing::LoginWall;
    }
    // 剩下的一律按「不是同一条内容」处理，包括 host 相同、path 变成 `/` 这类
    // 被踢回站点首页的情况。误判的代价只是「未能抓取」，用户还能手动改标题；
    // 反过来把首页的站点介绍写进记录，就再也退不回来了。
    Landing::Foreign
}

/// 落地页是不是站点首页（含 `index.html` / `home` 这类默认页）。
///
/// HTTP 层用它区分两种同 host 重定向：站点自己搬走了地址（标题仍然可用），
/// 与被踢回首页（标题是站点介绍，写进去就是污染）。
pub fn is_homepage(url: &Url) -> bool {
    matches!(
        normalize_path(url.path()),
        "/" | "/index.html" | "/index.htm" | "/index.php" | "/home"
    )
}

/// 拦截页路径：按整段比对，`/blog/login-design` 这类正经文章不会命中。
fn looks_like_auth_path(path: &str) -> bool {
    auth_path_marker_in(path).is_some()
}

/// 地址是否落在登录 / 验证页，返回命中的标记词。
///
/// 审计脚本用它解释「这条记录为什么可疑」——只回一个布尔值，用户没法判断
/// 该不该信这条结论。
pub fn auth_path_marker(url: &Url) -> Option<&'static str> {
    auth_path_marker_in(url.path())
}

/// 段内只取第一个 `.` 之前的部分，这样 `login.php` / `signin.aspx` 也能认出来。
fn auth_path_marker_in(path: &str) -> Option<&'static str> {
    const MARKERS: [&str; 10] = [
        "signin",
        "login",
        "signup",
        "register",
        "passport",
        "oauth",
        "captcha",
        "unhuman",
        "verify",
        "challenge",
    ];
    path.split('/').find_map(|segment| {
        let segment = segment.to_ascii_lowercase();
        let stem = segment.split('.').next().unwrap_or_default();
        MARKERS.iter().copied().find(|marker| *marker == stem)
    })
}

/// 拦截页文案：只放明确的拦截提示，不放「登录」二字。
fn looks_like_block_page(title: &str) -> bool {
    const MARKERS: [&str; 7] = [
        "安全验证",
        "验证码",
        "人机验证",
        "请先登录",
        "just a moment",
        "attention required",
        "access denied",
    ];
    let title = normalize(title);
    MARKERS.iter().any(|marker| title.contains(marker))
}

/// 是不是同一个页面：路径相同，且主机相同或只差一层子域。
fn same_page(original: &Url, landed: &Url) -> bool {
    if normalize_path(original.path()) != normalize_path(landed.path()) {
        return false;
    }
    let left = normalize_host(original);
    let right = normalize_host(landed);
    left == right || left.ends_with(&format!(".{right}")) || right.ends_with(&format!(".{left}"))
}

/// 主机归一：小写、去尾点、去 `www.` / `m.` / `mobile.` 前缀。
fn normalize_host(url: &Url) -> String {
    let host = url.host_str().unwrap_or_default().to_ascii_lowercase();
    let host = host.trim_end_matches('.');
    ["www.", "mobile.", "m."]
        .iter()
        .find_map(|prefix| host.strip_prefix(prefix))
        .unwrap_or(host)
        .to_owned()
}

fn normalize_path(path: &str) -> &str {
    let trimmed = path.trim_end_matches('/');
    if trimmed.is_empty() { "/" } else { trimmed }
}

/// 登录墙最直接的信号：标题就是地址本身（知乎拦截页给的正是 `host/path`）。
///
/// 只比 `host + path` 与完整 URL 两种形态，不做「标题里是否含域名」这类模糊匹配，
/// 否则正常标题里带域名的文章会被误判成需要登录。
fn is_login_wall(url: &Url, title: &str) -> bool {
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
        assert!(plain.content.is_empty());

        let encoded = parse_scrape(r#""{\"title\":\"标题\",\"description\":\"\"}""#).unwrap();
        assert_eq!(encoded.title, "标题");
        assert!(encoded.description.is_empty());

        assert!(parse_scrape("null").is_none());
        assert!(parse_scrape("{}").is_some());
    }

    #[test]
    fn article_scrape_carries_content_in_both_encodings() {
        let plain = parse_scrape(r#"{"title":"标题","description":"","content":"第一段\n第二段"}"#)
            .unwrap();
        assert_eq!(plain.content, "第一段\n第二段");

        let encoded = parse_scrape(
            r#""{\"title\":\"标题\",\"description\":\"\",\"content\":\"第一段\\n第二段\"}""#,
        )
        .unwrap();
        assert_eq!(encoded.content, "第一段\n第二段");

        // 标题脚本不返回 content，缺省为空串而不是解析失败。
        assert!(
            parse_scrape(r#"{"title":"只有标题"}"#)
                .unwrap()
                .content
                .is_empty()
        );
    }

    #[test]
    fn cosmetic_url_difference_is_the_same_page() {
        let cases = [
            // 尾斜杠
            (
                "https://example.com/posts/1",
                "https://example.com/posts/1/",
            ),
            // 跟踪参数
            (
                "https://example.com/posts/1",
                "https://example.com/posts/1?utm_source=wechat",
            ),
            // http → https
            ("http://example.com/posts/1", "https://example.com/posts/1"),
            // www / m 前缀
            (
                "https://www.example.com/posts/1",
                "https://example.com/posts/1",
            ),
            (
                "https://m.example.com/posts/1",
                "https://example.com/posts/1",
            ),
            // 子域与主域之间跳转但路径相同
            (
                "https://zhuanlan.zhihu.com/p/687654321",
                "https://zhihu.com/p/687654321",
            ),
        ];
        for (original, landed) in cases {
            assert_eq!(
                classify_landing(&url(original), &url(landed), "一篇正常文章"),
                Landing::Same,
                "{original} → {landed}"
            );
        }
    }

    #[test]
    fn signin_and_challenge_pages_are_login_walls() {
        let original = url("https://zhuanlan.zhihu.com/p/687654321");
        let cases = [
            (
                "https://www.zhihu.com/signin?next=%2Fp%2F687654321",
                "知乎 - 有问题，就会有答案",
            ),
            (
                "https://zhihu.com/account/unhuman?type=U4E3Z1",
                "安全验证 · 知乎",
            ),
            ("https://example.com/login", "登录"),
            ("https://example.com/x", "Just a moment..."),
        ];
        for (landed, title) in cases {
            assert_eq!(
                classify_landing(&original, &url(landed), title),
                Landing::LoginWall,
                "{landed} / {title}"
            );
        }
    }

    #[test]
    fn url_shaped_title_is_a_login_wall_even_without_redirect() {
        let original = url("https://zhuanlan.zhihu.com/p/687654321");
        assert_eq!(
            classify_landing(&original, &original, "zhuanlan.zhihu.com/p/687654321"),
            Landing::LoginWall
        );
    }

    #[test]
    fn homepage_redirect_is_foreign() {
        let original = url("https://zhuanlan.zhihu.com/p/687654321");
        assert_eq!(
            classify_landing(
                &original,
                &url("https://www.zhihu.com/"),
                "知乎 - 有问题，就会有答案"
            ),
            Landing::Foreign
        );
        assert_eq!(
            classify_landing(&original, &url("https://example.com/"), "Example Domain"),
            Landing::Foreign
        );
    }

    #[test]
    fn homepage_is_recognised() {
        for value in [
            "https://zhihu.com/",
            "https://example.com",
            "https://example.com/index.html",
            "https://example.com/home/",
        ] {
            assert!(is_homepage(&url(value)), "{value}");
        }
        for value in [
            "https://zhuanlan.zhihu.com/p/687654321",
            "https://example.com/homework",
        ] {
            assert!(!is_homepage(&url(value)), "{value}");
        }
    }

    #[test]
    fn ordinary_titles_are_not_blocked() {
        let original = url("https://zhuanlan.zhihu.com/p/687654321");
        // 同地址时先命中 `Same`，所以标题里带「登录」「验证码」也不影响判断。
        for title in ["登录鉴权设计", "验证码识别的三种方案", "如何绕过人机验证"]
        {
            assert_eq!(
                classify_landing(&original, &original, title),
                Landing::Same,
                "{title}"
            );
        }
    }
}
