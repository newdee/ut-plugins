//! UnifyTerm's RSS plugin: the articles of the feeds the settings name, as an inbox (unread
//! first, each article as text), a count of unread articles in the tab row, and a line at the
//! window's foot for new articles.
//!
//! It speaks UnifyTerm's plugin protocol 1 (`ut-plugin-kit`) and fetches each feed itself every
//! `poll_seconds`, asking only for what changed (ETag, Last-Modified), through the proxy UnifyTerm
//! gives. It sends nothing anywhere: every action is the person's own, kept in its folder.
//!
//! Feeds are named in the settings, or added in the window (`a`, a form: the address and a name):
//! the address is read first, and a web page's own feed is found in it. Those are kept in the
//! plugin's folder (`added.json`), apart from the settings, and only those are removed there (`x`).

mod feeds;
mod tools;
mod words;

use std::path::PathBuf;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result, bail};
use serde_json::{Value, json};
use ut_plugin_kit::http::{Fetcher, Got, Marks};
use ut_plugin_kit::rpc::{self, ASKED_WITHIN, Hello, Peer, Refusal};
use ut_plugin_kit::text::one_line;

use crate::feeds::{Article, Feeds, Read, Source};
use crate::words::Words;

pub const VIEW: &str = "articles";
/// How long one feed's fetch may take in the background.
const FETCH_WITHIN: Duration = Duration::from_secs(20);
/// How long a feed's fetch may take while UnifyTerm waits (8 seconds, less the parsing).
const QUICK_WITHIN: Duration = Duration::from_secs(7);
/// How long each read of an address being added may take (the page, then its feeds).
const ADD_WITHIN: Duration = Duration::from_secs(8);
/// The most feeds a page names that are tried.
const FOUND_MOST: usize = 3;
/// The file of the feeds added in the window.
const ADDED_FILE: &str = "added.json";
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

/// The view's filters, after the three fixed ones: each feed's, by its place in the list; or a
/// feed no longer there (removed since UnifyTerm read the filters).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Filter {
    Unread,
    All,
    Starred,
    Feed(usize),
    Gone,
}

/// The feeds, the settings' first, then those added in the window; and their names, in the same
/// order. The locks are taken in one order: `read`, then `list`, then `feeds` (a mark held while
/// the count is told reads the articles).
#[derive(Debug, Clone, Default)]
pub struct List {
    pub sources: Vec<Source>,
    pub names: Vec<String>,
}

pub struct Rss {
    pub peer: Peer,
    pub words: &'static Words,
    list: Mutex<List>,
    /// What in the setting `feeds` could not be read.
    problems: Vec<String>,
    pub settings: Settings,
    pub feeds: Mutex<Feeds>,
    pub read: Mutex<Read>,
    folder: Option<PathBuf>,
    fetcher: std::result::Result<Fetcher, String>,
    /// The same, for what is fetched while UnifyTerm waits (a tool's call).
    quick: std::result::Result<Fetcher, String>,
    /// The same, for an address being added.
    adder: std::result::Result<Fetcher, String>,
    /// How long an action may take (UnifyTerm 0.11 and later: a minute).
    act_within: Duration,
    /// UnifyTerm takes `manifest/changed` (0.20): a feed added or removed changes its filters, and
    /// `x`, at once. Older ones read them again only when they start the plugin.
    live_manifest: bool,
    wake: Mutex<Option<Sender<()>>>,
    /// When a run for tools last read the feeds itself.
    pub fetched_at: Mutex<Option<std::time::Instant>>,
}

/// What one feed's fetch gave: its title, articles and marks, or nothing new (304).
pub type Fetched = Result<Option<(String, Vec<Article>, ut_plugin_kit::http::Marks)>>;

/// What reading an address to add gave: the feed's address (the page's own feed, when a page was
/// given), its title, articles and marks.
struct Found {
    url: String,
    title: String,
    articles: Vec<Article>,
    marks: Marks,
}

