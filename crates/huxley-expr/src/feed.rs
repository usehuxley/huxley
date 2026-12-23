//! Feeds: RSS 2.0, RSS 1.0 (RDF), RSS 0.9x, Atom and JSON Feed, read into
//! one normalized shape. Used by the `feed.read` step and the `parse_feed`
//! filter.
//!
//! Parsing is by `feed-rs` over quick-xml, which expands only XML's
//! predefined entities and character references: a DTD's entities (an
//! external one, or a "billion laughs" chain) are left as text, never
//! fetched or expanded. Input is capped at [`MAX_BYTES`].

use std::fmt::Write as _;

use feed_rs::model::{Entry, Feed, FeedType, Link, Person, Text};
use serde_json::{Map, Value as Json, json};
use sha2::{Digest as _, Sha256};

/// Largest feed parsed (the `feed.read` step's own limit is the egress
/// response limit, which is smaller by default).
pub const MAX_BYTES: usize = 8 * 1024 * 1024;

/// A time as RFC 3339 in UTC, or `null` (feed-rs's `jiff` type isn't
/// re-exported, so this takes it by its methods).
macro_rules! time {
    ($at:expr) => {
        $at.as_ref()
            .map_or(Json::Null, |t| Json::String(t.timestamp().to_string()))
    };
}

/// Parses a feed. `base` resolves relative links (the feed's own URL).
///
/// The result is `{ feed, items }`: `feed` has `type` (`rss2`, `rss1`,
/// `rss0`, `atom` or `json`), `id`, `title`, `link`, `description`,
/// `language`, `published`, `updated`, `authors`, `categories` and
/// `image`; each item has `id`, `title`, `link`, `published`, `updated`,
/// `summary`, `content`, `authors` (`{name, email, uri}`), `categories`
/// (their terms) and `enclosures` (`{url, type, length}`). Times are RFC
/// 3339 in UTC, or `null`. An item without an id gets a stable one (a hash
/// of its link and title).
///
/// # Errors
/// A message when the input is too large or isn't a feed.
pub fn parse(bytes: &[u8], base: Option<&str>) -> Result<Json, String> {
    if bytes.len() > MAX_BYTES {
        return Err(format!("the feed is larger than {MAX_BYTES} bytes"));
    }
    let parser = feed_rs::parser::Builder::new()
        .base_uri(base)
        .id_generator(stable_id)
        .build();
    let feed = parser
        .parse(bytes)
        .map_err(|e| format!("it isn't an RSS, Atom or JSON feed: {e}"))?;
    Ok(normalize(&feed))
}

/// An id for an item (or feed) that has none: the same on every read.
#[allow(clippy::ref_option, reason = "feed-rs's id generator signature")]
fn stable_id(links: &[Link], title: &Option<Text>, uri: Option<&str>) -> String {
    let mut hash = Sha256::new();
    match links.first() {
        Some(link) => hash.update(link.href.as_bytes()),
        None => hash.update(uri.unwrap_or_default().as_bytes()),
    }
    hash.update([0]);
    if let Some(title) = title {
        hash.update(title.content.as_bytes());
    }
    let digest = hash.finalize();
    digest[..16].iter().fold(String::new(), |mut hex, b| {
        let _ = write!(hex, "{b:02x}");
        hex
    })
}

fn normalize(feed: &Feed) -> Json {
    let kind = match feed.feed_type {
        FeedType::Atom => "atom",
        FeedType::JSON => "json",
        FeedType::RSS0 => "rss0",
        FeedType::RSS1 => "rss1",
        FeedType::RSS2 => "rss2",
    };
    let image = feed
        .logo
        .as_ref()
        .or(feed.icon.as_ref())
        .map(|i| i.uri.clone())
        .filter(|u| !u.is_empty());
    json!({
        "feed": {
            "type": kind,
            "id": feed.id,
            "title": text(feed.title.as_ref()),
            "link": link(&feed.links),
            "description": text(feed.description.as_ref()),
            "language": feed.language,
            "published": time!(feed.published),
            "updated": time!(feed.updated),
            "authors": people(&feed.authors),
            "categories": feed.categories.iter().map(|c| c.term.clone()).collect::<Vec<_>>(),
            "image": image,
        },
        "items": feed.entries.iter().map(item).collect::<Vec<_>>(),
    })
}

