use std::{sync::Arc, time::Duration};

use tauri::Emitter;

use super::{DigestService, MAX_ATTEMPTS, ScheduledOutcome, check_and_run};

const CHECK_INTERVAL_SECS: u64 = 60;

/// 启动调度器：立即检查一次（补跑当天），之后每分钟检查。
///
/// 失败时只有自动重试次数用尽才发系统通知，避免每 10 分钟打扰一次。
pub fn start_scheduler(service: Arc<DigestService>, app: tauri::AppHandle) {
    tauri::async_runtime::spawn(async move {
        loop {
            match check_and_run(&service).await {
                ScheduledOutcome::Skipped => {}
                ScheduledOutcome::Succeeded(digest) => {
                    let _ = app.emit("digest-updated", ());
                    let _ = crate::platform::show_notification(
                        &app,
                        "朝闻夕拾已生成",
                        &format!("{} 的简报已生成", digest.date),
                    );
                }
                ScheduledOutcome::Failed {
                    date,
                    attempt,
                    error,
                } => {
                    let _ = app.emit("digest-updated", ());
                    if attempt >= MAX_ATTEMPTS {
                        let _ = crate::platform::show_notification(
                            &app,
                            "朝闻夕拾生成失败",
                            &format!("{date} 的简报生成失败：{error}"),
                        );
                    }
                }
            }
            tokio::time::sleep(Duration::from_secs(CHECK_INTERVAL_SECS)).await;
        }
    });
}
