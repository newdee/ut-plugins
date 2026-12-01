//! UnifyTerm's RSS plugin: the articles of the feeds the settings name, as an inbox (unread
//! first, each article as text), a count of unread articles in the tab row, and a line at the
//! window's foot for new articles.
//!
//! It speaks UnifyTerm's plugin protocol 1 (`ut-plugin-kit`) and fetches each feed itself every
//! `poll_seconds`, asking only for what changed (ETag, Last-Modified), through the proxy UnifyTerm
//! gives. It sends nothing anywhere: every action is the person's own, kept in its folder.

mod feeds;
mod tools;
mod words;

use std::path::PathBuf;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use anyhow::{Context as _, Result, bail};
use serde_json::{Value, json};
use ut_plugin_kit::http::{Fetcher, Got};
use ut_plugin_kit::rpc::{self, ASKED_WITHIN, Hello, Peer, Refusal};
use ut_plugin_kit::text::one_line;

use crate::feeds::{Article, Feeds, Read, Source};
use crate::words::Words;

pub const VIEW: &str = "articles";
/// How long one feed's fetch may take in the background.
const FETCH_WITHIN: Duration = Duration::from_secs(20);
/// How long a feed's fetch may take while UnifyTerm waits (8 seconds, less the parsing).
const QUICK_WITHIN: Duration = Duration::from_secs(7);
/// The most bytes of a feed read.
const FEED_MOST: u64 = 8 * 1024 * 1024;
const USER_AGENT: &str = concat!(
    "unifyterm-rss/",
    env!("CARGO_PKG_VERSION"),
    " (+https://github.com/newdee/ut-plugins)"
);
const POLL_DEFAULT: u64 = 1800;
const KEEP_DEFAULT: u64 = 50;
const KEEP_MOST: u64 = 500;
/// More new articles than this in one round are told as one line.
const NOTIFY_MOST: usize = 5;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
    pub poll: Duration,
    /// The articles kept of each feed, newest first.
    pub keep: usize,
}

impl Settings {
    fn read(hello: &Hello) -> Self {
        Self {
            poll: Duration::from_secs(hello.number("poll_seconds", POLL_DEFAULT, 1, 7 * 86_400)),
            keep: usize::try_from(hello.number("keep", KEEP_DEFAULT, 1, KEEP_MOST)).unwrap_or(50),
        }
    }
}

/// The view's filters, after the three fixed ones: each feed's, by its place in the settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Filter {
    Unread,
    All,
    Starred,
    Feed(usize),
}

pub struct Rss {
    pub peer: Peer,
    pub words: &'static Words,
    pub sources: Vec<Source>,
    /// What in the setting `feeds` could not be read.
    problems: Vec<String>,
    pub settings: Settings,
    /// The feeds' names as filters, in the order of `sources`.
    names: Vec<String>,
    pub feeds: Mutex<Feeds>,
    pub read: Mutex<Read>,
    folder: Option<PathBuf>,
    fetcher: std::result::Result<Fetcher, String>,
    /// The same, for what is fetched while UnifyTerm waits (a tool's call).
    quick: std::result::Result<Fetcher, String>,
    wake: Mutex<Option<Sender<()>>>,
    /// When a run for tools last read the feeds itself.
    pub fetched_at: Mutex<Option<std::time::Instant>>,
}

/// What one feed's fetch gave: its title, articles and marks, or nothing new (304).
pub type Fetched = Result<Option<(String, Vec<Article>, ut_plugin_kit::http::Marks)>>;

impl Rss {
    fn greeted(hello: &Hello, peer: Peer) -> Self {
        let (sources, problems) = feeds::sources(hello.settings.get("feeds"));
        let folder = hello.data_dir.clone();
        let feeds: Feeds = folder
            .as_ref()
            .map(|dir| ut_plugin_kit::state::load(&dir.join("feeds.json")))
            .unwrap_or_default();
        let read: Read = folder
            .as_ref()
            .map(|dir| ut_plugin_kit::state::load(&dir.join("marks.json")))
            .unwrap_or_default();
        let names = names(&sources, &feeds);
        Self {
            peer,
            words: Words::of(hello.chinese()),
            sources,
            problems,
            settings: Settings::read(hello),
            names,
            feeds: Mutex::new(feeds),
            read: Mutex::new(read),
            folder,
            fetcher: Fetcher::new(FETCH_WITHIN, FEED_MOST, USER_AGENT, hello.proxy.as_deref())
                .map_err(|error| format!("{error:#}")),
            quick: Fetcher::new(QUICK_WITHIN, FEED_MOST, USER_AGENT, hello.proxy.as_deref())
                .map_err(|error| format!("{error:#}")),
            wake: Mutex::new(None),
            fetched_at: Mutex::new(None),
        }
    }

