//! 朝闻夕拾：每日抓取、总结、存储与调度。
//!
//! 单次生成：抓取（并发 4）→ 写原始条目与源运行结果 → 构建 prompt → 调 Router 总结
//! → 写成功/失败。调度器只负责判断「今天该不该跑」，具体执行复用同一套流程。

mod prompt;
mod scheduler;
mod sources;

use std::{future::Future, pin::Pin, sync::Arc, time::Duration};

use chrono::{DateTime, Local, NaiveTime, Timelike, Utc};
use serde::Serialize;
use uuid::Uuid;

use crate::{
    application::agent::GatewayRuntime,
    domain::{
        Digest, DigestItem, DigestSettings, DigestSource, DigestSourceRun, DigestStatus,
        DigestSummary,
    },
    infrastructure::{
        agent::router::{ChatMessage, chat_completion},
        db::Database,
        digest::presets::builtin_sources,
    },
};

pub use prompt::build_messages;
pub use scheduler::start_scheduler;
pub use sources::fetch_all;

const SETTING_ENABLED: &str = "digest.enabled";
const SETTING_SCHEDULE: &str = "digest.schedule_time";
const SETTING_PREFERENCES: &str = "digest.preferences";
const SETTING_MODEL: &str = "digest.model";

const DEFAULT_SCHEDULE: &str = "08:00";
const RETRY_DELAY_MINUTES: i64 = 10;
const MAX_ATTEMPTS: i64 = 3;
const MODEL_TIMEOUT_SECS: u64 = 120;
const PREFERENCES_MAX_CHARS: usize = 4000;

const ADAPTERS: [&str; 6] = [
    "rss",
    "json",
    "html_list",
    "github_trending",
    "github_releases",
    "changelog",
];

/// 一次生成的完整视图：简报（可能尚未生成）+ 原始条目 + 各源结果。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DigestDetail {
    pub digest: Option<Digest>,
    pub items: Vec<DigestItem>,
    pub source_runs: Vec<DigestSourceRun>,
}

/// 总结结果的 future：成功返回 (实际使用的模型, 正文)。
pub type DigestModelFuture<'a> =
    Pin<Box<dyn Future<Output = Result<(String, String), String>> + Send + 'a>>;

/// 总结模型的可注入接口；生产走 Router，测试用假实现。
pub trait DigestModel: Send + Sync {
    fn summarize<'a>(
        &'a self,
        preferred: Option<&'a str>,
        system: &'a str,
        user: &'a str,
    ) -> DigestModelFuture<'a>;
}

/// 通过本地 Router 的 `/v1/chat/completions` 总结。
pub struct GatewayDigestModel {
    gateway: Arc<GatewayRuntime>,
}

impl GatewayDigestModel {
    pub fn new(gateway: Arc<GatewayRuntime>) -> Self {
        Self { gateway }
    }
}

impl DigestModel for GatewayDigestModel {
    fn summarize<'a>(
        &'a self,
        preferred: Option<&'a str>,
        system: &'a str,
        user: &'a str,
    ) -> DigestModelFuture<'a> {
        Box::pin(async move {
            let endpoint = self.gateway.endpoint().await;
            if !endpoint.ready {
                return Err(endpoint.detail.unwrap_or_else(|| "网关未就绪".into()));
            }
            let preferred = preferred.map(str::trim).filter(|value| !value.is_empty());
            let model = preferred
                .filter(|value| endpoint.models.iter().any(|item| item == value))
                .map(ToOwned::to_owned)
                .or_else(|| endpoint.models.first().cloned())
                .ok_or_else(|| "网关没有可用模型".to_owned())?;
            let messages = [
                ChatMessage::system(system.to_owned()),
                ChatMessage::user(user.to_owned()),
            ];
            let content = chat_completion(
                &endpoint,
                &model,
                &messages,
                Duration::from_secs(MODEL_TIMEOUT_SECS),
            )
            .await?;
            Ok((model, content))
        })
    }
}

pub struct DigestService {
    database: Database,
    gateway: Option<Arc<GatewayRuntime>>,
    model: Option<Arc<dyn DigestModel>>,
}

