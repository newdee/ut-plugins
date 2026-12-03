//! The feeds: which the settings name, what one fetch of a feed gives (RSS 0.9x/1.0/2.0, Atom,
//! JSON Feed, read by feed-rs), and how the articles kept are brought up to date with it.

use std::collections::{BTreeMap, BTreeSet};

use anyhow::Result;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use ut_plugin_kit::http::Marks;
use ut_plugin_kit::text::plain_breaks;

/// The most characters of an article's text kept.
const TEXT_MOST: usize = 20_000;
/// The most bytes of an article's HTML kept (the feeds' file is written whole each round).
pub const HTML_MOST: usize = 128 * 1024;
/// The width html2text writes lines to: UnifyTerm wraps them, so a paragraph stays one line.
const WIDE: usize = 10_000;

/// A feed the settings name, or one the person added in the window.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Source {
    pub url: String,
    /// The name the settings (or the person adding it) give it, if one.
    #[serde(default)]
    pub name: Option<String>,
    /// Added in the window (kept in the plugin's folder, `added.json`), not in the settings: only
    /// such a feed is removed in the window.
    #[serde(skip)]
    pub added: bool,
}

/// The types a page's `<link rel="alternate">` gives a feed.
const FEED_TYPES: [&str; 4] = [
    "application/rss+xml",
    "application/atom+xml",
    "application/feed+json",
    "application/rdf+xml",
];
/// The most of a page looked through for its feeds' links (they stand in its head).
const PAGE_MOST: usize = 512 * 1024;

/// Whether `url` is a web address (http or https).
pub fn is_web(url: &str) -> bool {
    url::Url::parse(url).is_ok_and(|url| {
        matches!(url.scheme(), "http" | "https")
            && url.host_str().is_some_and(|host| !host.is_empty())
    })
}

/// The feeds a web page names (`<link rel="alternate" type="application/rss+xml" href="…">`, and
/// Atom, JSON Feed, RDF), their addresses made whole against the page's, each once, in the page's
/// order.
pub fn discover(page: &str, html: &[u8]) -> Vec<String> {
    let Ok(base) = url::Url::parse(page) else {
        return Vec::new();
    };
    let text = String::from_utf8_lossy(&html[..html.len().min(PAGE_MOST)]);
    // Lowered byte for byte (ASCII only), so its places are the text's.
    let lower = text.to_ascii_lowercase();
    let mut found: Vec<String> = Vec::new();
    let mut from = 0;
    while let Some(at) = lower[from..].find("<link") {
        let start = from + at + "<link".len();
        let Some(length) = lower[start..].find('>') else {
            break;
        };
        from = start + length;
        let attributes = attributes(&text[start..from]);
        let value = |name: &str| {
            attributes
                .iter()
                .find(|(key, _)| key == name)
                .map(|(_, value)| value.as_str())
        };
        let alternate = value("rel").is_some_and(|rel| {
            rel.split_ascii_whitespace()
                .any(|word| word.eq_ignore_ascii_case("alternate"))
        });
        let feed = value("type").is_some_and(|kind| {
            let kind = kind.trim().to_ascii_lowercase();
            FEED_TYPES.iter().any(|known| kind.starts_with(known))
        });
        let Some(href) = value("href").map(|href| href.trim().replace("&amp;", "&")) else {
            continue;
        };
        if !(alternate && feed) || href.is_empty() {
            continue;
        }
        if let Ok(url) = base.join(&href)
            && matches!(url.scheme(), "http" | "https")
        {
            let url = url.to_string();
            if !found.contains(&url) {
                found.push(url);
            }
        }
    }
    found
}

/// A tag's attributes (`name="value"`, `name='value'`, `name=value`, `name`), names lowered.
fn attributes(tag: &str) -> Vec<(String, String)> {
    let mut found = Vec::new();
    let mut chars = tag.chars().peekable();
    loop {
        while chars.next_if(|c| c.is_whitespace() || *c == '/').is_some() {}
        let mut name = String::new();
        while let Some(c) = chars.next_if(|c| !c.is_whitespace() && *c != '=' && *c != '/') {
            name.push(c.to_ascii_lowercase());
        }
        if name.is_empty() {
            break;
        }
        while chars.next_if(|c| c.is_whitespace()).is_some() {}
        let mut value = String::new();
        if chars.next_if_eq(&'=').is_some() {
            while chars.next_if(|c| c.is_whitespace()).is_some() {}
            match chars.next_if(|c| *c == '"' || *c == '\'') {
                Some(quote) => {
                    for c in chars.by_ref() {
                        if c == quote {
                            break;
                        }
                        value.push(c);
                    }
                }
                None => {
                    while let Some(c) = chars.next_if(|c| !c.is_whitespace()) {
                        value.push(c);
                    }
                }
            }
        }
        found.push((name, value));
    }
    found
}

