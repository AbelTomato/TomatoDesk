// 集成测试要驱动会话生命周期（假 agent → 流式 → 取消 / 崩溃），
// 因此应用层对外可见；外部消费者只有本仓的测试。
pub mod application;
mod commands;
pub mod domain;
pub mod infrastructure;
mod platform;

use std::sync::Arc;

use tauri::{Emitter, Manager};

/// 网关端口：默认 8787（写死在 Codex Desktop 的 `config.toml` 里，不能随便换），
/// 开发与联调时用 `TOMATODESK_ROUTER_PORT` 覆盖，避免碰到 Desktop 正在用的实例。
fn router_port() -> u16 {
    std::env::var("TOMATODESK_ROUTER_PORT")
        .ok()
        .and_then(|value| value.trim().parse::<u16>().ok())
        .unwrap_or(infrastructure::agent::router::DEFAULT_PORT)
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let builder = tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_clipboard_manager::init());

    // 开发构建不注册 updater：开发进程不该把自己的构建当成已发布版本，
    // 否则一次开发安装就会覆盖生产安装。前端同步跳过检查。
    #[cfg(not(debug_assertions))]
    let builder = builder.plugin(tauri_plugin_updater::Builder::new().build());

    builder
        .plugin(
            tauri_plugin_global_shortcut::Builder::new()
                .with_handler(|app, _shortcut, event| {
                    if event.state == tauri_plugin_global_shortcut::ShortcutState::Pressed {
                        platform::show_quick_capture_window(app);
                    }
                })
                .build(),
        )
        .invoke_handler(tauri::generate_handler![
            commands::get_app_info,
            commands::get_migration_notice,
            commands::create_capture,
            commands::get_capture,
            commands::get_capture_body,
            commands::fetch_capture_body,
            commands::list_captures_page,
            commands::count_captures,
            commands::update_capture,
            commands::archive_capture,
            commands::archive_captures,
            commands::delete_captures,
            commands::restore_capture,
            commands::search_captures,
            commands::retry_capture_enrich,
            commands::open_capture_login,
            commands::open_site_login,
            commands::capture_from_clipboard,
            commands::finish_capture,
            commands::open_capture,
            commands::dismiss_capture,
            commands::notify_update_available,
            commands::list_tags,
            commands::list_tags_with_counts,
            commands::create_tag,
            commands::rename_tag,
            commands::merge_tags,
            commands::delete_tag,
            commands::set_capture_tags,
            commands::get_capture_tags,
            commands::add_github_repo,
            commands::list_github_repos,
            commands::remove_github_repo,
            commands::get_github_token_status,
            commands::save_github_token,
            commands::delete_github_token,
            commands::sync_github_repo,
            commands::sync_all_github_repos,
            commands::list_github_sync_runs,
            commands::list_repos,
            commands::get_repo,
            commands::update_repo_meta,
            commands::list_repo_threads,
            commands::get_thread,
            commands::refresh_thread_comments,
            commands::list_repo_releases,
            commands::create_task,
            commands::list_tasks_page,
            commands::count_tasks,
            commands::update_task,
            commands::complete_task,
            commands::cancel_task,
            commands::reopen_task,
            commands::list_inbox_messages_page,
            commands::count_inbox_messages,
            commands::list_inbox_sources,
            commands::list_email_accounts,
            commands::test_email_account,
            commands::save_email_account,
            commands::delete_email_account,
            commands::get_inbox_message,
            commands::apply_inbox_action,
            commands::undo_inbox_action,
            commands::mark_inbox_message_read,
            commands::mark_inbox_message_unread,
            commands::dismiss_inbox_message,
            commands::convert_inbox_message_to_task,
            commands::ingest_inbox_message,
            commands::get_inbox_read_back_status,
            commands::retry_inbox_read_back,
            commands::list_inbox_rules,
            commands::save_inbox_rule,
            commands::delete_inbox_rule,
            commands::preview_inbox_rule,
            commands::export_captures_json,
            commands::export_captures_markdown,
            commands::list_agent_conversations,
            commands::create_agent_conversation,
            commands::get_agent_messages,
            commands::send_agent_message,
            commands::cancel_agent_turn,
            commands::delete_agent_conversation,
            commands::rename_agent_conversation,
            commands::regenerate_agent_conversation_title,
            commands::probe_agent_providers,
            commands::list_agent_providers,
            commands::set_agent_conversation_model,
            commands::get_agent_preferences,
            commands::set_agent_provider,
            commands::set_agent_last_model,
            commands::list_pending_approvals,
            commands::decide_approval,
            commands::get_agent_router_status,
            commands::ensure_agent_gateway,
            commands::stop_agent_gateway,
            commands::get_agent_router_config,
            commands::save_router_provider,
            commands::delete_router_provider,
            commands::save_router_routes,
            commands::reload_agent_gateway,
            commands::get_digest_settings,
            commands::save_digest_settings,
            commands::list_digests,
            commands::get_digest_detail,
            commands::generate_digest_now,
            commands::list_digest_sources,
            commands::save_digest_source,
            commands::delete_digest_source
        ])
        .setup(|app| {
            let database_path = app.path().app_data_dir()?.join("tomatodesk.sqlite3");
            // 借用而不是移动：数据面还要用同一个路径（`session/new` 的 env）。
            let database = infrastructure::db::Database::open(&database_path)?;
            app.manage(database.clone());

            // v1.0.1 删掉了「Agent 数据面」与「对话 Agent 总开关」。两个键留着只会
            // 让排查时多两次猜测（库里有值、代码不读），启动时顺手清掉。
            for key in ["agent.enabled", "agent.data_scopes"] {
                if let Err(error) = database.settings().delete(key) {
                    eprintln!("agent: 清理废弃设置 {key} 失败：{error}");
                }
            }

            // 网关先建：Agent 的驱动层组装 `TOMATODESK_LLM_*` 时要拿它的端口与模型列表。
            // 顺序反过来会出现「启动瞬间探测失败」，因为那时网关还没被 manage。
            let app_data = app.path().app_data_dir()?;
            let config_path = app_data.join("router").join("router.toml");
            let gateway = Arc::new(application::agent::GatewayRuntime::new(
                router_port(),
                config_path.clone(),
                infrastructure::secrets::get_router_token().ok().flatten(),
            ));

            // Agent 运行时：合帧任务在后台跑，会话表随应用生命周期存在。
            // 启动时先补描述符，再把上次残留的 streaming 收成 interrupted——
            // 不做这一步，界面上会留一条永远转圈的消息。
            let sink = Arc::new(application::agent::TauriSink::new(app.handle().clone()));
            let hub = application::agent::StreamHub::start(sink);
            // 审批中心：启动时先把上次进程残留的待批单收成过期——重启后没人能再批准它们。
            // 写工具落库后发 `tasks-updated`，主导航的待办角标据此刷新。
            let app_handle = app.handle().clone();
            let approvals = Arc::new(
                application::approval::ApprovalCenter::new(database.clone(), hub.clone())
                    .with_data_notifier(Arc::new(move || {
                        let _ = app_handle.emit("tasks-updated", ());
                    })),
            );
            if let Err(error) = approvals.expire_stale() {
                eprintln!("agent: 回收残留审批单失败：{error}");
            }
            app.manage(Arc::clone(&approvals));
            let sandbox_root = app.path().app_data_dir()?.join("agent-sandbox");
            let agent = Arc::new(
                application::agent::AgentRuntime::new(database.clone(), hub, sandbox_root)
                    // 数据面：`session/new` 带 `tomatodesk --mcp-stdio`，只读连接同一个库；
                    // 写工具经回环 MCP 网关与审批中心，由用户逐次批准。
                    .with_mcp_database(database_path)
                    .with_approvals(Arc::clone(&approvals))
                    .with_gateway(Arc::clone(&gateway)),
            );
            // 每次启动都按当前解析结果刷新内置描述符：旧库里的绝对路径会随 Node
            // 升级或 target 目录迁移失效，靠这一步自动修正。
            if let Err(error) = agent.bootstrap_providers() {
                eprintln!("agent: 刷新内置 harness 描述符失败：{error}");
            }
            if let Err(error) = agent.recover_interrupted() {
                eprintln!("agent: 修复中断消息失败：{error}");
            }
            // 沙箱里可能留着上次没删掉的会话目录（Codex 的 `codex-home` 里带 sqlite）。
            // 启动时还没有运行中的 harness 进程，是唯一能安全整目录删除的时机。
            match agent.prune_sandbox() {
                Ok(report) if !report.is_empty() => eprintln!(
                    "agent: 清理沙箱 {} 个会话目录、{} 个空描述符目录",
                    report.session_dirs, report.provider_dirs
                ),
                Ok(_) => {}
                Err(error) => eprintln!("agent: 清理沙箱失败：{error}"),
            }
            app.manage(agent);

            // 配置表单与网关共用同一份文件：真源只有 `router.toml` 一个。
            app.manage(Arc::new(application::agent::RouterConfigService::new(
                config_path,
                router_port(),
            )));
            // 启动时判定一次托管/附着。失败只记日志：没有网关时工作站其他功能照常。
            let boot = Arc::clone(&gateway);
            tauri::async_runtime::spawn(async move {
                let report = boot.ensure().await;
                eprintln!(
                    "agent: 网关 {}（{:?}，端口 {}）{}",
                    match report.status.mode {
                        infrastructure::agent::router::RouterMode::Ready => "已就绪",
                        _ => "不可用",
                    },
                    report.source,
                    report.status.port,
                    report.status.detail.unwrap_or_default()
                );
            });
            app.manage(Arc::clone(&gateway));

            application::github::start_scheduler(database.clone(), app.handle().clone());
            application::inbox::github::start_poller(database.clone(), app.handle().clone());
            application::inbox::email::start_poller(database.clone(), app.handle().clone());
            application::inbox::read_back::start_worker(database.clone(), app.handle().clone());
            application::updater::start_checker(app.handle().clone());

            // 朝闻夕拾：启动时补齐内置源、收尾中断任务，并立即检查一次是否补跑。
            let digest = Arc::new(
                application::digest::DigestService::new(database)
                    .with_gateway(Arc::clone(&gateway)),
            );
            application::digest::start_scheduler(Arc::clone(&digest), app.handle().clone());
            app.manage(digest);
            platform::setup(app)
        })
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
