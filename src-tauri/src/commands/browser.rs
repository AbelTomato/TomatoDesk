use reqwest::Url;
use tauri::AppHandle;

use crate::{application, platform};

use super::{
    dto::{OpenBrowserLoginInput, parse_input},
    error::{CommandError, CommandResult},
};

/// 打开某个站点的登录窗口，只负责建立会话，不绑定任何随手记。
///
/// 抓取用的隐藏窗口与这里是同一份 `browser-profile`，所以登录一次全局生效。
/// 关窗不触发重试——那条路径属于详情页的「打开登录窗口」，这里只做配置。
///
/// **必须是 `async`**：同步命令在 IPC 回调里执行，等于在 WebView2 自己的事件回调里
/// 再建一个 WebView2，`CreateCoreWebView2EnvironmentWithOptions` 会一直等不到回调，
/// 主线程卡死、窗口只剩白板。放到阻塞线程池里做，走的就是抓取窗口那条已经验证可用的路径。
#[tauri::command]
pub async fn open_site_login(
    app: AppHandle,
    input: Option<serde_json::Value>,
) -> CommandResult<()> {
    platform::log_login_entry(&app, "收到 open_site_login");
    let input = parse_input::<OpenBrowserLoginInput>(input)?.validate()?;
    platform::log_login_entry(&app, &format!("入参已通过校验 {}", input.url));
    let url = site_url(&input.url)?;
    platform::log_login_entry(&app, &format!("交到阻塞线程池 {url}"));

    let task = {
        let app = app.clone();
        let url = url.clone();
        tauri::async_runtime::spawn_blocking(move || platform::open_browser_login(&app, &url, None))
    };
    task.await
        .map_err(|error| CommandError::internal(format!("打开登录窗口失败：{error}")))?
        .map_err(|error| CommandError::internal(format!("打开登录窗口失败：{error}")))
}

/// 用户常常只输 `zhihu.com`：和随手记共用同一套解析，接受省略协议的写法。
fn site_url(value: &str) -> CommandResult<Url> {
    application::captures::parse_web_url(value)
        .ok_or_else(|| CommandError::validation("这不像是可以打开的网址"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bare_host_is_accepted() {
        assert_eq!(
            site_url("zhihu.com").map(|url| url.to_string()),
            Ok("https://zhihu.com/".to_owned())
        );
    }

    #[test]
    fn full_url_keeps_its_path() {
        assert_eq!(
            site_url("https://www.zhihu.com/signin").map(|url| url.to_string()),
            Ok("https://www.zhihu.com/signin".to_owned())
        );
    }

    #[test]
    fn non_web_input_is_rejected() {
        assert!(site_url("").is_err());
        assert!(site_url("mailto:someone@example.com").is_err());
        assert!(site_url("只是几个字").is_err());
    }
}