impl Rss {
    fn greeted(hello: &Hello, peer: Peer) -> Self {
        let (mut sources, problems) = feeds::sources(hello.settings.get("feeds"));
        let folder = hello.data_dir.clone();
        if let Some(dir) = &folder {
            let added: Vec<Source> = ut_plugin_kit::state::load(&dir.join(ADDED_FILE));
            for source in added {
                // One the settings name now too is the settings' (removed there, not here).
                if feeds::is_web(&source.url) && sources.iter().all(|kept| kept.url != source.url) {
                    sources.push(Source {
                        added: true,
                        ..source
                    });
                }
            }
        }
        let feeds: Feeds = folder
            .as_ref()
            .map(|dir| ut_plugin_kit::state::load(&dir.join("feeds.json")))
            .unwrap_or_default();
        let read: Read = folder
            .as_ref()
            .map(|dir| ut_plugin_kit::state::load(&dir.join("marks.json")))
            .unwrap_or_default();
        let names = names(&sources, &feeds, &Words::of(hello.chinese()).filters);
        let fetcher = |within| {
            Fetcher::new(within, FEED_MOST, USER_AGENT, hello.proxy.as_deref())
                .map_err(|error| format!("{error:#}"))
        };
        Self {
            peer,
            words: Words::of(hello.chinese()),
            list: Mutex::new(List { sources, names }),
            problems,
            settings: Settings::read(hello),
            feeds: Mutex::new(feeds),
            read: Mutex::new(read),
            folder,
            fetcher: fetcher(FETCH_WITHIN),
            quick: fetcher(QUICK_WITHIN),
            adder: fetcher(ADD_WITHIN),
            act_within: hello.action_within(),
            live_manifest: hello.host_at_least(0, 20),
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

    fn list(&self) -> MutexGuard<'_, List> {
        self.list.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The feeds now.
    pub fn sources(&self) -> Vec<Source> {
        self.list().sources.clone()
    }

    fn manifest_of(&self) -> Value {
        let words = self.words;
        let list = self.list().clone();
        let mut filters: Vec<String> = words.filters.iter().map(|&word| word.to_owned()).collect();
        filters.extend(list.names.iter().cloned());
        let added: Vec<&str> = list
            .sources
            .iter()
            .zip(&list.names)
            .filter(|(source, _)| source.added)
            .map(|(_, name)| name.as_str())
            .collect();
        let mut actions = vec![
            json!({"id": "open", "title": words.open, "key": "o", "on": "item"}),
            json!({"id": "toggle_read", "title": words.toggle_read, "key": "m", "on": "item"}),
            json!({"id": "star", "title": words.star, "key": "s", "on": "item"}),
            json!({"id": "read_all", "title": words.read_all, "key": "A", "on": "view",
                   "confirm": words.read_all_confirm}),
            json!({"id": "refresh", "title": words.refresh, "key": "R", "on": "view"}),
            json!({"id": "add", "title": words.add, "key": "a", "on": "view", "input": {"form": {
            "title": words.add_title, "submit": words.add_submit, "fields": [
                {"id": "url", "label": words.url, "kind": "text", "required": true, "hint": words.url_hint},
                {"id": "name", "label": words.name, "kind": "text", "hint": words.name_hint}
            ]}}}),
        ];
        // A choice with nothing to choose is refused by UnifyTerm: offered only when there is
        // one to remove.
        if let Some(first) = added.first() {
            actions.push(
                json!({"id": "remove", "title": words.remove, "key": "x", "on": "view",
                "confirm": words.remove_confirm, "input": {"form": {
                    "title": words.remove_title, "submit": words.remove, "fields": [
                        {"id": "name", "label": words.name, "kind": "choice", "choices": added,
                         "value": first, "required": true}
                    ]}}}),
            );
        }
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
            "actions": actions,
            "tools": tools::offered(),
        })
    }

    fn filter(&self, name: Option<&str>, list: &List) -> Filter {
        let Some(name) = name else {
            return Filter::Unread;
        };
        match self.words.filters.iter().position(|word| *word == name) {
            Some(1) => Filter::All,
            Some(2) => Filter::Starred,
            Some(_) => Filter::Unread,
            None => list
                .names
                .iter()
                .position(|feed| feed == name)
                .map_or(Filter::Gone, Filter::Feed),
        }
    }

    /// The name shown for the feed at `url`.
    pub fn name_of(&self, url: &str) -> String {
        let list = self.list();
        list.sources
            .iter()
            .position(|source| source.url == url)
            .and_then(|index| list.names.get(index).cloned())
            .unwrap_or_else(|| feeds::host(url))
    }

