use reqwest::Client;
use scraper::{Html, Selector};
use serde::Deserialize;

use super::{
    FetchedItem, clean_text, collapse_whitespace, fetch_text, normalize_date, truncate_chars,
};
use crate::{
    domain::DigestSource,
    infrastructure::{db::Database, secrets},
};

const SUMMARY_MAX_CHARS: usize = 300;
const GITHUB_API: &str = "https://api.github.com";

/// 解析 GitHub Trending 页面。页面没有官方 API，HTML 结构变化时回退到 Search API。
pub(crate) fn parse_trending(html: &str) -> Vec<FetchedItem> {
    let document = Html::parse_document(html);
    let Ok(card_selector) = Selector::parse("article.Box-row") else {
        return Vec::new();
    };
    let Ok(link_selector) = Selector::parse("h2 a[href]") else {
        return Vec::new();
    };
    let Ok(description_selector) = Selector::parse("p") else {
        return Vec::new();
    };
    let Ok(heat_selector) = Selector::parse("span[class*='float-sm-right']") else {
        return Vec::new();
    };

    let mut items = Vec::new();
    for card in document.select(&card_selector) {
        let Some(link) = card.select(&link_selector).next() else {
            continue;
        };
        let Some(href) = link.value().attr("href") else {
            continue;
        };
        let path = href.trim().trim_matches('/').trim();
        if path.is_empty() {
            continue;
        }
        let title = collapse_whitespace(&link.text().collect::<Vec<_>>().join(" "));
        let title = if title.is_empty() {
            path.to_owned()
        } else {
            title
        };
        let summary = card
            .select(&description_selector)
            .next()
            .map(|node| collapse_whitespace(&node.text().collect::<Vec<_>>().join(" ")))
            .filter(|value| !value.is_empty())
            .map(|value| truncate_chars(&value, SUMMARY_MAX_CHARS));
        let heat = card
            .select(&heat_selector)
            .next()
            .map(|node| collapse_whitespace(&node.text().collect::<Vec<_>>().join(" ")))
            .filter(|value| !value.is_empty());
        items.push(FetchedItem {
            title,
            url: format!("https://github.com/{path}"),
            summary,
            published_at: None,
            heat,
        });
    }
    items
}

pub(super) async fn fetch_trending(
    client: &Client,
    source: &DigestSource,
) -> Result<Vec<FetchedItem>, String> {
    if let Ok(html) = fetch_text(
        client,
        &source.url,
        Some("text/html, application/xhtml+xml, */*"),
    )
    .await
    {
        let items = parse_trending(&html);
        if !items.is_empty() {
            return Ok(items);
        }
    }
    search_trending(client, source).await
}

#[derive(Debug, Deserialize)]
struct SearchResponse {
    #[serde(default)]
    items: Vec<SearchRepo>,
}

#[derive(Debug, Deserialize)]
struct SearchRepo {
    full_name: String,
    html_url: String,
    description: Option<String>,
    stargazers_count: Option<i64>,
    created_at: Option<String>,
}

async fn search_trending(
    client: &Client,
    source: &DigestSource,
) -> Result<Vec<FetchedItem>, String> {
    let since = (chrono::Local::now() - chrono::Duration::days(7))
        .format("%Y-%m-%d")
        .to_string();
    let url = format!(
        "{GITHUB_API}/search/repositories?q=created:%3E{since}+stars:%3E10&sort=stars&order=desc&per_page={}",
        source.max_items()
    );
    let mut request = client
        .get(&url)
        .header(reqwest::header::ACCEPT, "application/vnd.github+json")
        .header(
            reqwest::header::USER_AGENT,
            concat!("TomatoDesk/", env!("CARGO_PKG_VERSION")),
        );
    if let Ok(Some(token)) = secrets::get_github_token() {
        request = request.bearer_auth(token);
    }
    let response = request.send().await.map_err(|error| error.to_string())?;
    if !response.status().is_success() {
        return Err(format!("GitHub Search API 返回 HTTP {}", response.status()));
    }
    let payload: SearchResponse = response.json().await.map_err(|error| error.to_string())?;
    Ok(payload
        .items
        .into_iter()
        .map(|repo| FetchedItem {
            title: repo.full_name,
            url: repo.html_url,
            summary: repo
                .description
                .map(|value| truncate_chars(&collapse_whitespace(&value), SUMMARY_MAX_CHARS)),
            published_at: repo
                .created_at
                .as_deref()
                .and_then(|value| normalize_date(value, None)),
            heat: repo.stargazers_count.map(|stars| format!("★ {stars}")),
        })
        .collect())
}

