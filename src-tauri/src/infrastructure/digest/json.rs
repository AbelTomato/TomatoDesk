use chrono::{DateTime, SecondsFormat, Utc};
use serde_json::Value;

use super::{FetchedItem, collapse_whitespace, fetch_text, normalize_date, truncate_chars};
use crate::domain::DigestSource;

const SUMMARY_MAX_CHARS: usize = 300;

pub(super) async fn fetch(
    client: &reqwest::Client,
    source: &DigestSource,
) -> Result<Vec<FetchedItem>, String> {
    let format = source
        .options
        .get("format")
        .and_then(|value| value.as_str())
        .unwrap_or_default();
    let text = fetch_text(
        client,
        &source.url,
        Some("application/json, text/plain, */*"),
    )
    .await?;
    match format {
        "cctv" => parse_cctv(&text),
        "baidu_hot" => parse_baidu_hot(&text),
        "zhihu_hot" => parse_zhihu_hot(&text),
        "hacker_news" => parse_hacker_news(&text),
        other => Err(format!("未知的 JSON 信源格式：{other}")),
    }
}

fn strip_jsonp(text: &str) -> &str {
    let trimmed = text.trim();
    let start = trimmed.find('(').map(|index| index + 1);
    let end = trimmed.rfind(')');
    match (start, end) {
        (Some(start), Some(end)) if end > start => &trimmed[start..end],
        _ => trimmed,
    }
}

fn parse_cctv(text: &str) -> Result<Vec<FetchedItem>, String> {
    let payload: Value = serde_json::from_str(strip_jsonp(text))
        .map_err(|error| format!("央视接口解析失败：{error}"))?;
    let list = payload
        .pointer("/data/list")
        .and_then(Value::as_array)
        .ok_or_else(|| "央视接口缺少 data.list".to_owned())?;
    Ok(list
        .iter()
        .filter_map(|item| {
            let title = item.get("title")?.as_str()?.trim();
            let url = item.get("url")?.as_str()?.trim();
            if title.is_empty() || url.is_empty() {
                return None;
            }
            let summary = item
                .get("brief")
                .and_then(Value::as_str)
                .map(|value| truncate_chars(&collapse_whitespace(value), SUMMARY_MAX_CHARS))
                .filter(|value| !value.is_empty());
            Some(FetchedItem {
                title: title.to_owned(),
                url: url.to_owned(),
                summary,
                published_at: item
                    .get("focus_date")
                    .and_then(Value::as_str)
                    .and_then(|value| normalize_date(value, Some("%Y-%m-%d %H:%M:%S"))),
                heat: None,
            })
        })
        .collect())
}

fn parse_baidu_hot(text: &str) -> Result<Vec<FetchedItem>, String> {
    let payload: Value =
        serde_json::from_str(text).map_err(|error| format!("百度热搜解析失败：{error}"))?;
    let items = payload
        .pointer("/data/cards/0/content/0/content")
        .and_then(Value::as_array)
        .ok_or_else(|| "百度热搜缺少条目列表".to_owned())?;
    Ok(items
        .iter()
        .filter_map(|item| {
            let title = item.get("word")?.as_str()?.trim();
            let url = item.get("url")?.as_str()?.trim();
            if title.is_empty() || url.is_empty() {
                return None;
            }
            let heat = item
                .get("hotScore")
                .and_then(Value::as_str)
                .map(|value| format!("热度 {value}"))
                .or_else(|| {
                    item.get("hotTag")
                        .and_then(Value::as_str)
                        .filter(|value| !value.is_empty() && *value != "0")
                        .map(|value| format!("热度 {value}"))
                })
                .or_else(|| {
                    item.get("index")
                        .and_then(Value::as_i64)
                        .map(|index| format!("#{index}"))
                });
            Some(FetchedItem {
                title: title.to_owned(),
                url: url.to_owned(),
                summary: None,
                published_at: None,
                heat,
            })
        })
        .collect())
}