    /// Every article kept of the feeds listed, newest first.
    pub fn articles(&self) -> Vec<Article> {
        let sources = self.sources();
        let feeds = self.feeds();
        let mut all: Vec<Article> = sources
            .iter()
            .filter_map(|source| feeds.get(&source.url))
            .flat_map(|kept| kept.articles.iter().cloned())
            .collect();
        all.sort_by(|a, b| b.time.cmp(&a.time).then_with(|| a.id.cmp(&b.id)));
        all
    }

    fn items(&self, params: &Value) -> Value {
        let list = self.list().clone();
        let filter = self.filter(params.get("filter").and_then(Value::as_str), &list);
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
                Filter::Feed(index) => list
                    .sources
                    .get(index)
                    .is_some_and(|source| source.url == article.feed),
                Filter::Gone => false,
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
            "add" => self.add(params),
            "remove" => self.remove(params),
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

    /// The listed feed at `url`: its name, and whether it was added in the window.
    fn listed(&self, url: &str) -> Option<(String, bool)> {
        let list = self.list();
        list.sources
            .iter()
            .zip(&list.names)
            .find(|(source, _)| source.url == url)
            .map(|(source, name)| (name.clone(), source.added))
    }

    /// Why `url` is not added: it is listed already, and where.
    fn taken(&self, url: &str) -> Option<String> {
        self.listed(url).map(|(name, added)| {
            let place = if added {
                self.words.added_here
            } else {
                self.words.in_settings
            };
            self.words
                .taken
                .replace("{name}", &name)
                .replace("{place}", place)
        })
    }

    /// Reads `url`: a feed, or a web page whose own feeds (`<link rel="alternate">`) are read in
    /// turn, the first that is one taken. Each read within [`ADD_WITHIN`], the whole within the
    /// time an action has.
    fn find_feed(&self, url: &str) -> Result<Found> {
        let words = self.words;
        let fetcher = self
            .adder
            .as_ref()
            .map_err(|why| anyhow::anyhow!("{why}"))?;
        let began = Instant::now();
        let now = chrono::Utc::now().timestamp_millis();
        let body = match fetcher.get(url, &Marks::default()) {
            Ok(Got::New { body, marks }) => match feeds::parse(url, &body, now) {
                Ok((title, articles)) => {
                    return Ok(Found {
                        url: url.to_owned(),
                        title,
                        articles,
                        marks,
                    });
                }
                Err(_) => body,
            },
            Ok(Got::Same) => bail!("{}", words.not_a_feed),
            Err(error) => bail!("{}: {error:#}", words.unreadable),
        };
        let named = feeds::discover(url, &body);
        if named.is_empty() {
            bail!("{}", words.not_a_feed);
        }
        let mut why = String::new();
        for candidate in named.into_iter().take(FOUND_MOST) {
            if began.elapsed() + ADD_WITHIN > self.act_within {
                break;
            }
            if let Some(taken) = self.taken(&candidate) {
                bail!("{taken} ({candidate})");
            }
            match fetcher.get(&candidate, &Marks::default()) {
                Ok(Got::New { body, marks }) => match feeds::parse(&candidate, &body, now) {
                    Ok((title, articles)) => {
                        return Ok(Found {
                            url: candidate,
                            title,
                            articles,
                            marks,
                        });
                    }
                    Err(error) => why = format!("{candidate}: {error:#}"),
                },
                Ok(Got::Same) => why = format!("{candidate}: {}", words.not_a_feed),
                Err(error) => why = format!("{candidate}: {error:#}"),
            }
        }
        if why.is_empty() {
            // None tried: the time an action has was spent.
            bail!("{}", words.found_none_read);
        }
        bail!("{} ({why})", words.found_none_read)
    }

    /// `add`: the form's address read (a page's own feed found), kept with what it has, listed
    /// after the others. Nothing is kept when it fails.
    fn add(&self, params: &Value) -> Result<Value> {
        let words = self.words;
        let field = |id: &str| {
            params
                .pointer(&format!("/form/{id}"))
                .and_then(Value::as_str)
                .map(str::trim)
                .unwrap_or_default()
                .to_owned()
        };
        let url = field("url");
        let name = one_line(&field("name"));
        if !feeds::is_web(&url) {
            bail!("{}", words.not_web);
        }
        if let Some(taken) = self.taken(&url) {
            bail!("{taken}");
        }
        if !name.is_empty()
            && (words.filters.contains(&name.as_str()) || self.list().names.contains(&name))
        {
            bail!("{}", words.name_taken.replace("{name}", &name));
        }
        let found = self.find_feed(&url)?;
        if let Some(taken) = self.taken(&found.url) {
            bail!("{taken}");
        }
        let shown = {
            let mut list = self.list();
            let mut feeds = self.feeds();
            let kept = feeds.entry(found.url.clone()).or_default();
            kept.marks = found.marks;
            feeds::merge(kept, found.title, found.articles, self.settings.keep);
            let source = Source {
                url: found.url.clone(),
                name: (!name.is_empty()).then(|| name.clone()),
                added: true,
            };
            // Its name only: the others' are UnifyTerm's filters, named once.
            let taken: Vec<String> = words
                .filters
                .iter()
                .map(|&word| word.to_owned())
                .chain(list.names.iter().cloned())
                .collect();
            let shown = name_for(&source, &feeds, &taken);
            list.sources.push(source);
            list.names.push(shown.clone());
            if let Err(error) = self.save_added(&list) {
                list.sources.pop();
                list.names.pop();
                feeds.remove(&found.url);
                return Err(error);
            }
            self.save_feeds(&feeds);
            shown
        };
        let (count, unread) = {
            let marks = self.read();
            let (count, unread) = self.feeds().get(&found.url).map_or((0, 0), |kept| {
                let unread = kept
                    .articles
                    .iter()
                    .filter(|article| !marks.read.contains(&article.id))
                    .count();
                (kept.articles.len(), unread)
            });
            self.badge(&marks);
            (count, unread)
        };
        self.peer.changed(VIEW, None);
        // A round tells the status line (it may have said there were no feeds).
        self.wake();
        let mut note = words
            .added
            .replace("{name}", &shown)
            .replace("{count}", &count.to_string())
            .replace("{unread}", &unread.to_string());
        if found.url != url {
            note.push_str(&words.found_at.replace("{url}", &found.url));
        }
        // Its filter, and `x`, now (UnifyTerm 0.20); an older UnifyTerm passes over it.
        self.peer.manifest_changed(&self.manifest_of());
        if !self.live_manifest {
            note.push_str(words.filter_later);
        }
        Ok(json!({"note": note}))
    }

    /// `remove`: a feed added in the window, its articles and their marks with it.
    fn remove(&self, params: &Value) -> Result<Value> {
        let words = self.words;
        let name = params
            .pointer("/form/name")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        {
            let mut list = self.list();
            let at = list
                .names
                .iter()
                .position(|listed| *listed == name)
                .filter(|&at| list.sources[at].added)
                .with_context(|| words.not_added.replace("{name}", &name))?;
            let source = list.sources.remove(at);
            let named = list.names.remove(at);
            // Kept apart first: a feed that could not be let go there stays listed here.
            if let Err(error) = self.save_added(&list) {
                list.sources.insert(at, source);
                list.names.insert(at, named);
                return Err(error);
            }
            // The names of those left stay as they were: their filters are UnifyTerm's still.
            let mut feeds = self.feeds();
            feeds.remove(&source.url);
            self.save_feeds(&feeds);
        }
        self.forget_gone();
        self.peer.changed(VIEW, None);
        self.peer.manifest_changed(&self.manifest_of());
        let later = if self.live_manifest {
            ""
        } else {
            words.filter_later_gone
        };
        Ok(json!({"note": format!("{}{later}", words.removed.replace("{name}", &name))}))
    }

    /// Lists the feeds added in the window as `added.json` has them now (another run of this
    /// plugin, the window's, writes it): new ones after the others, those gone let go, the names of
    /// those that stay kept.
    pub fn reload_added(&self) {
        let Some(dir) = &self.folder else { return };
        let kept: Vec<Source> = ut_plugin_kit::state::load(&dir.join(ADDED_FILE));
        let mut list = self.list();
        let feeds = self.feeds();
        let before = list.clone();
        let mut fresh = List::default();
        for (source, name) in before.sources.iter().zip(&before.names) {
            if !source.added || kept.iter().any(|added| added.url == source.url) {
                fresh.sources.push(source.clone());
                fresh.names.push(name.clone());
            }
        }
        for added in kept {
            if feeds::is_web(&added.url)
                && fresh.sources.iter().all(|listed| listed.url != added.url)
            {
                let source = Source {
                    added: true,
                    ..added
                };
                let taken: Vec<String> = self
                    .words
                    .filters
                    .iter()
                    .map(|&word| word.to_owned())
                    .chain(fresh.names.iter().cloned())
                    .collect();
                fresh.names.push(name_for(&source, &feeds, &taken));
                fresh.sources.push(source);
            }
        }
        *list = fresh;
    }

    /// Drops the marks (read, starred) of articles no longer kept, and tells the count.
    fn forget_gone(&self) {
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

    /// Keeps the feeds added in the window (`added.json`).
    fn save_added(&self, list: &List) -> Result<()> {
        let Some(dir) = &self.folder else {
            return Ok(());
        };
        let added: Vec<&Source> = list.sources.iter().filter(|source| source.added).collect();
        ut_plugin_kit::state::save(&dir.join(ADDED_FILE), &added)
    }

    fn save_feeds(&self, feeds: &Feeds) {
        if let Some(dir) = &self.folder
            && let Err(error) = ut_plugin_kit::state::save(&dir.join("feeds.json"), feeds)
        {
            eprintln!("rss: keeping the feeds: {error:#}");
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
        let sources = self.sources();
        let fetcher = match if quick { &self.quick } else { &self.fetcher } {
            Ok(fetcher) => fetcher.clone(),
            Err(why) => {
                return sources
                    .iter()
                    .map(|source| (source.url.clone(), Err(anyhow::anyhow!("{why}"))))
                    .collect();
            }
        };
        let marks: Vec<_> = {
            let feeds = self.feeds();
            sources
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
        if self.sources().is_empty() {
            let mut said = self.words.no_feeds.to_owned();
            if let Some(problem) = self.problems.first() {
                said = format!("{said} ({problem})");
            }
            self.peer.status(&said, "wrong");
        } else if self.feeds().is_empty() {
            self.peer.status(self.words.reading, "waiting");
        }
        loop {
            // A feed added in the window lists one where there was none.
            if !self.sources().is_empty() {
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
            // The list held too: a feed added or removed meanwhile is kept, or let go, whole.
            let list = self.list();
            let mut feeds = self.feeds();
            for (url, got) in fetched {
                if list.sources.iter().all(|source| source.url != url) {
                    // Removed while it was fetched.
                    continue;
                }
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
            feeds.retain(|url, _| list.sources.iter().any(|source| &source.url == url));
            self.save_feeds(&feeds);
        }
        self.forget_gone();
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

/// Each feed's name: the settings', else its title as last read, else its host; made distinct,
/// and unlike the fixed filters (`reserved`), which would be chosen in its place.
fn names(sources: &[Source], feeds: &Feeds, reserved: &[&str]) -> Vec<String> {
    let mut names: Vec<String> = reserved.iter().map(|&word| word.to_owned()).collect();
    for source in sources {
        let name = name_for(source, feeds, &names);
        names.push(name);
    }
    names.split_off(reserved.len())
}

/// A feed's name, unlike those `taken`: its own, else its title as last read, else its host; a
/// number after it when it is taken.
fn name_for(source: &Source, feeds: &Feeds, taken: &[String]) -> String {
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
    while taken.contains(&name) {
        name = format!("{base} ({count})");
        count += 1;
    }
    name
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
            added: false,
        };
        let mut feeds = Feeds::new();
        feeds.insert(
            "https://b.com/rss".into(),
            feeds::Kept {
                title: "B\nblog".into(),
                ..feeds::Kept::default()
            },
        );
        feeds.insert(
            "https://d.com/u".into(),
            feeds::Kept {
                title: "Unread".into(),
                ..feeds::Kept::default()
            },
        );
        let sources = [
            source("https://a.com/feed", Some("Mine")),
            source("https://b.com/rss", None),
            source("https://c.com/x", None),
            source("https://c.com/y", None),
            source("https://e.com/all", Some("All")),
            source("https://d.com/u", None),
        ];
        let fixed = Words::of(false).filters;
        assert_eq!(
            names(&sources, &feeds, &fixed),
            [
                "Mine",
                "B blog",
                "c.com",
                "c.com (2)",
                "All (2)",
                "Unread (2)"
            ],
            "a fixed filter's word is taken: it would be chosen in the feed's place"
        );
        assert_eq!(
            names(&sources[..4], &feeds, &[]),
            ["Mine", "B blog", "c.com", "c.com (2)"],
            "none reserved: as before"
        );
    }
}