impl DigestService {
    pub fn new(database: Database) -> Self {
        if let Err(error) = database
            .digests()
            .ensure_builtin_sources(&builtin_sources())
        {
            eprintln!("digest: 补齐内置信源失败：{error}");
        }
        if let Err(error) = database.digests().recover_interrupted() {
            eprintln!("digest: 收尾中断的生成任务失败：{error}");
        }
        Self {
            database,
            gateway: None,
            model: None,
        }
    }

    pub fn with_gateway(mut self, gateway: Arc<GatewayRuntime>) -> Self {
        self.gateway = Some(gateway);
        self
    }

    #[cfg(test)]
    pub fn with_model(mut self, model: Arc<dyn DigestModel>) -> Self {
        self.model = Some(model);
        self
    }

    pub fn settings(&self) -> Result<DigestSettings, String> {
        load_settings(&self.database)
    }

    pub fn save_settings(&self, settings: &DigestSettings) -> Result<DigestSettings, String> {
        save_settings(&self.database, settings)?;
        load_settings(&self.database)
    }

    pub fn list_digests(&self, limit: usize) -> Result<Vec<DigestSummary>, String> {
        self.database
            .digests()
            .list_digests(limit)
            .map_err(|error| error.to_string())
    }

    pub fn detail(&self, date: &str) -> Result<DigestDetail, String> {
        let digest = self
            .database
            .digests()
            .get_digest(date)
            .map_err(|error| error.to_string())?;
        let items = self
            .database
            .digests()
            .list_items(date)
            .map_err(|error| error.to_string())?;
        let source_runs = self
            .database
            .digests()
            .list_source_runs(date)
            .map_err(|error| error.to_string())?;
        Ok(DigestDetail {
            digest,
            items,
            source_runs,
        })
    }

    pub fn list_sources(&self) -> Result<Vec<DigestSource>, String> {
        self.database
            .digests()
            .list_sources()
            .map_err(|error| error.to_string())
    }

    pub fn save_source(&self, mut source: DigestSource) -> Result<DigestSource, String> {
        source.id = source.id.trim().to_owned();
        if source.id.is_empty() {
            source.id = format!("custom-{}", Uuid::new_v4());
        }
        source.name = source.name.trim().to_owned();
        if source.name.is_empty() {
            return Err("信源名称不能为空".into());
        }
        source.url = source.url.trim().to_owned();
        if !(source.url.starts_with("http://") || source.url.starts_with("https://")) {
            return Err("信源地址必须以 http:// 或 https:// 开头".into());
        }
        source.adapter = source.adapter.trim().to_owned();
        if !ADAPTERS.contains(&source.adapter.as_str()) {
            return Err(format!("不支持的信源适配器：{}", source.adapter));
        }
        source.max_items = source.max_items.clamp(1, 50);
        source.weight = source.weight.clamp(1, 10);
        if !source.options.is_object() {
            source.options = serde_json::json!({});
        }
        let existing = self
            .database
            .digests()
            .get_source(&source.id)
            .map_err(|error| error.to_string())?;
        match existing {
            Some(existing) => {
                source.builtin = existing.builtin;
                // 内置源的适配器由代码维护，界面只改开关与展示名。
                if existing.builtin {
                    source.adapter = existing.adapter;
                }
            }
            None => {
                source.builtin = false;
                if source.adapter != "rss" {
                    return Err("自定义信源目前只支持 RSS".into());
                }
            }
        }
        self.database
            .digests()
            .upsert_source(&source)
            .map_err(|error| error.to_string())
    }

    pub fn delete_source(&self, id: &str) -> Result<bool, String> {
        let existing = self
            .database
            .digests()
            .get_source(id)
            .map_err(|error| error.to_string())?;
        match existing {
            Some(source) if source.builtin => Err("内置信源不能删除，只能停用".into()),
            Some(_) => self
                .database
                .digests()
                .delete_source(id)
                .map_err(|error| error.to_string()),
            None => Ok(false),
        }
    }

    /// 今天是否该自动跑；返回 (日期, 本次尝试序号)。
    pub fn due_attempt(&self) -> Option<(String, i64)> {
        let settings = load_settings(&self.database).ok()?;
        let now = Local::now();
        let date = now.format("%Y-%m-%d").to_string();
        let existing = self.database.digests().get_digest(&date).ok().flatten();
        if !should_auto_run(&settings, now, existing.as_ref()) {
            return None;
        }
        let attempt = existing.map(|digest| digest.attempt).unwrap_or(0) + 1;
        Some((date, attempt))
    }