#[derive(Debug, Deserialize)]
struct Release {
    tag_name: String,
    name: Option<String>,
    body: Option<String>,
    html_url: String,
    published_at: Option<String>,
    #[serde(default)]
    draft: bool,
}

pub(super) async fn fetch_releases(
    database: &Database,
    client: &Client,
    _source: &DigestSource,
) -> Result<Vec<FetchedItem>, String> {
    let repos = database
        .github_repos()
        .list()
        .map_err(|error| error.to_string())?;
    let token = secrets::get_github_token().ok().flatten();
    let mut items = Vec::new();
    let mut last_error: Option<String> = None;
    for repo in repos.into_iter().filter(|repo| repo.enabled).take(20) {
        let url = format!(
            "{GITHUB_API}/repos/{}/{}/releases?per_page=5",
            repo.owner, repo.name
        );
        let mut request = client
            .get(&url)
            .header(reqwest::header::ACCEPT, "application/vnd.github+json")
            .header(
                reqwest::header::USER_AGENT,
                concat!("TomatoDesk/", env!("CARGO_PKG_VERSION")),
            );
        if let Some(token) = token.as_deref() {
            request = request.bearer_auth(token);
        }
        match request.send().await {
            Ok(response) if response.status().is_success() => {
                match response.json::<Vec<Release>>().await {
                    Ok(releases) => {
                        for release in releases.into_iter().filter(|release| !release.draft) {
                            let summary = release
                                .body
                                .as_deref()
                                .map(|body| truncate_chars(&clean_text(body), SUMMARY_MAX_CHARS))
                                .filter(|value| !value.is_empty());
                            items.push(FetchedItem {
                                title: format!(
                                    "{} {}",
                                    release.name.as_deref().unwrap_or(repo.name.as_str()).trim(),
                                    release.tag_name.trim()
                                )
                                .trim()
                                .to_owned(),
                                url: release.html_url,
                                summary,
                                published_at: release
                                    .published_at
                                    .as_deref()
                                    .and_then(|value| normalize_date(value, None)),
                                heat: None,
                            });
                        }
                    }
                    Err(error) => last_error = Some(error.to_string()),
                }
            }
            Ok(response) => {
                last_error = Some(format!("GitHub Releases 返回 HTTP {}", response.status()))
            }
            Err(error) => last_error = Some(error.to_string()),
        }
    }
    if items.is_empty()
        && let Some(error) = last_error
    {
        return Err(error);
    }
    items.sort_by(|left, right| right.published_at.cmp(&left.published_at));
    Ok(items)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_trending_cards() {
        let html = r#"<html><body>
          <article class="Box-row">
            <h2><a href="/rust-lang/rust"> rust-lang / rust </a></h2>
            <p>A language empowering everyone.</p>
            <span class="d-inline-block float-sm-right">1,234 stars today</span>
          </article>
        </body></html>"#;
        let items = parse_trending(html);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].url, "https://github.com/rust-lang/rust");
        assert_eq!(
            items[0].summary.as_deref(),
            Some("A language empowering everyone.")
        );
        assert_eq!(items[0].heat.as_deref(), Some("1,234 stars today"));
    }
}