/// The feeds in the setting `feeds` (addresses, or `{url, name}`), each once; and what in it
/// could not be read.
pub fn sources(setting: Option<&Value>) -> (Vec<Source>, Vec<String>) {
    let mut found: Vec<Source> = Vec::new();
    let mut problems = Vec::new();
    let rows = match setting {
        None | Some(Value::Null) => return (found, problems),
        Some(Value::Array(rows)) => rows.clone(),
        Some(Value::String(one)) => vec![Value::String(one.clone())],
        Some(other) => {
            problems.push(format!("feeds is not a list: {other}"));
            return (found, problems);
        }
    };
    for row in rows {
        let (url, name) = match &row {
            Value::String(url) => (url.trim().to_owned(), None),
            Value::Object(fields) => (
                fields
                    .get("url")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .trim()
                    .to_owned(),
                fields
                    .get("name")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|name| !name.is_empty())
                    .map(str::to_owned),
            ),
            other => {
                problems.push(format!(
                    "a feed is neither an address nor {{url, name}}: {other}"
                ));
                continue;
            }
        };
        let lower = url.to_ascii_lowercase();
        if !(lower.starts_with("https://") || lower.starts_with("http://")) {
            problems.push(format!("not a web address (http or https): {url:?}"));
            continue;
        }
        if found.iter().all(|source| source.url != url) {
            found.push(Source {
                url,
                name,
                added: false,
            });
        }
    }
    (found, problems)
}

/// An article, as the plugin keeps it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Article {
    /// The plugin's own id: the feed's address and the entry's id, together.
    pub id: String,
    pub feed: String,
    pub title: String,
    pub link: Option<String>,
    /// Published (or updated, or first seen), in milliseconds.
    pub time: i64,
    pub author: String,
    /// Plain text, made from the article's HTML (for agents, and UnifyTerm before 0.24).
    pub text: String,
    /// The article's HTML as the feed gave it, at most [`HTML_MOST`] bytes (none: the feed gave
    /// text, too long a page, or kept before 0.24's plugin).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub html: Option<String>,
}

/// A feed as kept: its title, the server's marks, its articles newest first.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Kept {
    pub title: String,
    #[serde(default)]
    pub marks: Marks,
    #[serde(default)]
    pub articles: Vec<Article>,
    /// When it was read last, well (new or unchanged), in milliseconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub read: Option<i64>,
}

/// Every feed kept, by address (the file `feeds.json`).
pub type Feeds = BTreeMap<String, Kept>;

/// What the person did to articles (the file `marks.json`), apart from the articles themselves so
/// that marking one read writes a small file.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Read {
    #[serde(default)]
    pub read: BTreeSet<String>,
    #[serde(default)]
    pub starred: BTreeSet<String>,
}

/// The id of the entry `entry` of the feed at `url`: FNV-1a, 64 bits, as hex.
pub fn id_of(url: &str, entry: &str) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in url.bytes().chain([0x1f]).chain(entry.bytes()) {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{hash:016x}")
}

/// Text from what a feed gives as text or HTML.
fn plain(content: &str, html: bool) -> String {
    let text = if html {
        html2text::config::plain()
            .string_from_read(content.as_bytes(), WIDE)
            .unwrap_or_else(|_| content.to_owned())
    } else {
        content.to_owned()
    };
    let text = plain_breaks(text.trim());
    let mut kept: String = text.chars().take(TEXT_MOST).collect();
    if kept.len() < text.len() {
        kept.push('…');
    }
    kept
}

fn is_html(mime: &str) -> bool {
    mime.contains("html") || mime.contains("xml")
}

