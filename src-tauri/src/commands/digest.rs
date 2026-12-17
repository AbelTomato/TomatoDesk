use std::sync::Arc;

use chrono::NaiveDate;
use serde::Deserialize;
use serde_json::Value;
use tauri::{Emitter, State};

use crate::{
    application::digest::{DigestDetail, DigestService},
    domain::{Digest, DigestDomain, DigestLayer, DigestSettings, DigestSource, DigestSummary},
};

use super::{
    dto::{parse_input, parse_optional_input},
    error::{CommandError, CommandResult},
};

const DEFAULT_HISTORY_LIMIT: u32 = 30;
const MAX_HISTORY_LIMIT: u32 = 200;

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DigestListInput {
    pub limit: Option<u32>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DigestDateInput {
    pub date: String,
}

impl DigestDateInput {
    fn validate(self) -> CommandResult<String> {
        let date = self.date.trim().to_owned();
        if date.len() != 10 || NaiveDate::parse_from_str(&date, "%Y-%m-%d").is_err() {
            return Err(CommandError::validation("日期格式应为 YYYY-MM-DD"));
        }
        Ok(date)
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SaveDigestSettingsInput {
    pub enabled: bool,
    pub schedule_time: String,
    pub preferences: String,
    pub model: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SaveDigestSourceInput {
    pub id: Option<String>,
    pub name: String,
    pub domain: DigestDomain,
    pub layer: DigestLayer,
    pub adapter: String,
    pub url: String,
    pub enabled: bool,
    pub max_items: Option<i64>,
    pub weight: Option<i64>,
    pub options: Option<Value>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DigestSourceIdInput {
    pub id: String,
}

impl DigestSourceIdInput {
    fn validate(self) -> CommandResult<String> {
        let id = self.id.trim().to_owned();
        if id.is_empty() {
            return Err(CommandError::validation("信源 id 不能为空"));
        }
        Ok(id)
    }
}

pub(super) fn get_digest_settings_in(service: &DigestService) -> CommandResult<DigestSettings> {
    service.settings().map_err(CommandError::internal)
}

#[tauri::command]
pub fn get_digest_settings(
    service: State<'_, Arc<DigestService>>,
) -> CommandResult<DigestSettings> {
    get_digest_settings_in(&service)
}

pub(super) fn save_digest_settings_in(
    service: &DigestService,
    input: SaveDigestSettingsInput,
) -> CommandResult<DigestSettings> {
    let settings = DigestSettings {
        enabled: input.enabled,
        schedule_time: input.schedule_time,
        preferences: input.preferences,
        model: input.model,
    };
    service
        .save_settings(&settings)
        .map_err(CommandError::validation)
}

#[tauri::command]
pub fn save_digest_settings(
    service: State<'_, Arc<DigestService>>,
    input: Option<Value>,
) -> CommandResult<DigestSettings> {
    save_digest_settings_in(&service, parse_input(input)?)
}

pub(super) fn list_digests_in(
    service: &DigestService,
    input: DigestListInput,
) -> CommandResult<Vec<DigestSummary>> {
    let limit = input
        .limit
        .unwrap_or(DEFAULT_HISTORY_LIMIT)
        .clamp(1, MAX_HISTORY_LIMIT) as usize;
    service.list_digests(limit).map_err(CommandError::internal)
}

#[tauri::command]
pub fn list_digests(
    service: State<'_, Arc<DigestService>>,
    input: Option<Value>,
) -> CommandResult<Vec<DigestSummary>> {
    list_digests_in(&service, parse_optional_input(input)?)
}

pub(super) fn get_digest_detail_in(
    service: &DigestService,
    input: DigestDateInput,
) -> CommandResult<DigestDetail> {
    let date = input.validate()?;
    service.detail(&date).map_err(CommandError::internal)
}

#[tauri::command]
pub fn get_digest_detail(
    service: State<'_, Arc<DigestService>>,
    input: Option<Value>,
) -> CommandResult<DigestDetail> {
    get_digest_detail_in(&service, parse_input(input)?)
}

#[tauri::command]
pub async fn generate_digest_now(
    service: State<'_, Arc<DigestService>>,
    app: tauri::AppHandle,
) -> CommandResult<Digest> {
    let service = Arc::clone(service.inner());
    let result = service.generate_now().await;
    let _ = app.emit("digest-updated", ());
    result.map_err(CommandError::internal)
}

pub(super) fn list_digest_sources_in(service: &DigestService) -> CommandResult<Vec<DigestSource>> {
    service.list_sources().map_err(CommandError::internal)
}

#[tauri::command]
pub fn list_digest_sources(
    service: State<'_, Arc<DigestService>>,
) -> CommandResult<Vec<DigestSource>> {
    list_digest_sources_in(&service)
}

pub(super) fn save_digest_source_in(
    service: &DigestService,
    input: SaveDigestSourceInput,
) -> CommandResult<DigestSource> {
    let existing_options = input
        .id
        .as_deref()
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .and_then(|id| {
            service
                .list_sources()
                .ok()?
                .into_iter()
                .find(|source| source.id == id)
                .map(|source| source.options)
        })
        .unwrap_or_else(|| serde_json::json!({}));
    let source = DigestSource {
        id: input.id.unwrap_or_default(),
        name: input.name,
        domain: input.domain,
        layer: input.layer,
        adapter: input.adapter,
        url: input.url,
        enabled: input.enabled,
        max_items: input.max_items.unwrap_or(15),
        weight: input.weight.unwrap_or(1),
        options: input.options.unwrap_or(existing_options),
        builtin: false,
    };
    service
        .save_source(source)
        .map_err(CommandError::validation)
}

#[tauri::command]
pub fn save_digest_source(
    service: State<'_, Arc<DigestService>>,
    input: Option<Value>,
) -> CommandResult<DigestSource> {
    save_digest_source_in(&service, parse_input(input)?)
}

pub(super) fn delete_digest_source_in(
    service: &DigestService,
    input: DigestSourceIdInput,
) -> CommandResult<bool> {
    let id = input.validate()?;
    service.delete_source(&id).map_err(CommandError::validation)
}

#[tauri::command]
pub fn delete_digest_source(
    service: State<'_, Arc<DigestService>>,
    input: Option<Value>,
) -> CommandResult<bool> {
    delete_digest_source_in(&service, parse_input(input)?)
}