    pub fn feeds(&self) -> MutexGuard<'_, Feeds> {
        self.feeds.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn read(&self) -> MutexGuard<'_, Read> {
        self.read.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn manifest_of(&self) -> Value {
        let words = self.words;
        let mut filters: Vec<String> = words.filters.iter().map(|&word| word.to_owned()).collect();
        filters.extend(self.names.iter().cloned());
        json!({
            "protocol": rpc::PROTOCOL,
            "name": "rss",
            "title": words.title,
            "version": env!("CARGO_PKG_VERSION"),
            "icon": "R",
            "accent": "yellow",
            "views": [
                {"id": VIEW, "kind": "inbox", "title": words.view, "filters": filters, "keys": ["ctrl-alt-r"]}
            ],
            "actions": [
                {"id": "open", "title": words.open, "key": "o", "on": "item"},
                {"id": "toggle_read", "title": words.toggle_read, "key": "m", "on": "item"},
                {"id": "star", "title": words.star, "key": "s", "on": "item"},
                {"id": "read_all", "title": words.read_all, "key": "A", "on": "view",
                 "confirm": words.read_all_confirm},
                {"id": "refresh", "title": words.refresh, "key": "R", "on": "view"}
            ],
            "tools": tools::offered(),
        })
    }

    fn filter(&self, name: Option<&str>) -> Filter {
        let Some(name) = name else {
            return Filter::Unread;
        };
        match self.words.filters.iter().position(|word| *word == name) {
            Some(1) => Filter::All,
            Some(2) => Filter::Starred,
            Some(_) => Filter::Unread,
            None => self
                .names
                .iter()
                .position(|feed| feed == name)
                .map_or(Filter::All, Filter::Feed),
        }
    }

    /// The name shown for the feed at `url`.
    pub fn name_of(&self, url: &str) -> String {
        self.sources
            .iter()
            .position(|source| source.url == url)
            .and_then(|index| self.names.get(index).cloned())
            .unwrap_or_else(|| feeds::host(url))
    }

    /// Every article kept of the feeds in the settings, newest first.
    pub fn articles(&self) -> Vec<Article> {
        let feeds = self.feeds();
        let mut all: Vec<Article> = self
            .sources
            .iter()
            .filter_map(|source| feeds.get(&source.url))
            .flat_map(|kept| kept.articles.iter().cloned())
            .collect();
        all.sort_by(|a, b| b.time.cmp(&a.time).then_with(|| a.id.cmp(&b.id)));
        all
    }

    fn items(&self, params: &Value) -> Value {
        let filter = self.filter(params.get("filter").and_then(Value::as_str));
        let query = params
            .get("query")
            .and_then(Value::as_str)
            .map(|query| query.trim().to_lowercase())
            .filter(|query| !query.is_empty());
        let read = self.read().clone();
        let items: Vec<Value> = self
            .articles()
            .into_iter()
            .filter(|article| match filter {
                Filter::Unread => !read.read.contains(&article.id),
                Filter::All => true,
                Filter::Starred => read.starred.contains(&article.id),
                Filter::Feed(index) => self
                    .sources
                    .get(index)
                    .is_some_and(|source| source.url == article.feed),
            })
            .filter(|article| {
                query.as_ref().is_none_or(|query| {
                    article.title.to_lowercase().contains(query)
                        || self.name_of(&article.feed).to_lowercase().contains(query)
                })
            })
            .map(|article| {
                let mut subtitle = self.name_of(&article.feed);
                if !article.author.is_empty() {
                    subtitle = format!("{subtitle} · {}", article.author);
                }
                let mut tags = Vec::new();
                if read.starred.contains(&article.id) {
                    tags.push(json!({"text": "★", "color": "yellow"}));
                }
                json!({
                    "id": article.id,
                    "title": one_line(&article.title),
                    "subtitle": one_line(&subtitle),
                    "time": article.time,
                    "unread": !read.read.contains(&article.id),
                    "tags": tags,
                })
            })
            .collect();
        json!({"items": items})
    }

