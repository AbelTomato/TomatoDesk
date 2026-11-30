use std::{
    error::Error,
    fs::{self, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
    sync::Mutex,
    time::Duration,
};

use reqwest::Url;
use tauri::{
    App, AppHandle, Emitter, Manager, Runtime, WebviewUrl, WebviewWindow, WebviewWindowBuilder,
    WindowEvent,
    menu::{Menu, MenuItem, PredefinedMenuItem},
    tray::TrayIconBuilder,
};
use tauri_plugin_global_shortcut::{Code, GlobalShortcutExt, Modifiers, Shortcut};
use tauri_plugin_notification::NotificationExt;
use uuid::Uuid;

const MAIN_WINDOW: &str = "main";
const QUICK_CAPTURE_WINDOW: &str = "quick-capture";
/// 抓取用的隐藏窗口每次换一个 label，避免上一次没关干净时创建失败。
const FETCH_WINDOW_PREFIX: &str = "capture-fetch-";
/// 登录窗口固定一个 label：用户重新打开时导航到新地址即可。
const LOGIN_WINDOW: &str = "capture-login";
/// 浏览器 profile 与主窗口隔离，登录一次后所有抓取复用。
const BROWSER_PROFILE_DIR: &str = "browser-profile";
/// 导航没发起时 webview 停在这个地址上。
const BLANK_PAGE: &str = "about:blank";
/// 登录窗口的诊断日志。终端里的 stderr 实测会丢，写文件才是可靠通道。
const LOGIN_LOG_FILE: &str = "login.log";
/// 随手记补全的诊断日志，与登录分开：两条链路的问题排查方式完全不同。
const ENRICH_LOG_FILE: &str = "capture-enrich.log";
/// 改诊断代码时上调，用来确认跑的确实是新二进制。
const LOGIN_DIAG_VERSION: u32 = 4;

/// 登录窗口关闭后要执行的动作。窗口可能被多次打开，用注册表而不是闭包捕获，
/// 这样同一个窗口可以服务不同记录。
static LOGIN_WINDOW_CLOSED: Mutex<Option<Box<dyn FnOnce() + Send>>> = Mutex::new(None);

pub fn setup<R: Runtime>(app: &mut App<R>) -> Result<(), Box<dyn Error>> {
    // 全局快捷键属于操作系统级命名空间，不随 identifier 隔离，被占用是常态：
    // 注册失败只记一笔，托盘与界面照常可用，不能因此让整个应用启动失败。
    if let Err(error) = app.handle().global_shortcut().register(capture_shortcut()) {
        eprintln!("全局快捷键注册失败，托盘与界面仍可用：{error}");
    }

    install_tray(app)?;
    hide_windows_on_close(app);
    #[cfg(debug_assertions)]
    mark_dev_windows(app);
    Ok(())
}

/// 开发版与安装版常同时跑在一个桌面上，任务栏悬停与 Alt+Tab 只看窗口标题。
///
/// 这里在运行时改标题，而不是在 dev 配置里复制整个 `windows` 数组：
/// 该数组在配置合并时是整体替换，复制一份迟早和主配置漂移。
#[cfg(debug_assertions)]
fn mark_dev_windows<R: Runtime>(app: &App<R>) {
    for (label, title) in [
        (MAIN_WINDOW, "TomatoDesk Dev"),
        (QUICK_CAPTURE_WINDOW, "快速收集 · TomatoDesk Dev"),
    ] {
        if let Some(window) = app.get_webview_window(label) {
            let _ = window.set_title(title);
        }
    }
}

/// 生产用 `Ctrl + Shift + Space`；debug 构建再加上 `Alt`，
/// 这样同一个桌面既跑生产版又跑开发版时两个热键各自生效。
fn capture_shortcut() -> Shortcut {
    #[cfg(debug_assertions)]
    let modifiers = Modifiers::CONTROL | Modifiers::ALT | Modifiers::SHIFT;
    #[cfg(not(debug_assertions))]
    let modifiers = Modifiers::CONTROL | Modifiers::SHIFT;
    Shortcut::new(Some(modifiers), Code::Space)
}

pub fn show_main_window<R: Runtime>(app: &AppHandle<R>) {
    show_window(app, MAIN_WINDOW);
}

pub fn show_quick_capture_window<R: Runtime>(app: &AppHandle<R>) {
    show_window(app, QUICK_CAPTURE_WINDOW);
    if let Some(window) = app.get_webview_window(QUICK_CAPTURE_WINDOW) {
        let _ = window.emit("quick-capture-opened", ());
    }
}

/// 保存完成后只收起随手记窗口，不把主窗口带到前台。
/// 用户通常是在别的应用里按快捷键记录，主窗口是否已经打开由用户自己决定。
pub fn complete_quick_capture<R: Runtime>(app: &AppHandle<R>) {
    hide_quick_capture_window(app);
    if let Some(window) = app.get_webview_window(MAIN_WINDOW) {
        // 主窗口隐藏时事件也会被收到，下次打开时数据和角标已经是最新的。
        let _ = window.emit("quick-capture-completed", ());
    }
}

pub fn hide_quick_capture_window<R: Runtime>(app: &AppHandle<R>) {
    if let Some(window) = app.get_webview_window(QUICK_CAPTURE_WINDOW) {
        let _ = window.hide();
    }
}

/// 浏览器 profile 目录：抓取窗口与登录窗口共用，与主窗口的 WebView2 数据目录分开。
///
/// 隔离目标是「与主窗口隔离」，不是「站点之间隔离」，所以一个目录承载所有站点。
pub(crate) fn browser_profile_dir<R: Runtime>(app: &AppHandle<R>) -> tauri::Result<PathBuf> {
    Ok(app.path().app_data_dir()?.join(BROWSER_PROFILE_DIR))
}

/// 抓取用的隐藏窗口：不可见、不进任务栏、不抢焦点，加载完由调用方关掉。
///
/// 标题回调注册在 builder 上：`WebviewWindow` 本身没有这个方法，而构建期间就先到达的
/// 标题事件也不能丢。
pub(crate) fn create_fetch_window<R: Runtime>(
    app: &AppHandle<R>,
    url: &Url,
    on_title: impl Fn(String) + Send + 'static,
) -> tauri::Result<WebviewWindow<R>> {
    let label = format!("{FETCH_WINDOW_PREFIX}{}", Uuid::new_v4().simple());
    WebviewWindowBuilder::new(app, label, WebviewUrl::External(url.clone()))
        .title("TomatoDesk")
        .visible(false)
        .focused(false)
        .skip_taskbar(true)
        .decorations(false)
        .data_directory(browser_profile_dir(app)?)
        .on_document_title_changed(move |_window, title| on_title(title))
        .build()
}

/// 打开可见的登录窗口，用户自己完成登录；窗口关闭时执行一次 `on_closed`。
///
/// 登录只发生在用户主动点开的可见窗口里，凭据留在隔离的 browser profile 中，
/// 不进 SQLite、也不进系统密钥链。
///
/// `on_closed` 为 `None` 表示只是建立会话、不关心关窗时机（设置页的「登录站点」），
/// 此时**保留**已注册的回调——不能顶掉某条记录正在等待的自动重试。
pub(crate) fn open_browser_login<R: Runtime>(
    app: &AppHandle<R>,
    url: &Url,
    on_closed: Option<Box<dyn FnOnce() + Send>>,
) -> tauri::Result<()> {
    let log_dir = app.path().app_data_dir()?;
    login_log(
        &log_dir,
        &format!("==== 打开登录窗口 v{LOGIN_DIAG_VERSION} url={url}"),
    );

    if let Some(on_closed) = on_closed
        && let Ok(mut slot) = LOGIN_WINDOW_CLOSED.lock()
    {
        *slot = Some(on_closed);
    }

    // 已有窗口就导航过去，避免关掉再建导致会话页面重新加载。
    if let Some(window) = app.get_webview_window(LOGIN_WINDOW) {
        login_log(&log_dir, "复用已有窗口，只做导航");
        let navigated = window.navigate(url.clone());
        login_log(&log_dir, &format!("复用窗口导航结果 {navigated:?}"));
        show_window(app, LOGIN_WINDOW);
        return Ok(());
    }

    let profile = browser_profile_dir(app)?;
    login_log(&log_dir, &format!("profile 目录 {}", profile.display()));

    let page_log = log_dir.clone();
    let title_log = log_dir.clone();
    let build_log = log_dir.clone();
    let popup_log = log_dir.clone();
    let window = WebviewWindowBuilder::new(app, LOGIN_WINDOW, WebviewUrl::External(url.clone()))
        .title("登录网站 · TomatoDesk")
        .inner_size(1000.0, 760.0)
        .min_inner_size(720.0, 520.0)
        .center()
        .data_directory(profile)
        .on_page_load(move |_window, payload| {
            login_log(
                &page_log,
                &format!("页面事件 {:?} {}", payload.event(), payload.url()),
            );
        })
        .on_document_title_changed(move |_window, title| {
            login_log(&title_log, &format!("标题变为 {title}"));
        })
        // 第三方登录（微信 / QQ / 微博）走的是 `window.open` 弹窗。内嵌 webview 默认
        // 不宿主新窗口，点了就是「没反应」——先记一笔地址，至少留下可查的线索。
        // 真正宿主它需要建一个同环境的子窗口并把 opener 接上，属于另一件事。
        .on_new_window(move |popup_url, _features| {
            login_log(&popup_log, &format!("站点请求新窗口 {popup_url}"));
            tauri::webview::NewWindowResponse::Deny
        })
        .build()
        .map_err(|error| {
            login_log(&build_log, &format!("创建窗口失败：{error}"));
            error
        })?;
    login_log(&log_dir, "窗口创建成功");

    // builder 里给的初始地址实测有「窗口建好却停在 about:blank」的情况：
    // 补一次显式导航，代价可以忽略，能覆盖初始导航没生效这一类。
    match window.navigate(url.clone()) {
        Ok(()) => login_log(&log_dir, "显式导航已提交"),
        Err(error) => login_log(&log_dir, &format!("显式导航失败：{error}")),
    }
    // 拿不到地址说明 webview 控制器没建起来，这一条比「页面白」更接近根因。
    match window.url() {
        Ok(current) => login_log(&log_dir, &format!("建好后当前地址 {current}")),
        Err(error) => login_log(&log_dir, &format!("建好后读不到地址：{error}")),
    }

    watch_login_page(window.clone(), url.clone(), log_dir);

    window.on_window_event(|event| {
        if !matches!(event, WindowEvent::Destroyed) {
            return;
        }
        let callback = LOGIN_WINDOW_CLOSED
            .lock()
            .ok()
            .and_then(|mut slot| slot.take());
        if let Some(callback) = callback {
            callback();
        }
    });
    Ok(())
}

/// 自检登录窗口是否真的走到了目标页面。
///
/// 实测症状：窗口出现、WebView2 进程齐全、主线程也不卡，但 profile 里没有任何缓存、
/// 也没有一条网络连接——说明导航压根没发起，用户只是盯着一块白板。
/// 这里分两拍兜底：8 秒还空白就补一次导航，20 秒仍空白就换成能读的说明页。
fn watch_login_page<R: Runtime>(window: WebviewWindow<R>, target: Url, log_dir: PathBuf) {
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(8));
        match window.url() {
            Ok(current) if current.as_str() != BLANK_PAGE => {
                login_log(&log_dir, &format!("8 秒检查：已进入 {current}"));
                return;
            }
            Ok(_) => {
                login_log(
                    &log_dir,
                    &format!("8 秒检查：仍是 {BLANK_PAGE}，补一次导航"),
                );
                match window.navigate(target.clone()) {
                    Ok(()) => login_log(&log_dir, "补导航已提交"),
                    Err(error) => login_log(&log_dir, &format!("补导航失败：{error}")),
                }
            }
            Err(error) => {
                login_log(&log_dir, &format!("8 秒检查：读不到地址 {error}"));
                return;
            }
        }

        std::thread::sleep(Duration::from_secs(12));
        match window.url() {
            Ok(current) if current.as_str() == BLANK_PAGE => {
                login_log(&log_dir, "20 秒检查：仍空白，改为显示说明页");
                let _ = window.eval(blank_page_script(&target));
            }
            Ok(current) => login_log(&log_dir, &format!("20 秒检查：已进入 {current}")),
            Err(error) => login_log(&log_dir, &format!("20 秒检查：读不到地址 {error}")),
        }
    });
}