fn parse_zhihu_hot(text: &str) -> Result<Vec<FetchedItem>, String> {
    let payload: Value =
        serde_json::from_str(text).map_err(|error| format!("知乎热榜解析失败：{error}"))?;
    let items = payload
        .get("data")
        .and_then(Value::as_array)
        .ok_or_else(|| "知乎热榜缺少 data".to_owned())?;
    Ok(items
        .iter()
        .filter_map(|item| {
            let target = item.get("target")?;
            let title = target.get("title")?.as_str()?.trim();
            let raw_url = target.get("url")?.as_str()?.trim();
            if title.is_empty() || raw_url.is_empty() {
                return None;
            }
            let url = raw_url.replace(
                "https://api.zhihu.com/questions/",
                "https://www.zhihu.com/question/",
            );
            let heat = item
                .get("detail_text")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(ToOwned::to_owned);
            let published_at = target
                .get("created")
                .and_then(Value::as_i64)
                .and_then(|timestamp| DateTime::<Utc>::from_timestamp(timestamp, 0))
                .map(|value| value.to_rfc3339_opts(SecondsFormat::Secs, true));
            Some(FetchedItem {
                title: title.to_owned(),
                url,
                summary: None,
                published_at,
                heat,
            })
        })
        .collect())
}

fn parse_hacker_news(text: &str) -> Result<Vec<FetchedItem>, String> {
    let payload: Value =
        serde_json::from_str(text).map_err(|error| format!("Hacker News 解析失败：{error}"))?;
    let hits = payload
        .get("hits")
        .and_then(Value::as_array)
        .ok_or_else(|| "Hacker News 缺少 hits".to_owned())?;
    Ok(hits
        .iter()
        .filter_map(|hit| {
            let title = hit.get("title")?.as_str()?.trim();
            if title.is_empty() {
                return None;
            }
            let object_id = hit
                .get("objectID")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let url = hit
                .get("url")
                .and_then(Value::as_str)
                .filter(|value| !value.trim().is_empty())
                .map(ToOwned::to_owned)
                .unwrap_or_else(|| format!("https://news.ycombinator.com/item?id={object_id}"));
            let summary = hit
                .get("story_text")
                .and_then(Value::as_str)
                .map(|value| truncate_chars(&collapse_whitespace(value), SUMMARY_MAX_CHARS))
                .filter(|value| !value.is_empty());
            let points = hit.get("points").and_then(Value::as_i64).unwrap_or(0);
            let comments = hit.get("num_comments").and_then(Value::as_i64).unwrap_or(0);
            let published_at = hit
                .get("created_at_i")
                .and_then(Value::as_i64)
                .and_then(|timestamp| DateTime::<Utc>::from_timestamp(timestamp, 0))
                .map(|value| value.to_rfc3339_opts(SecondsFormat::Secs, true));
            Some(FetchedItem {
                title: title.to_owned(),
                url,
                summary,
                published_at,
                heat: Some(format!("{points} points · {comments} comments")),
            })
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_cctv_jsonp() {
        let text = r#"news({"data":{"list":[{"title":"标题","brief":"摘要","url":"https://news.cctv.com/a","focus_date":"2026-12-17 12:03:01"}]}})"#;
        let items = parse_cctv(text).expect("cctv");
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].title, "标题");
        assert_eq!(items[0].summary.as_deref(), Some("摘要"));
        assert!(items[0].published_at.is_some());
    }

    #[test]
    fn parses_baidu_hot() {
        let text = r#"{"data":{"cards":[{"content":[{"content":[{"word":"热搜一","url":"https://m.baidu.com/s?word=x","index":1}]}]}]}}"#;
        let items = parse_baidu_hot(text).expect("baidu");
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].title, "热搜一");
        assert_eq!(items[0].heat.as_deref(), Some("#1"));
    }

    #[test]
    fn parses_zhihu_hot_and_rewrites_url() {
        let text = r#"{"data":[{"target":{"id":1,"title":"知乎问题","url":"https://api.zhihu.com/questions/1","created":1797407484},"detail_text":"2361 万热度"}]}"#;
        let items = parse_zhihu_hot(text).expect("zhihu");
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].url, "https://www.zhihu.com/question/1");
        assert_eq!(items[0].heat.as_deref(), Some("2361 万热度"));
    }

    #[test]
    fn parses_hacker_news_hits() {
        let text = r#"{"hits":[{"title":"HN story","url":null,"objectID":"42","points":120,"num_comments":30,"created_at_i":1797407484}]}"#;
        let items = parse_hacker_news(text).expect("hn");
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].url, "https://news.ycombinator.com/item?id=42");
        assert_eq!(items[0].heat.as_deref(), Some("120 points · 30 comments"));
    }
}
