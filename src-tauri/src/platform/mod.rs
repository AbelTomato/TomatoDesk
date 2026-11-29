use std::{error::Error, path::PathBuf, sync::Mutex};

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
    Ok(())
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
pub(crate) fn open_browser_login<R: Runtime>(
    app: &AppHandle<R>,
    url: &Url,
    on_closed: impl FnOnce() + Send + 'static,
) -> tauri::Result<()> {
    if let Ok(mut slot) = LOGIN_WINDOW_CLOSED.lock() {
        *slot = Some(Box::new(on_closed));
    }

    // 已有窗口就导航过去，避免关掉再建导致会话页面重新加载。
    if let Some(window) = app.get_webview_window(LOGIN_WINDOW) {
        let _ = window.navigate(url.clone());
        show_window(app, LOGIN_WINDOW);
        return Ok(());
    }

    let window = WebviewWindowBuilder::new(app, LOGIN_WINDOW, WebviewUrl::External(url.clone()))
        .title("登录网站 · TomatoDesk")
        .inner_size(1000.0, 760.0)
        .min_inner_size(720.0, 520.0)
        .center()
        .data_directory(browser_profile_dir(app)?)
        .build()?;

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