/// 单份诊断日志的上限：这两份日志是常开的，不设上限会随使用无限增长。
/// 诊断的价值集中在最近几百行，超了就重开一份，比让文件长到几十兆更实用。
const LOG_MAX_BYTES: u64 = 1024 * 1024;

/// 诊断日志：一行一条，带毫秒时间戳，直接 append 到应用数据目录下。
///
/// 之所以写文件而不是只打终端：实测 `cargo run` 下窗口侧与后台任务都收不到 stderr，
/// 出问题时唯一的线索就是这块白板或一次静默失败，只能靠落盘把过程留下来。
fn append_log(dir: &Path, file: &str, message: &str) {
    let path = dir.join(file);
    if fs::metadata(&path).is_ok_and(|meta| meta.len() > LOG_MAX_BYTES) {
        let _ = fs::write(&path, "");
    }
    let stamp = chrono::Local::now().format("%H:%M:%S%.3f");
    let line = format!("{stamp} {message}\n");
    let _ = fs::create_dir_all(dir)
        .and_then(|()| OpenOptions::new().create(true).append(true).open(&path))
        .and_then(|mut file| file.write_all(line.as_bytes()));
}

fn login_log(dir: &Path, message: &str) {
    append_log(dir, LOGIN_LOG_FILE, message);
}