    /// 手动「立即生成」：覆盖当天记录；正在生成时拒绝。
    pub async fn generate_now(&self) -> Result<Digest, String> {
        let date = Local::now().format("%Y-%m-%d").to_string();
        let existing = self
            .database
            .digests()
            .get_digest(&date)
            .map_err(|error| error.to_string())?;
        if existing
            .as_ref()
            .is_some_and(|digest| digest.status == DigestStatus::Running)
        {
            return Err("正在生成中，请稍候".into());
        }
        let attempt = existing.map(|digest| digest.attempt).unwrap_or(0) + 1;
        self.run_digest(&date, attempt).await
    }

    /// 执行一次完整生成。无论成功失败都会把状态写回数据库。
    pub async fn run_digest(&self, date: &str, attempt: i64) -> Result<Digest, String> {
        let settings = load_settings(&self.database)?;
        let sources = self.list_sources()?;
        let _running = self
            .database
            .digests()
            .start_run(date, settings.model.as_deref(), attempt)
            .map_err(|error| error.to_string())?;

        let result = self.run_pipeline(date, &settings, &sources).await;
        match result {
            Ok((content, model)) => self
                .database
                .digests()
                .finish_success(date, &content, &model)
                .map_err(|error| error.to_string()),
            Err(error) => {
                let _ = self.database.digests().finish_failed(date, &error, attempt);
                Err(error)
            }
        }
    }

    async fn run_pipeline(
        &self,
        date: &str,
        settings: &DigestSettings,
        sources: &[DigestSource],
    ) -> Result<(String, String), String> {
        let outcome = fetch_all(&self.database, sources, Utc::now()).await;
        self.database
            .digests()
            .replace_items(date, &outcome.items)
            .map_err(|error| error.to_string())?;
        self.database
            .digests()
            .replace_source_runs(date, &outcome.runs)
            .map_err(|error| error.to_string())?;

        if outcome.items.is_empty() {
            let details = outcome
                .runs
                .iter()
                .filter_map(|run| {
                    run.error
                        .as_deref()
                        .map(|error| format!("{}：{error}", run.source_id))
                })
                .take(3)
                .collect::<Vec<_>>()
                .join("；");
            return Err(if details.is_empty() {
                "没有抓取到最近 24 小时内的内容".into()
            } else {
                format!("没有抓取到内容（{details}）")
            });
        }

        let messages = build_messages(date, &settings.preferences, &outcome.items, sources);
        let system = &messages[0].content;
        let user = &messages[1].content;
        let model = match &self.model {
            Some(model) => Arc::clone(model),
            None => match &self.gateway {
                Some(gateway) => Arc::new(GatewayDigestModel::new(Arc::clone(gateway))),
                None => return Err("未配置总结模型".into()),
            },
        };
        let (used_model, content) = model
            .summarize(settings.model.as_deref(), system, user)
            .await?;
        Ok((content, used_model))
    }
}

pub fn load_settings(database: &Database) -> Result<DigestSettings, String> {
    let settings = database.settings();
    let enabled = settings
        .get(SETTING_ENABLED)
        .map_err(|error| error.to_string())?
        .map(|value| value != "false")
        .unwrap_or(true);
    let schedule_time = settings
        .get(SETTING_SCHEDULE)
        .map_err(|error| error.to_string())?
        .and_then(|value| validate_schedule_time(&value).ok())
        .unwrap_or_else(|| DEFAULT_SCHEDULE.to_owned());
    let preferences = settings
        .get(SETTING_PREFERENCES)
        .map_err(|error| error.to_string())?
        .unwrap_or_default();
    let model = settings
        .get(SETTING_MODEL)
        .map_err(|error| error.to_string())?
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty());
    Ok(DigestSettings {
        enabled,
        schedule_time,
        preferences,
        model,
    })
}

