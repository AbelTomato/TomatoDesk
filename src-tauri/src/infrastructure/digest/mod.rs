//! 朝闻夕拾的信源适配器：把不同来源统一成 `FetchedItem`。
//!
//! 每个适配器只负责「拉取 + 解析」，不写库、不做时间窗口与去重；这些编排逻辑在
//! `application::digest`。适配器解析函数与网络请求分开，便于用本地夹具测试。

mod changelog;
mod github;
mod html;
mod json;
pub mod presets;
mod rss;

use std::time::Duration;

use chrono::{DateTime, Local, NaiveDate, NaiveDateTime, SecondsFormat, TimeZone, Utc};
use reqwest::Client;
use scraper::Html;

use crate::{domain::DigestSource, infrastructure::db::Database};

/// 一个源解析出的原始条目。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FetchedItem {
    pub title: String,
    pub url: String,
    pub summary: Option<String>,
    /// 统一为 RFC3339 UTC；无法解析时为 `None`。
    pub published_at: Option<String>,
    /// 热度/分数之类的展示信息，例如「1234 万热度」「320 points」。
    pub heat: Option<String>,
}

impl FetchedItem {
    pub fn new(title: impl Into<String>, url: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            url: url.into(),
            summary: None,
            published_at: None,
            heat: None,
        }
    }
}

/// 抓取一个源并截断到 `max_items`。
pub async fn fetch_source(
    database: &Database,
    client: &Client,
    source: &DigestSource,
) -> Result<Vec<FetchedItem>, String> {
    let mut items = match source.adapter.as_str() {
        "rss" => rss::fetch(client, source).await?,
        "json" => json::fetch(client, source).await?,
        "html_list" => html::fetch(client, source).await?,
        "github_trending" => github::fetch_trending(client, source).await?,
        "github_releases" => github::fetch_releases(database, client, source).await?,
        "changelog" => changelog::fetch(client, source).await?,
        other => return Err(format!("未知的信源适配器：{other}")),
    };
    items.retain(|item| !item.title.trim().is_empty() && !item.url.trim().is_empty());
    items.truncate(source.max_items());
    Ok(items)
}

/// 带一次重试的文本抓取。单次超时 15 秒，失败后等 500ms 再试一次。
pub(crate) async fn fetch_text(
    client: &Client,
    url: &str,
    accept: Option<&str>,
) -> Result<String, String> {
    let mut last_error = String::new();
    for attempt in 0..2 {
        let mut request = client.get(url).timeout(Duration::from_secs(15));
        if let Some(accept) = accept {
            request = request.header(reqwest::header::ACCEPT, accept);
        }
        match request.send().await {
            Ok(response) if response.status().is_success() => {
                return response.text().await.map_err(|error| error.to_string());
            }
            Ok(response) => last_error = format!("HTTP {}", response.status()),
            Err(error) => last_error = error.to_string(),
        }
        if attempt == 0 {
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
    }
    Err(last_error)
}

/// 统一日期到 RFC3339 UTC。无法识别时返回 `None`。
pub(crate) fn normalize_date(raw: &str, naive_format: Option<&str>) -> Option<String> {
    let raw = raw.trim();
    if raw.is_empty() {
        return None;
    }
    if let Ok(value) = DateTime::parse_from_rfc2822(raw) {
        return Some(
            value
                .with_timezone(&Utc)
                .to_rfc3339_opts(SecondsFormat::Secs, true),
        );
    }
    if let Ok(value) = DateTime::parse_from_rfc3339(raw) {
        return Some(
            value
                .with_timezone(&Utc)
                .to_rfc3339_opts(SecondsFormat::Secs, true),
        );
    }
    if let Some(format) = naive_format {
        if let Ok(value) = NaiveDateTime::parse_from_str(raw, format)
            && let Some(local) = Local.from_local_datetime(&value).single()
        {
            return Some(
                local
                    .with_timezone(&Utc)
                    .to_rfc3339_opts(SecondsFormat::Secs, true),
            );
        }
        if let Ok(value) = NaiveDate::parse_from_str(raw, format)
            && let Some(local) = value.and_hms_opt(0, 0, 0)
            && let Some(local) = Local.from_local_datetime(&local).single()
        {
            return Some(
                local
                    .with_timezone(&Utc)
                    .to_rfc3339_opts(SecondsFormat::Secs, true),
            );
        }
    }
    None
}

/// 解析 RFC3339 时间戳，供 24 小时窗口过滤使用。
pub(crate) fn parse_timestamp(value: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(value)
        .ok()
        .map(|value| value.with_timezone(&Utc))
}

/// 去掉 HTML 标签并压平空白，用于 RSS 的 description / 热榜摘要。
pub(crate) fn clean_text(input: &str) -> String {
    let fragment = Html::parse_fragment(input);
    let text = fragment.root_element().text().collect::<Vec<_>>().join(" ");
    collapse_whitespace(&text)
}

pub(crate) fn collapse_whitespace(input: &str) -> String {
    input.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub(crate) fn truncate_chars(input: &str, max_chars: usize) -> String {
    if input.chars().count() <= max_chars {
        return input.to_owned();
    }
    input.chars().take(max_chars).collect::<String>() + "…"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_are_normalized_to_rfc3339() {
        let parsed = normalize_date("Tue, 15 Dec 2026 19:11:16 GMT", None).expect("rfc2822");
        assert_eq!(parsed, "2026-12-15T19:11:16Z");
        let parsed = normalize_date("2026-12-17 12:03:01", Some("%Y-%m-%d %H:%M:%S"));
        assert!(parsed.expect("naive").ends_with('Z'));
    }

    #[test]
    fn html_tags_are_stripped_and_whitespace_collapsed() {
        assert_eq!(
            clean_text("<p>Hello <b>world</b></p>\n  next"),
            "Hello world next"
        );
    }
}
