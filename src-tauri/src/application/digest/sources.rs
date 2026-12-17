use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::{Duration, Instant},
};

use chrono::{DateTime, Utc};
use reqwest::{Client, Url};
use tokio::{sync::Semaphore, task::JoinSet};

use crate::{
    domain::{DigestItemInput, DigestLayer, DigestSource, DigestSourceRun, SourceRunStatus},
    infrastructure::{db::Database, digest::fetch_source},
};

/// 单个源一次抓取的窗口：只保留最近 24 小时；没有发布时间的条目按抓取时刻计。
const WINDOW_HOURS: i64 = 24;
/// 进入模型的条目总上限，防止上下文过长。
const MAX_TOTAL_ITEMS: usize = 80;
/// 全局并发：同时最多抓 4 个源。
const MAX_CONCURRENCY: usize = 4;
const TITLE_SIMILARITY: f64 = 0.55;

#[derive(Debug, Clone)]
pub struct FetchOutcome {
    pub items: Vec<DigestItemInput>,
    pub runs: Vec<DigestSourceRun>,
}

pub async fn fetch_all(
    database: &Database,
    sources: &[DigestSource],
    now: DateTime<Utc>,
) -> FetchOutcome {
    let enabled: Vec<DigestSource> = sources
        .iter()
        .filter(|source| source.enabled)
        .cloned()
        .collect();
    if enabled.is_empty() {
        return FetchOutcome {
            items: Vec::new(),
            runs: Vec::new(),
        };
    }

    let client = match Client::builder()
        .timeout(Duration::from_secs(20))
        .user_agent(concat!("TomatoDesk/", env!("CARGO_PKG_VERSION")))
        .build()
    {
        Ok(client) => client,
        Err(error) => {
            return FetchOutcome {
                items: Vec::new(),
                runs: enabled
                    .into_iter()
                    .map(|source| DigestSourceRun {
                        source_id: source.id,
                        status: SourceRunStatus::Failed,
                        item_count: 0,
                        duration_ms: 0,
                        error: Some(format!("无法创建 HTTP 客户端：{error}")),
                    })
                    .collect(),
            };
        }
    };

    let semaphore = Arc::new(Semaphore::new(MAX_CONCURRENCY));
    let mut set = JoinSet::new();
    for source in enabled {
        let database = database.clone();
        let client = client.clone();
        let semaphore = Arc::clone(&semaphore);
        set.spawn(async move {
            let permit = semaphore.acquire_owned().await;
            let started = Instant::now();
            let result = fetch_source(&database, &client, &source).await;
            drop(permit);
            (source, result, started.elapsed().as_millis() as i64)
        });
    }

    let mut results = Vec::new();
    while let Some(joined) = set.join_next().await {
        if let Ok(value) = joined {
            results.push(value);
        }
    }
    results.sort_by(|left, right| left.0.id.cmp(&right.0.id));

    let cutoff = now - chrono::Duration::hours(WINDOW_HOURS);
    let mut raw_items: Vec<DigestItemInput> = Vec::new();
    let mut runs = Vec::new();
    for (source, result, duration_ms) in results {
        match result {
            Ok(fetched) => {
                let kept: Vec<_> = fetched
                    .into_iter()
                    .filter(|item| {
                        item.published_at
                            .as_deref()
                            .and_then(crate::infrastructure::digest::parse_timestamp)
                            .is_none_or(|timestamp| timestamp >= cutoff)
                    })
                    .collect();
                let count = kept.len() as i64;
                for item in kept {
                    raw_items.push(DigestItemInput {
                        source_id: source.id.clone(),
                        domain: source.domain,
                        layer: source.layer,
                        title: item.title,
                        url: item.url,
                        summary: item.summary,
                        published_at: item.published_at,
                        heat: item.heat,
                        cluster_key: None,
                    });
                }
                runs.push(DigestSourceRun {
                    source_id: source.id,
                    status: SourceRunStatus::Ok,
                    item_count: count,
                    duration_ms,
                    error: None,
                });
            }
            Err(error) => runs.push(DigestSourceRun {
                source_id: source.id,
                status: SourceRunStatus::Failed,
                item_count: 0,
                duration_ms,
                error: Some(error),
            }),
        }
    }

    let weights: HashMap<String, i64> = sources
        .iter()
        .map(|source| (source.id.clone(), source.weight))
        .collect();
    let items = dedup_and_cluster(raw_items, &weights);
    FetchOutcome { items, runs }
}

fn layer_rank(layer: DigestLayer) -> u8 {
    match layer {
        DigestLayer::Core => 0,
        DigestLayer::Primary => 1,
        DigestLayer::Opinion => 2,
        DigestLayer::Supplement => 3,
    }
}

#[derive(Debug)]
struct Cluster {
    key: String,
    canonical_url: String,
    normalized_title: String,
    bigrams: HashSet<String>,
}