pub fn save_settings(database: &Database, settings: &DigestSettings) -> Result<(), String> {
    let schedule_time = validate_schedule_time(&settings.schedule_time)?;
    let preferences = settings.preferences.trim();
    if preferences.chars().count() > PREFERENCES_MAX_CHARS {
        return Err(format!("偏好内容不能超过 {PREFERENCES_MAX_CHARS} 字"));
    }
    let model = settings
        .model
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty());
    let repository = database.settings();
    repository
        .set(
            SETTING_ENABLED,
            if settings.enabled { "true" } else { "false" },
        )
        .map_err(|error| error.to_string())?;
    repository
        .set(SETTING_SCHEDULE, &schedule_time)
        .map_err(|error| error.to_string())?;
    repository
        .set(SETTING_PREFERENCES, preferences)
        .map_err(|error| error.to_string())?;
    repository
        .set(SETTING_MODEL, model.unwrap_or(""))
        .map_err(|error| error.to_string())?;
    Ok(())
}

pub fn validate_schedule_time(value: &str) -> Result<String, String> {
    let value = value.trim();
    let parsed = NaiveTime::parse_from_str(value, "%H:%M")
        .map_err(|_| "定时时间格式应为 HH:MM".to_owned())?;
    Ok(format!("{:02}:{:02}", parsed.hour(), parsed.minute()))
}

/// 自动调度判据：已启用 + 今天已到点 + 今天没有成功/正在运行 + 失败未超过重试上限。
pub fn should_auto_run(
    settings: &DigestSettings,
    now: DateTime<Local>,
    existing: Option<&Digest>,
) -> bool {
    if !settings.enabled {
        return false;
    }
    let Ok(schedule) = NaiveTime::parse_from_str(&settings.schedule_time, "%H:%M") else {
        return false;
    };
    if now.time() < schedule {
        return false;
    }
    match existing {
        None => true,
        Some(digest) => match digest.status {
            DigestStatus::Success | DigestStatus::Running => false,
            DigestStatus::Failed => {
                if digest.attempt >= MAX_ATTEMPTS {
                    return false;
                }
                let Some(finished) = digest
                    .finished_at
                    .as_deref()
                    .and_then(|value| DateTime::parse_from_rfc3339(value).ok())
                else {
                    return true;
                };
                Utc::now()
                    >= finished.with_timezone(&Utc) + chrono::Duration::minutes(RETRY_DELAY_MINUTES)
            }
        },
    }
}

/// 给调度器用：把失败通知与重试次数绑定在一起。
#[derive(Debug, Clone)]
pub enum ScheduledOutcome {
    Skipped,
    Succeeded(Digest),
    Failed {
        date: String,
        attempt: i64,
        error: String,
    },
}

/// 调度器每轮调用：判断是否该跑并执行一次；不抛错，结果交给调用方决定是否通知。
pub async fn check_and_run(service: &DigestService) -> ScheduledOutcome {
    let Some((date, attempt)) = service.due_attempt() else {
        return ScheduledOutcome::Skipped;
    };
    match service.run_digest(&date, attempt).await {
        Ok(digest) => ScheduledOutcome::Succeeded(digest),
        Err(error) => ScheduledOutcome::Failed {
            date,
            attempt,
            error,
        },
    }
}