/// 供命令层复用：记录一次「收到请求」，这样能区分「前端没调」和「后端没走通」。
pub(crate) fn log_login_entry<R: Runtime>(app: &AppHandle<R>, message: &str) {
    if let Ok(dir) = app.path().app_data_dir() {
        login_log(&dir, message);
    }
}

/// 补全链路的诊断。没有它，「抓取失败」在库里只有一个计数器，
/// 分不清是超时、窗口建不出来，还是被判定成登录墙。
pub(crate) fn log_enrich<R: Runtime>(app: &AppHandle<R>, message: &str) {
    if let Ok(dir) = app.path().app_data_dir() {
        append_log(&dir, ENRICH_LOG_FILE, message);
    }
}

/// 空白窗口里的说明页。白板最糟的地方是看不出该等还是该关，这里至少把处境讲清楚。
fn blank_page_script(target: &Url) -> String {
    let escaped = target
        .as_str()
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    let html = format!(
        "<!doctype html><meta charset=\"utf-8\"><title>内置浏览器没能打开页面</title>\
         <body style=\"margin:0;min-height:100vh;display:flex;align-items:center;\
         justify-content:center;background:#fff;color:#3f3f46;\
         font:14px/1.7 system-ui,'Microsoft YaHei',sans-serif\">\
         <div style=\"max-width:560px;padding:32px\">\
         <h2 style=\"margin:0 0 12px;font-size:18px;font-weight:600\">\
         内置浏览器没能打开这个页面</h2>\
         <p style=\"margin:0 0 10px\">窗口已经创建，但页面导航始终没有发生。\
         这通常出在浏览器内核这一层，不是站点拒绝了访问。</p>\
         <p style=\"margin:0 0 10px\">目标地址：<code>{escaped}</code></p>\
         <p style=\"margin:0;color:#71717a\">请把开发控制台里以 [login] 开头的日志一并反馈。</p>\
         </div></body>"
    );
    let literal = serde_json::to_string(&html).unwrap_or_else(|_| "\"\"".to_owned());
    format!("document.open();document.write({literal});document.close();")
}

