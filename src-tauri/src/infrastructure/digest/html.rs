use reqwest::Url;
use scraper::{Html, Selector};

use super::{FetchedItem, collapse_whitespace, fetch_text, normalize_date};
use crate::domain::DigestSource;

const DEFAULT_ITEM_SELECTOR: &str = "article[data-listing-row]";
const DEFAULT_LINK_SELECTOR: &str = "a[href]";
const DEFAULT_TIME_SELECTOR: &str = "time";

fn option<'a>(source: &'a DigestSource, key: &str, fallback: &'a str) -> &'a str {
    source
        .options
        .get(key)
        .and_then(|value| value.as_str())
        .unwrap_or(fallback)
}

/// 解析列表页里的文章卡片：标题、链接、日期。
pub(crate) fn parse_list(
    html: &str,
    base_url: &str,
    item_selector: &str,
    link_selector: &str,
    time_selector: &str,
) -> Result<Vec<FetchedItem>, String> {
    let document = Html::parse_document(html);
    let item_selector =
        Selector::parse(item_selector).map_err(|_| "文章卡片选择器无效".to_owned())?;
    let link_selector = Selector::parse(link_selector).map_err(|_| "链接选择器无效".to_owned())?;
    let time_selector = Selector::parse(time_selector).map_err(|_| "时间选择器无效".to_owned())?;
    let base = Url::parse(base_url).map_err(|error| format!("列表页地址无效：{error}"))?;

    let mut items = Vec::new();
    for card in document.select(&item_selector) {
        let Some(link) = card.select(&link_selector).next() else {
            continue;
        };
        let title = collapse_whitespace(&link.text().collect::<Vec<_>>().join(" "));
        let Some(href) = link.value().attr("href") else {
            continue;
        };
        if title.is_empty() || href.trim().is_empty() {
            continue;
        }
        let url = base
            .join(href.trim())
            .map(|url| url.to_string())
            .unwrap_or_else(|_| href.trim().to_owned());
        let date_text = card
            .select(&time_selector)
            .next()
            .map(|node| collapse_whitespace(&node.text().collect::<Vec<_>>().join(" ")))
            .unwrap_or_default();
        items.push(FetchedItem {
            title,
            url,
            summary: None,
            published_at: normalize_date(&date_text, Some("%b %d, %Y")),
            heat: None,
        });
    }
    Ok(items)
}

pub(super) async fn fetch(
    client: &reqwest::Client,
    source: &DigestSource,
) -> Result<Vec<FetchedItem>, String> {
    let html = fetch_text(
        client,
        &source.url,
        Some("text/html, application/xhtml+xml, */*"),
    )
    .await?;
    let items = parse_list(
        &html,
        &source.url,
        option(source, "itemSelector", DEFAULT_ITEM_SELECTOR),
        option(source, "linkSelector", DEFAULT_LINK_SELECTOR),
        option(source, "timeSelector", DEFAULT_TIME_SELECTOR),
    )?;
    if items.is_empty() {
        return Err("列表页没有解析出文章，页面结构可能已变化".to_owned());
    }
    Ok(items)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_anthropic_style_cards() {
        let html = r#"<html><body>
          <article data-listing-row="article-1"><header><time>Apr 23, 2026</time></header>
            <h3><a href="/research/april-23-postmortem">An update on recent Claude Code quality reports</a></h3>
          </article>
          <article data-listing-row="article-2"><header><time>Oct 13, 2026</time></header>
            <h3><a href="/research/redesigning-source-control">Redesigning source control at Anthropic</a></h3>
          </article>
        </body></html>"#;
        let items = parse_list(
            html,
            "https://www.anthropic.com/engineering",
            DEFAULT_ITEM_SELECTOR,
            DEFAULT_LINK_SELECTOR,
            DEFAULT_TIME_SELECTOR,
        )
        .expect("parse");
        assert_eq!(items.len(), 2);
        assert_eq!(
            items[0].url,
            "https://www.anthropic.com/research/april-23-postmortem"
        );
        assert_eq!(
            items[0].title,
            "An update on recent Claude Code quality reports"
        );
        assert!(items[0].published_at.is_some());
    }
}
