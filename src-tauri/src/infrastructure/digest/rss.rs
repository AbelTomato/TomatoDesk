use quick_xml::Reader;
use quick_xml::XmlVersion;
use quick_xml::escape::unescape;
use quick_xml::events::Event;

use super::{
    FetchedItem, clean_text, collapse_whitespace, fetch_text, normalize_date, truncate_chars,
};
use crate::domain::DigestSource;

const SUMMARY_MAX_CHARS: usize = 300;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Field {
    Title,
    Link,
    Description,
    Summary,
    Content,
    Date,
    Id,
}

fn field_for(name: &str) -> Option<Field> {
    match name {
        "title" => Some(Field::Title),
        "link" => Some(Field::Link),
        "description" => Some(Field::Description),
        "summary" => Some(Field::Summary),
        "content" | "encoded" => Some(Field::Content),
        "pubdate" | "published" | "updated" | "date" => Some(Field::Date),
        "id" | "guid" => Some(Field::Id),
        _ => None,
    }
}

#[derive(Debug, Default)]
struct Pending {
    title: String,
    link: String,
    description: String,
    summary: String,
    content: String,
    date: String,
    id: String,
}

impl Pending {
    fn push(&mut self, field: Field, text: &str) {
        if text.is_empty() {
            return;
        }
        match field {
            Field::Title => self.title.push_str(text),
            Field::Link => self.link.push_str(text),
            Field::Description => self.description.push_str(text),
            Field::Summary => self.summary.push_str(text),
            Field::Content => self.content.push_str(text),
            Field::Date => {
                if self.date.is_empty() {
                    self.date.push_str(text);
                }
            }
            Field::Id => self.id.push_str(text),
        }
    }

    fn finish(self) -> Option<FetchedItem> {
        let title = collapse_whitespace(&clean_text(&unescape(&self.title).ok()?));
        if title.is_empty() {
            return None;
        }
        let link = collapse_whitespace(&self.link);
        let id = collapse_whitespace(&self.id);
        let url = if !link.is_empty() {
            link
        } else if id.starts_with("http://") || id.starts_with("https://") {
            id
        } else {
            return None;
        };
        let raw_summary = [self.description, self.summary, self.content]
            .into_iter()
            .find(|value| !value.trim().is_empty())
            .unwrap_or_default();
        let summary = unescape(&raw_summary)
            .ok()
            .map(|value| truncate_chars(&clean_text(&value), SUMMARY_MAX_CHARS))
            .filter(|value| !value.is_empty());
        Some(FetchedItem {
            title,
            url,
            summary,
            published_at: normalize_date(&self.date, None),
            heat: None,
        })
    }
}