/// URL 规范化：去 fragment 与追踪参数，去掉末尾斜杠。
pub(crate) fn canonical_url(raw: &str) -> String {
    let trimmed = raw.trim();
    let Ok(mut url) = Url::parse(trimmed) else {
        return trimmed.to_owned();
    };
    url.set_fragment(None);
    let filtered: Vec<(String, String)> = url
        .query_pairs()
        .filter(|(key, _)| {
            let key = key.to_ascii_lowercase();
            !key.starts_with("utm_")
                && !matches!(
                    key.as_str(),
                    "spm" | "from" | "ref" | "source" | "fbclid" | "gclid" | "sa" | "vd_source"
                )
        })
        .map(|(key, value)| (key.into_owned(), value.into_owned()))
        .collect();
    if filtered.is_empty() {
        url.set_query(None);
    } else {
        let query = filtered
            .iter()
            .map(|(key, value)| format!("{key}={value}"))
            .collect::<Vec<_>>()
            .join("&");
        url.set_query(Some(&query));
    }
    let path = url.path().trim_end_matches('/').to_owned();
    url.set_path(if path.is_empty() { "/" } else { &path });
    url.to_string()
}

pub(crate) fn normalize_title(title: &str) -> String {
    title
        .to_lowercase()
        .chars()
        .filter(|character| character.is_alphanumeric())
        .collect()
}

fn bigrams(value: &str) -> HashSet<String> {
    let chars: Vec<char> = value.chars().collect();
    if chars.len() < 2 {
        return chars
            .into_iter()
            .map(|character| character.to_string())
            .collect();
    }
    chars
        .windows(2)
        .map(|window| window.iter().collect())
        .collect()
}

fn jaccard(left: &HashSet<String>, right: &HashSet<String>) -> f64 {
    if left.is_empty() || right.is_empty() {
        return 0.0;
    }
    let intersection = left.intersection(right).count() as f64;
    let union = left.union(right).count() as f64;
    if union == 0.0 {
        0.0
    } else {
        intersection / union
    }
}

/// 去重、聚类并截断到总上限。
pub(crate) fn dedup_and_cluster(
    items: Vec<DigestItemInput>,
    weights: &HashMap<String, i64>,
) -> Vec<DigestItemInput> {
    let mut clusters: Vec<Cluster> = Vec::new();
    let mut seen_urls: HashSet<(String, String)> = HashSet::new();
    let mut output: Vec<DigestItemInput> = Vec::new();

    for mut item in items {
        let url = canonical_url(&item.url);
        let title = normalize_title(&item.title);
        if !seen_urls.insert((item.source_id.clone(), url.clone())) {
            continue;
        }
        let grams = bigrams(&title);
        let matched = clusters.iter().find(|cluster| {
            cluster.canonical_url == url
                || (!cluster.normalized_title.is_empty() && cluster.normalized_title == title)
                || (cluster.normalized_title.chars().count() >= 6
                    && title.chars().count() >= 6
                    && jaccard(&cluster.bigrams, &grams) >= TITLE_SIMILARITY)
        });
        let cluster_key = match matched {
            Some(cluster) => cluster.key.clone(),
            None => {
                let key = format!("event-{}", clusters.len() + 1);
                clusters.push(Cluster {
                    key: key.clone(),
                    canonical_url: url,
                    normalized_title: title,
                    bigrams: grams,
                });
                key
            }
        };
        item.url = canonical_url(&item.url);
        item.cluster_key = Some(cluster_key);
        output.push(item);
    }

    output.sort_by(|left, right| {
        let left_weight = weights.get(&left.source_id).copied().unwrap_or(1);
        let right_weight = weights.get(&right.source_id).copied().unwrap_or(1);
        layer_rank(left.layer)
            .cmp(&layer_rank(right.layer))
            .then_with(|| right_weight.cmp(&left_weight))
            .then_with(|| left.source_id.cmp(&right.source_id))
    });
    output.truncate(MAX_TOTAL_ITEMS);
    output
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::DigestDomain;

    fn item(source: &str, title: &str, url: &str) -> DigestItemInput {
        DigestItemInput {
            source_id: source.into(),
            domain: DigestDomain::Tech,
            layer: DigestLayer::Primary,
            title: title.into(),
            url: url.into(),
            summary: None,
            published_at: None,
            heat: None,
            cluster_key: None,
        }
    }

    #[test]
    fn canonical_url_drops_tracking_parameters() {
        assert_eq!(
            canonical_url("https://example.com/a/?utm_source=x&id=1#frag"),
            "https://example.com/a?id=1"
        );
    }

    #[test]
    fn similar_titles_are_grouped_and_exact_urls_dropped() {
        let weights = HashMap::new();
        let items = vec![
            item(
                "a",
                "Claude Code releases a new feature today",
                "https://a.com/1",
            ),
            item(
                "b",
                "Claude Code releases a new feature today!",
                "https://b.com/2",
            ),
            item(
                "a",
                "Claude Code releases a new feature today",
                "https://a.com/1?utm_source=x",
            ),
        ];
        let result = dedup_and_cluster(items, &weights);
        assert_eq!(result.len(), 2);
        assert_eq!(result[0].cluster_key, result[1].cluster_key);
    }
}