/// The feed's title and its articles, from what the server gave; `now` for an entry with no time.
/// Not a feed: the parser's reason (the caller says, in its words, that it is no feed).
pub fn parse(url: &str, body: &[u8], now: i64) -> Result<(String, Vec<Article>)> {
    let feed = feed_rs::parser::parse(body)?;
    let title = feed
        .title
        .map(|title| plain(&title.content, is_html(title.content_type.as_ref())))
        .unwrap_or_default();
    let articles = feed
        .entries
        .into_iter()
        .map(|entry| {
            let link = entry
                .links
                .iter()
                .find(|link| link.rel.as_deref().is_none_or(|rel| rel == "alternate"))
                .or_else(|| entry.links.first())
                .map(|link| link.href.clone());
            // The body, and whether it is HTML: the content, else the summary.
            let body = match (&entry.content, &entry.summary) {
                (Some(content), _) if content.body.is_some() => Some((
                    content.body.clone().unwrap_or_default(),
                    is_html(content.content_type.as_ref()),
                )),
                (_, Some(summary)) => Some((
                    summary.content.clone(),
                    is_html(summary.content_type.as_ref()),
                )),
                _ => None,
            };
            let text = body
                .as_ref()
                .map(|(body, html)| plain(body, *html))
                .unwrap_or_default();
            // Kept as it came, for UnifyTerm 0.24 to show (it keeps only what is safe); too long
            // a page is shown as its text.
            let html = body
                .filter(|(body, html)| *html && !body.trim().is_empty() && body.len() <= HTML_MOST)
                .map(|(body, _)| body);
            Article {
                id: id_of(url, &entry.id),
                feed: url.to_owned(),
                title: entry
                    .title
                    .map(|title| plain(&title.content, is_html(title.content_type.as_ref())))
                    .unwrap_or_default(),
                link,
                time: entry
                    .published
                    .or(entry.updated)
                    .map_or(now, |time| time.timestamp().as_millisecond()),
                author: entry
                    .authors
                    .iter()
                    .filter_map(|person| person.name.as_deref())
                    .map(str::trim)
                    .filter(|name| !name.is_empty())
                    .collect::<Vec<_>>()
                    .join(", "),
                text,
                html,
            }
        })
        .collect();
    Ok((title, articles))
}

/// Brings `kept` up to date with a fetch: new articles added, those seen before given their new
/// title and text (their time kept), the newest `most` kept. The ids of the articles new and kept.
pub fn merge(kept: &mut Kept, title: String, fresh: Vec<Article>, most: usize) -> Vec<String> {
    if !title.is_empty() {
        kept.title = title;
    }
    let mut new = Vec::new();
    for article in fresh {
        if let Some(old) = kept.articles.iter_mut().find(|old| old.id == article.id) {
            let time = old.time;
            *old = Article { time, ..article };
        } else {
            new.push(article.id.clone());
            kept.articles.push(article);
        }
    }
    kept.articles
        .sort_by(|a, b| b.time.cmp(&a.time).then_with(|| a.id.cmp(&b.id)));
    kept.articles.truncate(most);
    new.retain(|id| kept.articles.iter().any(|article| &article.id == id));
    new
}