/// 给测试用：构造本地时间。
#[cfg(test)]
fn local_datetime(year: i32, month: u32, day: u32, hour: u32, minute: u32) -> DateTime<Local> {
    use chrono::TimeZone;
    Local
        .with_ymd_and_hms(year, month, day, hour, minute, 0)
        .single()
        .expect("valid local time")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::DigestStatus;
    use chrono::Datelike;

    fn settings(enabled: bool, time: &str) -> DigestSettings {
        DigestSettings {
            enabled,
            schedule_time: time.into(),
            preferences: String::new(),
            model: None,
        }
    }

    fn digest(status: DigestStatus, attempt: i64, finished_at: Option<String>) -> Digest {
        Digest {
            date: "2026-12-17".into(),
            status,
            content_md: None,
            model: None,
            error: None,
            attempt,
            started_at: "2026-12-17T00:00:00Z".into(),
            finished_at,
        }
    }

    #[test]
    fn auto_run_respects_enable_and_schedule() {
        let now = local_datetime(2026, 12, 17, 8, 0);
        assert!(!should_auto_run(&settings(false, "08:00"), now, None));
        assert!(!should_auto_run(&settings(true, "09:00"), now, None));
        assert!(should_auto_run(&settings(true, "08:00"), now, None));
    }

    #[test]
    fn auto_run_skips_success_and_running() {
        let now = local_datetime(2026, 12, 17, 10, 0);
        let settings = settings(true, "08:00");
        assert!(!should_auto_run(
            &settings,
            now,
            Some(&digest(DigestStatus::Success, 1, None))
        ));
        assert!(!should_auto_run(
            &settings,
            now,
            Some(&digest(DigestStatus::Running, 1, None))
        ));
    }

    #[test]
    fn failed_run_retries_after_delay_up_to_three_attempts() {
        let now = local_datetime(2026, 12, 17, 10, 0);
        let settings = settings(true, "08:00");
        let recent = digest(
            DigestStatus::Failed,
            1,
            Some(Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true)),
        );
        assert!(!should_auto_run(&settings, now, Some(&recent)));

        let old = digest(DigestStatus::Failed, 1, Some("2026-12-17T01:00:00Z".into()));
        assert!(should_auto_run(&settings, now, Some(&old)));

        let exhausted = digest(DigestStatus::Failed, 3, Some("2026-12-17T01:00:00Z".into()));
        assert!(!should_auto_run(&settings, now, Some(&exhausted)));
    }

    #[test]
    fn schedule_time_validation() {
        assert_eq!(validate_schedule_time("8:05").unwrap(), "08:05");
        assert!(validate_schedule_time("24:00").is_err());
        assert!(validate_schedule_time("08:60").is_err());
    }

    #[test]
    fn settings_round_trip_in_memory() {
        let database = Database::in_memory().expect("db");
        let service = DigestService::new(database);
        let saved = service
            .save_settings(&DigestSettings {
                enabled: false,
                schedule_time: "7:30".into(),
                preferences: "关注 AI".into(),
                model: Some("gpt-6-sol".into()),
            })
            .expect("save");
        assert_eq!(saved.schedule_time, "07:30");
        assert_eq!(saved.preferences, "关注 AI");
        assert_eq!(saved.model.as_deref(), Some("gpt-6-sol"));
        assert!(!saved.enabled);
    }

    #[test]
    fn builtin_sources_are_seeded_and_protected() {
        let database = Database::in_memory().expect("db");
        let service = DigestService::new(database);
        let sources = service.list_sources().expect("sources");
        assert_eq!(sources.len(), 19);
        assert_eq!(sources.iter().filter(|source| source.enabled).count(), 12);
        assert!(service.delete_source("gov_cn").is_err());

        let custom = DigestSource {
            id: String::new(),
            name: "我的 RSS".into(),
            domain: crate::domain::DigestDomain::Tech,
            layer: crate::domain::DigestLayer::Supplement,
            adapter: "rss".into(),
            url: "https://example.com/feed.xml".into(),
            enabled: true,
            max_items: 10,
            weight: 1,
            options: serde_json::json!({}),
            builtin: false,
        };
        let saved = service.save_source(custom).expect("save custom");
        assert!(saved.id.starts_with("custom-"));
        assert!(!saved.builtin);
        assert!(service.delete_source(&saved.id).expect("delete custom"));
    }

    #[tokio::test]
    async fn run_with_no_enabled_sources_records_failure() {
        struct FakeModel;

        impl DigestModel for FakeModel {
            fn summarize<'a>(
                &'a self,
                _preferred: Option<&'a str>,
                _system: &'a str,
                _user: &'a str,
            ) -> DigestModelFuture<'a> {
                Box::pin(async { Ok(("fake-model".to_string(), "# 朝闻夕拾".to_string())) })
            }
        }

        let database = Database::in_memory().expect("db");
        let service = DigestService::new(database);
        for mut source in service.list_sources().expect("sources") {
            source.enabled = false;
            service.save_source(source).expect("disable source");
        }
        let service = service.with_model(Arc::new(FakeModel));
        let error = service
            .run_digest("2026-12-17", 1)
            .await
            .expect_err("no sources should fail");
        assert!(error.contains("没有抓取到"), "unexpected error: {error}");

        let detail = service.detail("2026-12-17").expect("detail");
        let digest = detail.digest.expect("record");
        assert_eq!(digest.status, DigestStatus::Failed);
        assert_eq!(digest.attempt, 1);
        assert!(digest.error.is_some());
        assert!(detail.items.is_empty());
    }

    #[test]
    fn date_helper_is_sanity_checked() {
        let now = Local::now();
        assert!(now.year() >= 2024);
    }
}