    pub fn article(&self, id: &str) -> Result<Article> {
        self.articles()
            .into_iter()
            .find(|article| article.id == id)
            .with_context(|| format!("no article {id:?}"))
    }

    /// An article; opening it is reading it.
    fn thread(&self, params: &Value) -> Result<Value> {
        let id = rpc::text(params, "id")?;
        let article = self.article(id)?;
        if self.mark(id, true) {
            self.peer.changed(VIEW, Some(&[id.to_owned()]));
        }
        let mut text = article.text.clone();
        if let Some(link) = &article.link {
            if !text.is_empty() {
                text.push_str("\n\n");
            }
            text.push_str(link);
        }
        let author = if article.author.is_empty() {
            self.name_of(&article.feed)
        } else {
            article.author.clone()
        };
        Ok(json!({
            "id": id,
            "title": article.title,
            "people": [author],
            "messages": [{"id": id, "author": author, "time": article.time, "text": text}],
        }))
    }

    /// Marks an article read or unread; whether that changed anything. Tells the count.
    fn mark(&self, id: &str, read: bool) -> bool {
        let mut marks = self.read();
        let changed = if read {
            marks.read.insert(id.to_owned())
        } else {
            marks.read.remove(id)
        };
        if changed {
            self.save_marks(&marks);
            self.badge(&marks);
        }
        changed
    }

    fn save_marks(&self, marks: &Read) {
        if let Some(dir) = &self.folder
            && let Err(error) = ut_plugin_kit::state::save(&dir.join("marks.json"), marks)
        {
            eprintln!("rss: keeping what was read: {error:#}");
        }
    }

    /// Tells the count of unread articles (with the marks held, so counts go in order).
    fn badge(&self, marks: &Read) {
        let unread = self
            .articles()
            .iter()
            .filter(|article| !marks.read.contains(&article.id))
            .count();
        self.peer.notify(
            "badge",
            &json!({"view": VIEW, "count": u32::try_from(unread).unwrap_or(u32::MAX)}),
        );
    }

    fn action(&self, params: &Value) -> Result<Value> {
        let words = self.words;
        match rpc::text(params, "action")? {
            "refresh" => {
                self.wake();
                Ok(json!({"note": words.refreshing}))
            }
            "read_all" => {
                let ids: Vec<String> = self.articles().into_iter().map(|a| a.id).collect();
                let mut marks = self.read();
                marks.read.extend(ids);
                self.save_marks(&marks);
                self.badge(&marks);
                drop(marks);
                self.peer.changed(VIEW, None);
                Ok(json!({"note": words.all_read}))
            }
            action @ ("open" | "toggle_read" | "star") => {
                let id = rpc::text(params, "item")?;
                let article = self.article(id)?;
                let note = match action {
                    "open" => {
                        let link = article.link.context(words.no_link)?;
                        self.peer.open(&link, ASKED_WITHIN)?;
                        self.mark(id, true);
                        words.opened
                    }
                    "toggle_read" => {
                        let now_read = !self.read().read.contains(id);
                        self.mark(id, now_read);
                        if now_read {
                            words.marked_read
                        } else {
                            words.marked_unread
                        }
                    }
                    _ => {
                        let mut marks = self.read();
                        let starred = if marks.starred.remove(id) {
                            false
                        } else {
                            marks.starred.insert(id.to_owned());
                            true
                        };
                        self.save_marks(&marks);
                        if starred {
                            words.starred
                        } else {
                            words.unstarred
                        }
                    }
                };
                self.peer.changed(VIEW, Some(&[id.to_owned()]));
                Ok(json!({"note": note}))
            }
            other => bail!("no action {other:?}"),
        }
    }