fn item(entry: &Entry) -> Json {
    let content = entry
        .content
        .as_ref()
        .and_then(|c| c.body.clone())
        .filter(|b| !b.trim().is_empty());
    json!({
        "id": entry.id,
        "title": text(entry.title.as_ref()),
        "link": link(&entry.links),
        "published": time!(entry.published),
        "updated": time!(entry.updated),
        "summary": text(entry.summary.as_ref()),
        "content": content,
        "authors": people(&entry.authors),
        "categories": entry.categories.iter().map(|c| c.term.clone()).collect::<Vec<_>>(),
        "enclosures": enclosures(entry),
    })
}

fn text(text: Option<&Text>) -> Json {
    match text {
        Some(t) if !t.content.trim().is_empty() => Json::String(t.content.trim().to_owned()),
        _ => Json::Null,
    }
}

/// The page a feed or item points to: its `alternate` link, else its first
/// that isn't a `self`, `enclosure` or similar.
fn link(links: &[Link]) -> Json {
    let page = links
        .iter()
        .find(|l| l.rel.as_deref() == Some("alternate"))
        .or_else(|| links.iter().find(|l| l.rel.is_none()))
        .or_else(|| {
            links.iter().find(|l| {
                !matches!(
                    l.rel.as_deref(),
                    Some("self" | "enclosure" | "hub" | "next" | "previous" | "first" | "last")
                )
            })
        });
    page.map_or(Json::Null, |l| Json::String(l.href.clone()))
}

fn people(people: &[Person]) -> Json {
    people
        .iter()
        .map(|p| {
            json!({
                "name": p.name.as_deref().map(str::trim).filter(|n| !n.is_empty()),
                "email": p.email,
                "uri": p.uri,
            })
        })
        .collect()
}

