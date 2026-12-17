use super::{FetchedItem, collapse_whitespace, fetch_text, truncate_chars};
use crate::domain::DigestSource;

const SUMMARY_MAX_CHARS: usize = 300;
const CHANGELOG_URL: &str = "https://github.com/anthropics/claude-code/blob/main/CHANGELOG.md";

/// 解析 Claude Code 的 `CHANGELOG.md`：每个 `## 版本号` 段落成为一条更新。
pub(crate) fn parse_changelog(markdown: &str) -> Vec<FetchedItem> {
    let mut items = Vec::new();
    let mut version: Option<String> = None;
    let mut bullets: Vec<String> = Vec::new();

    let flush =
        |version: &Option<String>, bullets: &mut Vec<String>, items: &mut Vec<FetchedItem>| {
            let Some(version) = version.as_deref() else {
                return;
            };
            if bullets.is_empty() {
                return;
            }
            let summary = truncate_chars(
                &collapse_whitespace(&bullets.join(" · ")),
                SUMMARY_MAX_CHARS,
            );
            let anchor: String = version
                .chars()
                .filter(|character| character.is_ascii_alphanumeric())
                .collect::<String>()
                .to_ascii_lowercase();
            items.push(FetchedItem {
                title: format!("Claude Code {version}"),
                url: format!("{CHANGELOG_URL}#{anchor}"),
                summary: Some(summary),
                published_at: None,
                heat: None,
            });
            bullets.clear();
        };

    for line in markdown.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("## ") {
            flush(&version, &mut bullets, &mut items);
            version = Some(
                rest.trim()
                    .trim_start_matches('[')
                    .trim_end_matches(']')
                    .to_owned(),
            );
            continue;
        }
        if version.is_some() {
            let bullet = trimmed
                .strip_prefix("- ")
                .or_else(|| trimmed.strip_prefix("* "))
                .unwrap_or(trimmed);
            if !bullet.is_empty() {
                bullets.push(bullet.to_owned());
            }
        }
    }
    flush(&version, &mut bullets, &mut items);
    items
}

pub(super) async fn fetch(
    client: &reqwest::Client,
    source: &DigestSource,
) -> Result<Vec<FetchedItem>, String> {
    let text = fetch_text(client, &source.url, Some("text/plain, */*")).await?;
    Ok(parse_changelog(&text))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_version_sections() {
        let markdown = "# Changelog\n\n## 2.1.351\n\n- Bug fixes and reliability improvements\n\n## 2.1.350\n\n- Added something\n- Fixed another\n";
        let items = parse_changelog(markdown);
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].title, "Claude Code 2.1.351");
        assert_eq!(
            items[0].summary.as_deref(),
            Some("Bug fixes and reliability improvements")
        );
        assert!(items[0].url.ends_with("#21351"));
        assert_eq!(items[1].title, "Claude Code 2.1.350");
        assert_eq!(
            items[1].summary.as_deref(),
            Some("Added something · Fixed another")
        );
    }
}