    fn wake(&self) {
        if let Some(wake) = self
            .wake
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
        {
            let _ = wake.send(());
        }
    }

    pub fn folder(&self) -> Option<&std::path::Path> {
        self.folder.as_deref()
    }

    /// Fetches every feed at once, each on a thread of its own: what each gave. `quick`: within
    /// the time UnifyTerm waits for an answer, not the background's.
    pub fn fetch_all(&self, quick: bool) -> Vec<(String, Fetched)> {
        let fetcher = match if quick { &self.quick } else { &self.fetcher } {
            Ok(fetcher) => fetcher.clone(),
            Err(why) => {
                return self
                    .sources
                    .iter()
                    .map(|source| (source.url.clone(), Err(anyhow::anyhow!("{why}"))))
                    .collect();
            }
        };
        let marks: Vec<_> = {
            let feeds = self.feeds();
            self.sources
                .iter()
                .map(|source| {
                    // A feed with no articles kept (its file lost) is fetched whole again.
                    let kept = feeds
                        .get(&source.url)
                        .filter(|kept| !kept.articles.is_empty());
                    (
                        source.url.clone(),
                        kept.map(|kept| kept.marks.clone()).unwrap_or_default(),
                    )
                })
                .collect()
        };
        let threads: Vec<_> = marks
            .into_iter()
            .map(|(url, before)| {
                let fetcher = fetcher.clone();
                std::thread::spawn(move || {
                    let now = chrono::Utc::now().timestamp_millis();
                    let got = fetcher.get(&url, &before).and_then(|got| match got {
                        Got::Same => Ok(None),
                        Got::New { body, marks } => {
                            let (title, articles) = feeds::parse(&url, &body, now)?;
                            Ok(Some((title, articles, marks)))
                        }
                    });
                    (url, got)
                })
            })
            .collect();
        threads
            .into_iter()
            .filter_map(|thread| thread.join().ok())
            .collect()
    }

    fn sync(&self, woken: &Receiver<()>) {
        if self.sources.is_empty() {
            let mut said = self.words.no_feeds.to_owned();
            if let Some(problem) = self.problems.first() {
                said = format!("{said} ({problem})");
            }
            self.peer.status(&said, "wrong");
        } else if self.feeds().is_empty() {
            self.peer.status(self.words.reading, "waiting");
        }
        loop {
            if !self.sources.is_empty() {
                self.round();
            }
            match woken.recv_timeout(self.settings.poll) {
                Ok(()) | Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
            while woken.try_recv().is_ok() {}
        }
    }

    /// One round: every feed fetched, merged into what is kept, the new told.
    fn round(&self) {
        let fetched = self.fetch_all(false);
        let mut failed: Vec<String> = Vec::new();
        let mut new: Vec<String> = Vec::new();
        {
            let mut feeds = self.feeds();
            for (url, got) in fetched {
                match got {
                    Ok(Some((title, articles, marks))) => {
                        let first = !feeds.contains_key(&url);
                        let kept = feeds.entry(url.clone()).or_default();
                        kept.marks = marks;
                        let added = feeds::merge(kept, title, articles, self.settings.keep);
                        // A feed's first articles are what it has, not news.
                        if !first {
                            new.extend(added);
                        }
                    }
                    Ok(None) => {}
                    Err(error) => failed.push(format!("{url}: {error:#}")),
                }
            }
            feeds.retain(|url, _| self.sources.iter().any(|source| &source.url == url));
            if let Some(dir) = &self.folder
                && let Err(error) = ut_plugin_kit::state::save(&dir.join("feeds.json"), &*feeds)
            {
                eprintln!("rss: keeping the feeds: {error:#}");
            }
        }
        {
            // Marks of articles no longer kept are dropped.
            let present: std::collections::HashSet<String> = self
                .articles()
                .into_iter()
                .map(|article| article.id)
                .collect();
            let mut marks = self.read();
            let before = marks.clone();
            marks.read.retain(|id| present.contains(id));
            marks.starred.retain(|id| present.contains(id));
            if *marks != before {
                self.save_marks(&marks);
            }
            self.badge(&marks);
        }
        self.peer.changed(VIEW, None);
        self.tell(&new);
        if failed.is_empty() {
            let now = chrono::Local::now().format("%H:%M");
            self.peer
                .status(&format!("{} {now}", self.words.synced), "fine");
        } else {
            self.peer.status(
                &format!(
                    "{} {}: {}",
                    failed.len(),
                    self.words.failed,
                    ut_plugin_kit::text::shortened(&failed[0], 200)
                ),
                "wrong",
            );
        }
    }

    fn tell(&self, new: &[String]) {
        if new.is_empty() {
            return;
        }
        let articles: Vec<Article> = self
            .articles()
            .into_iter()
            .filter(|article| new.contains(&article.id))
            .collect();
        if articles.len() > NOTIFY_MOST {
            let mut names: Vec<String> = articles.iter().map(|a| self.name_of(&a.feed)).collect();
            names.dedup();
            self.peer.notify(
                "notify",
                &json!({"view": VIEW, "title": format!("{} {}", articles.len(), self.words.new_articles),
                        "body": one_line(&names.join(", "))}),
            );
            return;
        }
        for article in articles {
            self.peer.notify(
                "notify",
                &json!({"view": VIEW, "item": article.id, "title": one_line(&article.title),
                        "body": one_line(&self.name_of(&article.feed))}),
            );
        }
    }
}

/// Each feed's name: the settings', else its title as last read, else its host; made distinct.
fn names(sources: &[Source], feeds: &Feeds) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for source in sources {
        let base = source
            .name
            .clone()
            .or_else(|| {
                feeds
                    .get(&source.url)
                    .map(|kept| kept.title.trim().to_owned())
                    .filter(|title| !title.is_empty())
            })
            .unwrap_or_else(|| feeds::host(&source.url));
        let base = one_line(&base);
        let mut name = base.clone();
        let mut count = 2;
        while names.contains(&name) {
            name = format!("{base} ({count})");
            count += 1;
        }
        names.push(name);
    }
    names
}