/// Attached files: RSS `<enclosure>`s and `MediaRSS` content, and Atom
/// `rel="enclosure"` links. One per URL.
fn enclosures(entry: &Entry) -> Json {
    let mut out: Vec<Json> = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    let mut add = |url: String, kind: Option<String>, length: Option<u64>| {
        if seen.insert(url.clone()) {
            let mut e = Map::new();
            e.insert("url".into(), Json::String(url));
            e.insert("type".into(), kind.map_or(Json::Null, Json::String));
            e.insert("length".into(), length.map_or(Json::Null, Json::from));
            out.push(Json::Object(e));
        }
    };
    for link in &entry.links {
        if link.rel.as_deref() == Some("enclosure") {
            add(link.href.clone(), link.media_type.clone(), link.length);
        }
    }
    for media in &entry.media {
        for content in &media.content {
            if let Some(url) = &content.url {
                add(
                    url.to_string(),
                    content.content_type.as_ref().map(ToString::to_string),
                    content.size,
                );
            }
        }
    }
    Json::Array(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const RSS2: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<rss version="2.0" xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:content="http://purl.org/rss/1.0/modules/content/">
  <channel>
    <title>Vendor Advisories</title>
    <link>https://vendor.example.com/</link>
    <description>Security advisories</description>
    <language>en-us</language>
    <lastBuildDate>Tue, 22 Dec 2026 09:30:00 GMT</lastBuildDate>
    <item>
      <title>Critical patch for Widget Server</title>
      <link>https://vendor.example.com/advisories/42</link>
      <guid isPermaLink="false">adv-42</guid>
      <pubDate>Tue, 22 Dec 2026 09:00:00 +0000</pubDate>
      <description>Update &lt;b&gt;now&lt;/b&gt;.</description>
      <content:encoded><![CDATA[<p>Full details.</p>]]></content:encoded>
      <dc:creator>Security Team</dc:creator>
      <category>security</category>
      <category>widget</category>
      <enclosure url="https://vendor.example.com/advisories/42.pdf" length="1234" type="application/pdf"/>
    </item>
    <item>
      <title>Relative link</title>
      <link>/advisories/41</link>
      <pubDate>Mon, 21 Dec 2026 15:00:00 -0500</pubDate>
    </item>
  </channel>
</rss>"#;

    const ATOM: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<feed xmlns="http://www.w3.org/2005/Atom">
  <title>Status</title>
  <id>urn:uuid:60a76c80-d399-11d9-b93C-0003939e0af6</id>
  <updated>2026-12-22T10:00:00Z</updated>
  <link rel="self" href="https://status.example.com/feed.atom"/>
  <link rel="alternate" href="https://status.example.com/"/>
  <author><name>Ops</name><email>ops@example.com</email></author>
  <entry>
    <title type="html">Degraded &amp;lt;API&amp;gt;</title>
    <id>tag:status.example.com,2026:incident-7</id>
    <link rel="alternate" href="https://status.example.com/incidents/7"/>
    <link rel="enclosure" href="https://status.example.com/7.log" type="text/plain" length="99"/>
    <published>2026-12-22T09:00:00+01:00</published>
    <updated>2026-12-22T09:45:00Z</updated>
    <summary>Elevated errors.</summary>
    <content type="html">&lt;p&gt;We are investigating.&lt;/p&gt;</content>
    <category term="incident"/>
  </entry>
</feed>"#;

    const RDF: &str = r#"<?xml version="1.0"?>
<rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#" xmlns="http://purl.org/rss/1.0/" xmlns:dc="http://purl.org/dc/elements/1.1/">
  <channel rdf:about="https://news.example.org/">
    <title>News</title>
    <link>https://news.example.org/</link>
    <description>Daily news</description>
  </channel>
  <item rdf:about="https://news.example.org/1">
    <title>First</title>
    <link>https://news.example.org/1</link>
    <description>One.</description>
    <dc:date>2026-12-20T08:00:00Z</dc:date>
  </item>
</rdf:RDF>"#;

    #[test]
    fn rss2_is_normalized() {
        let out = parse(RSS2.as_bytes(), Some("https://vendor.example.com/feed.xml")).unwrap();
        let feed = &out["feed"];
        assert_eq!(feed["type"], "rss2");
        assert_eq!(feed["title"], "Vendor Advisories");
        assert_eq!(feed["link"], "https://vendor.example.com/");
        assert_eq!(feed["language"], "en-us");
        assert_eq!(feed["updated"], "2026-12-22T09:30:00Z");
        let item = &out["items"][0];
        assert_eq!(item["id"], "adv-42");
        assert_eq!(item["title"], "Critical patch for Widget Server");
        assert_eq!(item["link"], "https://vendor.example.com/advisories/42");
        assert_eq!(item["published"], "2026-12-22T09:00:00Z");
        assert_eq!(item["summary"], "Update <b>now</b>.");
        assert_eq!(item["content"], "<p>Full details.</p>");
        assert_eq!(item["authors"][0]["name"], "Security Team");
        assert_eq!(item["categories"], json!(["security", "widget"]));
        assert_eq!(
            item["enclosures"],
            json!([{ "url": "https://vendor.example.com/advisories/42.pdf",
                     "type": "application/pdf", "length": 1234 }])
        );
        // Relative links resolve against the feed's URL; times go to UTC.
        let second = &out["items"][1];
        assert_eq!(second["link"], "https://vendor.example.com/advisories/41");
        assert_eq!(second["published"], "2026-12-21T20:00:00Z");
        assert_eq!(second["content"], Json::Null);
    }

    #[test]
    fn items_without_ids_get_stable_ones() {
        let a = parse(RSS2.as_bytes(), None).unwrap();
        let b = parse(RSS2.as_bytes(), None).unwrap();
        let id = a["items"][1]["id"].as_str().unwrap();
        assert_eq!(id.len(), 32);
        assert_eq!(a["items"][1]["id"], b["items"][1]["id"]);
    }

    #[test]
    fn atom_is_normalized() {
        let out = parse(ATOM.as_bytes(), None).unwrap();
        assert_eq!(out["feed"]["type"], "atom");
        assert_eq!(out["feed"]["link"], "https://status.example.com/");
        assert_eq!(out["feed"]["authors"][0]["email"], "ops@example.com");
        let item = &out["items"][0];
        assert_eq!(item["id"], "tag:status.example.com,2026:incident-7");
        assert_eq!(item["title"], "Degraded <API>");
        assert_eq!(item["link"], "https://status.example.com/incidents/7");
        assert_eq!(item["published"], "2026-12-22T08:00:00Z");
        assert_eq!(item["updated"], "2026-12-22T09:45:00Z");
        assert_eq!(item["content"], "<p>We are investigating.</p>");
        assert_eq!(item["categories"], json!(["incident"]));
        assert_eq!(
            item["enclosures"][0]["url"],
            "https://status.example.com/7.log"
        );
        assert_eq!(item["enclosures"][0]["length"], 99);
    }

    #[test]
    fn rss1_rdf_is_normalized() {
        let out = parse(RDF.as_bytes(), None).unwrap();
        assert_eq!(out["feed"]["type"], "rss1");
        assert_eq!(out["feed"]["title"], "News");
        let item = &out["items"][0];
        assert_eq!(item["title"], "First");
        assert_eq!(item["link"], "https://news.example.org/1");
        assert_eq!(item["published"], "2026-12-20T08:00:00Z");
    }

    #[test]
    fn json_feed_is_normalized() {
        let text = r#"{ "version": "https://jsonfeed.org/version/1.1", "title": "J",
            "home_page_url": "https://j.example.com/",
            "items": [{ "id": "1", "url": "https://j.example.com/1", "title": "One",
                        "content_text": "Hi", "date_published": "2026-12-01T00:00:00Z" }] }"#;
        let out = parse(text.as_bytes(), None).unwrap();
        assert_eq!(out["feed"]["type"], "json");
        assert_eq!(out["items"][0]["id"], "1");
        assert_eq!(out["items"][0]["published"], "2026-12-01T00:00:00Z");
    }

    #[test]
    fn entities_from_a_dtd_are_never_expanded() {
        // An external entity (XXE) and an entity bomb: neither is read or
        // expanded; the references stay as text.
        let evil = r#"<?xml version="1.0"?>
<!DOCTYPE rss [
  <!ENTITY xxe SYSTEM "file:///etc/passwd">
  <!ENTITY a "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa">
  <!ENTITY b "&a;&a;&a;&a;&a;&a;&a;&a;&a;&a;&a;&a;&a;&a;&a;&a;">
  <!ENTITY c "&b;&b;&b;&b;&b;&b;&b;&b;&b;&b;&b;&b;&b;&b;&b;&b;">
]>
<rss version="2.0"><channel><title>&xxe;</title>
<item><title>&c;</title><guid>1</guid></item></channel></rss>"#;
        let out = parse(evil.as_bytes(), None).unwrap();
        let title = out["feed"]["title"].as_str().unwrap_or_default();
        assert!(!title.contains("root:"), "{title}");
        let item = out["items"][0]["title"].as_str().unwrap_or_default();
        assert!(item.len() < 100, "{item}");
    }

    #[test]
    fn what_isnt_a_feed_is_an_error() {
        assert!(parse(b"<html><body>Hi</body></html>", None).is_err());
        assert!(parse(b"just text", None).is_err());
        assert!(parse(b"<rss version=\"2.0\"><channel><title>x", None).is_err());
        let huge = vec![b' '; MAX_BYTES + 1];
        assert!(parse(&huge, None).unwrap_err().contains("larger"));
    }
}