/// The host (and port) of an address: a feed's name when it has none of its own. Never a name
/// and key before an `@`: a feed's name is shown, and read by agents.
pub fn host(url: &str) -> String {
    let authority = url
        .split("://")
        .nth(1)
        .unwrap_or(url)
        .split(['/', '?', '#'])
        .next()
        .unwrap_or_default();
    authority.rsplit('@').next().unwrap_or_default().to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const RSS: &str = r#"<?xml version="1.0"?><rss version="2.0"><channel><title>Blog &amp; more</title>
        <item><title>First</title><link>https://e.com/1</link><guid>g1</guid>
          <pubDate>Mon, 30 Nov 2026 08:00:00 GMT</pubDate>
          <description>&lt;p&gt;Hello &lt;b&gt;there&lt;/b&gt;&lt;/p&gt;&lt;script&gt;x()&lt;/script&gt;</description></item>
        <item><title>No date</title><guid>g2</guid></item>
        </channel></rss>"#;

    #[test]
    fn the_settings_name_feeds_and_say_what_is_wrong() {
        let (found, problems) = sources(Some(&json!([
            "https://a.com/feed", {"url": " https://b.com/rss ", "name": "B"},
            "https://a.com/feed", "file:///etc/passwd", 5, {"url": "ftp://x"}
        ])));
        assert_eq!(
            found,
            [
                Source {
                    url: "https://a.com/feed".into(),
                    name: None,
                    added: false
                },
                Source {
                    url: "https://b.com/rss".into(),
                    name: Some("B".into()),
                    added: false
                }
            ],
            "each once, trimmed"
        );
        assert_eq!(problems.len(), 3, "{problems:?}");
        assert_eq!(sources(None).0, []);
        assert_eq!(
            sources(Some(&json!("https://one.com"))).0.len(),
            1,
            "one address alone"
        );
        assert_eq!(sources(Some(&json!({"url": "x"}))).1.len(), 1);
    }

    #[test]
    fn a_page_names_its_feeds() {
        let page = br#"<html><head>
            <LINK rel="stylesheet" href="/a.css">
            <link rel="alternate" type="application/atom+xml" title="Me" href="/atom.xml">
            <link type='application/rss+xml; charset=utf-8' REL='Alternate home' href='feed.xml?a=1&amp;b=2'>
            <link rel=alternate type=application/feed+json href=//cdn.e.com/feed.json />
            <link rel="alternate" type="text/html" href="/zh/">
            <link rel="alternate" type="application/atom+xml" href="/atom.xml">
            <link rel="alternate" type="application/rss+xml" href="javascript:x()">
            <link rel="alternate" type="application/rss+xml">
            </head><body><a href="/rss">not a link tag</a></body></html>"#;
        assert_eq!(
            discover("https://e.com/blog/post", page),
            [
                "https://e.com/atom.xml",
                "https://e.com/blog/feed.xml?a=1&b=2",
                "https://cdn.e.com/feed.json"
            ],
            "made whole against the page; each once; not a page, a script, or no href"
        );
        assert_eq!(discover("not an address", page), Vec::<String>::new());
        assert_eq!(
            discover("https://e.com/", b"<link rel=\"alternate\""),
            Vec::<String>::new(),
            "cut off"
        );
        assert!(is_web("https://example.org/atom.xml") && is_web("http://127.0.0.1:8/x"));
        assert!(!is_web("ftp://x") && !is_web("https://") && !is_web("example.org") && !is_web(""));
    }

    #[test]
    fn a_feed_becomes_articles_of_plain_text() {
        let (title, articles) = parse("https://e.com/feed", RSS.as_bytes(), 42).expect("a feed");
        assert_eq!(title, "Blog & more");
        assert_eq!(articles.len(), 2);
        assert_eq!(
            articles[0].text, "Hello **there**",
            "HTML made text, the script left out"
        );
        assert_eq!(articles[0].link.as_deref(), Some("https://e.com/1"));
        assert!(
            articles[0]
                .html
                .as_deref()
                .is_some_and(|html| html.contains("<b>there</b>")),
            "its HTML kept as it came (UnifyTerm 0.24 keeps what is safe): {:?}",
            articles[0].html
        );
        assert_eq!(articles[0].time, 1_796_025_600_000);
        assert_eq!(articles[1].time, 42, "no date: first seen");
        assert_eq!(articles[0].id, id_of("https://e.com/feed", "g1"));
        assert_ne!(
            id_of("https://e.com/feed", "g1"),
            id_of("https://f.com/feed", "g1"),
            "per feed"
        );
        assert!(parse("https://e.com/feed", b"<html>not a feed", 0).is_err());

        // Too long a page: its text only; a body given as text: no HTML.
        let long = format!("<p>{}</p>", "word ".repeat(HTML_MOST / 4));
        let feed = format!(
            r#"<?xml version="1.0"?><rss version="2.0"><channel><title>T</title>
            <item><guid>long</guid><description><![CDATA[{long}]]></description></item>
            </channel></rss>"#
        );
        let (_, articles) = parse("https://e.com/feed", feed.as_bytes(), 1).expect("a feed");
        assert_eq!(articles[0].html, None, "over {HTML_MOST} bytes");
        assert!(articles[0].text.starts_with("word word"));
        let atom = r#"<?xml version="1.0"?><feed xmlns="http://www.w3.org/2005/Atom"><title>T</title>
            <entry><id>t</id><title>x</title><content type="text">plain &lt;b&gt;not bold&lt;/b&gt;</content></entry></feed>"#;
        let (_, articles) = parse("https://e.com/feed", atom.as_bytes(), 1).expect("a feed");
        assert_eq!(articles[0].html, None, "given as text: shown as text");
    }

    #[test]
    fn merging_adds_the_new_keeps_the_newest_and_keeps_first_times() {
        let article = |id: &str, time: i64, title: &str| Article {
            id: id.into(),
            feed: "f".into(),
            title: title.into(),
            link: None,
            time,
            author: String::new(),
            text: String::new(),
            html: None,
        };
        let mut kept = Kept::default();
        let new = merge(
            &mut kept,
            "T".into(),
            vec![article("a", 1, "A"), article("b", 2, "B")],
            2,
        );
        assert_eq!(new, ["a", "b"]);
        let new = merge(
            &mut kept,
            String::new(),
            vec![article("a", 9, "A2"), article("c", 3, "C")],
            2,
        );
        assert_eq!(new, ["c"]);
        assert_eq!(kept.title, "T", "an empty title keeps the old");
        let ids: Vec<&str> = kept.articles.iter().map(|a| a.id.as_str()).collect();
        assert_eq!(ids, ["c", "b"], "the newest two; a kept its first time, 1");
        let new = merge(&mut kept, String::new(), vec![article("old", 0, "O")], 2);
        assert!(new.is_empty(), "an article older than all kept is not new");
    }

    #[test]
    fn a_host_names_a_feed() {
        assert_eq!(
            host("https://blog.rust-lang.org/feed.xml"),
            "blog.rust-lang.org"
        );
        assert_eq!(host("http://e.com?x=1"), "e.com");
        assert_eq!(
            host("https://me:s3cret@e.com:8443/feed?token=x"),
            "e.com:8443",
            "no name and key, no path, no query"
        );
        assert_eq!(host("https://a@b@e.com/f"), "e.com");
    }
}