impl rpc::Plugin for Rss {
    fn manifest(&self) -> Value {
        self.manifest_of()
    }

    fn answer(&self, method: &str, params: &Value) -> std::result::Result<Value, Refusal> {
        match method {
            "items/list" => Ok(self.items(params)),
            "thread/get" => Ok(self.thread(params)?),
            "action/run" => Ok(self.action(params)?),
            "tool/call" => Ok(tools::call(self, params)),
            "file/get" => Err(Refusal::new(rpc::FAILED, "this version shows no files")),
            other => Err(Refusal::no_method(other)),
        }
    }

    fn start(self: Arc<Self>) {
        let (wake, woken) = std::sync::mpsc::channel();
        *self.wake.lock().unwrap_or_else(PoisonError::into_inner) = Some(wake);
        {
            let marks = self.read();
            if !self.feeds().is_empty() {
                self.badge(&marks);
            }
        }
        std::thread::spawn(move || self.sync(&woken));
    }
}

fn main() {
    rpc::serve("rss", Rss::greeted);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_have_defaults_and_bounds() {
        let read = |settings: Value| Settings::read(&Hello::read(&json!({"settings": settings})));
        assert_eq!(
            read(json!({})),
            Settings {
                poll: Duration::from_mins(30),
                keep: 50
            }
        );
        assert_eq!(read(json!({"keep": 0, "poll_seconds": 0})).keep, 1);
        assert_eq!(read(json!({"keep": 9999})).keep, 500);
    }

    #[test]
    fn each_feed_has_a_name_of_its_own() {
        let source = |url: &str, name: Option<&str>| Source {
            url: url.into(),
            name: name.map(str::to_owned),
        };
        let mut feeds = Feeds::new();
        feeds.insert(
            "https://b.com/rss".into(),
            feeds::Kept {
                title: "B\nblog".into(),
                ..feeds::Kept::default()
            },
        );
        let names = names(
            &[
                source("https://a.com/feed", Some("Mine")),
                source("https://b.com/rss", None),
                source("https://c.com/x", None),
                source("https://c.com/y", None),
            ],
            &feeds,
        );
        assert_eq!(names, ["Mine", "B blog", "c.com", "c.com (2)"]);
    }
}