pub fn show_notification<R: Runtime>(
    app: &AppHandle<R>,
    title: &str,
    body: &str,
) -> Result<(), Box<dyn Error>> {
    app.notification()
        .builder()
        .title(title)
        .body(body)
        .show()?;
    Ok(())
}

fn show_window<R: Runtime>(app: &AppHandle<R>, label: &str) {
    if let Some(window) = app.get_webview_window(label) {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
}

fn install_tray<R: Runtime>(app: &App<R>) -> tauri::Result<()> {
    let show_main = MenuItem::with_id(app, "show-main", "显示主窗口", true, None::<&str>)?;
    let quick_capture = MenuItem::with_id(app, "quick-capture", "快速收集", true, None::<&str>)?;
    let check_updates = MenuItem::with_id(app, "check-updates", "检查更新", true, None::<&str>)?;
    let separator = PredefinedMenuItem::separator(app)?;
    let quit = MenuItem::with_id(app, "quit", "退出 TomatoDesk", true, None::<&str>)?;
    let menu = Menu::with_items(
        app,
        &[
            &show_main,
            &quick_capture,
            &check_updates,
            &separator,
            &quit,
        ],
    )?;

    let mut tray = TrayIconBuilder::new()
        .menu(&menu)
        .tooltip("TomatoDesk")
        .show_menu_on_left_click(true)
        .on_menu_event(|app, event| match event.id().as_ref() {
            "show-main" => show_main_window(app),
            "quick-capture" => show_quick_capture_window(app),
            "check-updates" => {
                show_main_window(app);
                if let Some(window) = app.get_webview_window(MAIN_WINDOW) {
                    let _ = window.emit("check-updates-requested", ());
                }
            }
            "quit" => app.exit(0),
            _ => {}
        });

    if let Some(icon) = app.default_window_icon() {
        tray = tray.icon(icon.clone());
    }

    tray.build(app)?;
    Ok(())
}

fn hide_windows_on_close<R: Runtime>(app: &App<R>) {
    for label in [MAIN_WINDOW, QUICK_CAPTURE_WINDOW] {
        if let Some(window) = app.get_webview_window(label) {
            let window_to_hide = window.clone();
            window.on_window_event(move |event| {
                if let WindowEvent::CloseRequested { api, .. } = event {
                    api.prevent_close();
                    let _ = window_to_hide.hide();
                }
            });
        }
    }
}