/// 解析 RSS 2.0 / Atom。CDATA 与实体引用都会还原成纯文本。
pub(crate) fn parse_feed(xml: &str) -> Result<Vec<FetchedItem>, String> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(true);
    let mut items = Vec::new();
    let mut current: Option<Pending> = None;
    let mut field: Option<(Field, String)> = None;

    loop {
        match reader.read_event() {
            Ok(Event::Start(element)) => {
                let name = element.local_name().as_ref().to_ascii_lowercase();
                if name == "item" || name == "entry" {
                    current = Some(Pending::default());
                    field = None;
                } else if let Some(item) = current.as_mut() {
                    if name == "link"
                        && let Ok(Some(href)) = element.try_get_attribute("href")
                        && let Ok(value) = href.normalized_value(XmlVersion::Implicit1_0)
                    {
                        item.push(Field::Link, value.trim());
                    }
                    if let Some(kind) = field_for(&name) {
                        field = Some((kind, name));
                    }
                }
            }
            Ok(Event::Empty(element)) => {
                let name = element.local_name().as_ref().to_ascii_lowercase();
                if let Some(item) = current.as_mut()
                    && name == "link"
                    && let Ok(Some(href)) = element.try_get_attribute("href")
                    && let Ok(value) = href.normalized_value(XmlVersion::Implicit1_0)
                {
                    item.push(Field::Link, value.trim());
                }
            }
            Ok(Event::Text(text)) => {
                if let (Some(item), Some((kind, _))) = (current.as_mut(), field.as_ref()) {
                    item.push(*kind, &text.into_inner());
                }
            }
            Ok(Event::CData(text)) => {
                if let (Some(item), Some((kind, _))) = (current.as_mut(), field.as_ref()) {
                    // CData 已是未转义原文；先转义，统一留到 finish 时再还原，
                    // 否则原文里的裸 `&` 会被当成实体引用而解析失败。
                    let raw = text.into_inner();
                    item.push(*kind, &quick_xml::escape::escape(raw.as_ref()));
                }
            }
            Ok(Event::GeneralRef(reference)) => {
                if let (Some(item), Some((kind, _))) = (current.as_mut(), field.as_ref()) {
                    item.push(*kind, &format!("&{};", reference.into_inner()));
                }
            }
            Ok(Event::End(element)) => {
                let name = element.local_name().as_ref().to_ascii_lowercase();
                if name == "item" || name == "entry" {
                    if let Some(item) = current.take().and_then(Pending::finish) {
                        items.push(item);
                    }
                    field = None;
                } else if field
                    .as_ref()
                    .is_some_and(|(_, open)| open.as_str() == name)
                {
                    field = None;
                }
            }
            Ok(Event::Eof) => break,
            Err(error) => return Err(format!("RSS 解析失败：{error}")),
            _ => {}
        }
    }
    Ok(items)
}

pub(super) async fn fetch(
    client: &reqwest::Client,
    source: &DigestSource,
) -> Result<Vec<FetchedItem>, String> {
    let text = fetch_text(
        client,
        &source.url,
        Some("application/rss+xml, application/atom+xml, application/xml, text/xml, */*"),
    )
    .await?;
    let mut items = parse_feed(&text)?;
    if let Some(filter) = source
        .options
        .get("filter")
        .and_then(|value| value.as_str())
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        let needle = filter.to_lowercase();
        items.retain(|item| {
            item.title.to_lowercase().contains(&needle) || item.url.to_lowercase().contains(&needle)
        });
    }
    Ok(items)
}

#[cfg(test)]
mod tests {
    use super::*;

    const RSS: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<rss version="2.0"><channel><title>测试</title>
<item>
  <title><![CDATA[国务院关于测试的通知]]></title>
  <link>https://www.gov.cn/a.htm</link>
  <description><![CDATA[<p>这是 <b>摘要</b> &amp; 更多</p>]]></description>
  <pubDate>Tue, 15 Dec 2026 19:11:16 GMT</pubDate>
</item>
<item><title>第二条</title><link>https://example.com/b</link></item>
</channel></rss>"#;

    const ATOM: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<feed xmlns="http://www.w3.org/2005/Atom">
<entry>
  <title>Atom 条目</title>
  <link rel="alternate" href="https://example.com/atom/1"/>
  <summary>原子摘要</summary>
  <published>2026-12-16T08:00:00Z</published>
</entry>
</feed>"#;

    #[test]
    fn parses_rss_items_with_cdata_and_entities() {
        let items = parse_feed(RSS).expect("rss");
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].title, "国务院关于测试的通知");
        assert_eq!(items[0].url, "https://www.gov.cn/a.htm");
        assert_eq!(items[0].summary.as_deref(), Some("这是 摘要 & 更多"));
        assert_eq!(
            items[0].published_at.as_deref(),
            Some("2026-12-15T19:11:16Z")
        );
        assert_eq!(items[1].title, "第二条");
    }

    #[test]
    fn parses_atom_entries() {
        let items = parse_feed(ATOM).expect("atom");
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].title, "Atom 条目");
        assert_eq!(items[0].url, "https://example.com/atom/1");
        assert_eq!(items[0].summary.as_deref(), Some("原子摘要"));
        assert_eq!(
            items[0].published_at.as_deref(),
            Some("2026-12-16T08:00:00Z")
        );
    }
}
