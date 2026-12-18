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

use std::fmt::Write as _;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result, bail};
use serde_json::{Value, json};
use ut_plugin_kit::http::{Fetcher, Got, Marks};
use ut_plugin_kit::kept::Kept as KeptFile;
use ut_plugin_kit::rpc::{self, ASKED_WITHIN, Hello, Peer, Refusal, StartedFor};
use ut_plugin_kit::sources::{self, Asked, Entry, FieldValue, Proposals};
use ut_plugin_kit::text::one_line;

use crate::feeds::{Article, Feeds, Read, Source};
use crate::words::Words;

pub const VIEW: &str = "articles";
/// The feeds themselves, as UnifyTerm 0.21's sources view.
pub const SOURCES: &str = "feeds";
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
/// The feeds agents proposed (0.22), apart from those added.
const PROPOSALS_FILE: &str = "proposals.json";
/// How often the window's run looks for proposals the run for agents kept.
const PROPOSALS_EVERY: Duration = Duration::from_secs(2);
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
    /// What the UnifyTerm that started it can do.
    can: Can,
    /// Started for agents' tools (`ut mcp`), not for the window: lists read what the window's
    /// run keeps, and reading an article does not mark it read (the person did not read it).
    for_tools: bool,
    hello: Hello,
    /// The files every run changes on the newest copy (a change of one run never undoes
    /// another's): the feeds added, what was read of each feed, the marks.
    added_file: KeptFile<Vec<Source>>,
    feeds_file: KeptFile<Feeds>,
    marks_file: KeptFile<Read>,
    /// Feeds agents proposed, in the plugin's folder (none without a folder).
    proposals: Option<Proposals>,
    /// Why each feed's last read failed, by address (none: it went well).
    failed: Mutex<std::collections::HashMap<String, String>>,
    wake: Mutex<Option<Sender<()>>>,
    /// When a run for tools last read the feeds itself.
    pub fetched_at: Mutex<Option<std::time::Instant>>,
}

/// What the UnifyTerm that started the plugin can do, by its version (one flag a version: a set
/// of them, not a state).
#[derive(Debug, Clone, Copy)]
#[allow(clippy::struct_excessive_bools)]
struct Can {
    /// It reads a message's `format` (0.24): an article's HTML is given as it came, and UnifyTerm
    /// keeps what is safe of it.
    rich: bool,
    /// It takes `manifest/changed` (0.20): a feed added or removed changes its filters, and `x`,
    /// at once. Older ones read them again only when they start the plugin.
    live_manifest: bool,
    /// It draws components (0.21): the articles as a list and an article, and the feeds as a
    /// sources view of their own.
    components: bool,
    /// It makes agents' tools of the views (0.22): the articles view is read by its `rss_read`,
    /// and agents may propose feeds. The plugin's own tools are then not offered.
    made_tools: bool,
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
        let in_folder = |file: &str| folder.as_ref().map(|dir| dir.join(file));
        let added_file: KeptFile<Vec<Source>> = KeptFile::new(in_folder(ADDED_FILE));
        let feeds_file: KeptFile<Feeds> = KeptFile::new(in_folder("feeds.json"));
        let marks_file: KeptFile<Read> = KeptFile::new(in_folder("marks.json"));
        {
            for source in added_file.get() {
                // One the settings name now too is the settings' (removed there, not here).
                if feeds::is_web(&source.url) && sources.iter().all(|kept| kept.url != source.url) {
                    sources.push(Source {
                        added: true,
                        ..source
                    });
                }
            }
        }
        let feeds = feeds_file.get();
        let read = marks_file.get();
        let names = names(&sources, &feeds, &Words::of(hello.chinese()).filters);
        let fetcher = |within| {
            Fetcher::new(within, FEED_MOST, USER_AGENT, hello.proxy.as_deref())
                .map_err(|error| format!("{error:#}"))
        };
        let proposals = folder
            .as_ref()
            .map(|dir| Proposals::at(dir.join(PROPOSALS_FILE)));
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
            can: Can {
                rich: hello.host_at_least(0, 24),
                live_manifest: hello.host_at_least(0, 20),
                components: hello.host_at_least(0, 21),
                made_tools: hello.host_at_least(0, 22),
            },
            for_tools: hello.started_for == StartedFor::Tools,
            hello: hello.clone(),
            added_file,
            feeds_file,
            marks_file,
            proposals,
            failed: Mutex::new(std::collections::HashMap::new()),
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

    /// The window's run tells the window; every other run (agents, the web page) tells nothing.
    fn watches(&self) -> bool {
        !self.hello.reads_when_asked()
    }

    fn tell_changed(&self, view: &str, items: Option<&[String]>) {
        if self.watches() {
            self.peer.changed(view, items);
        }
    }

    fn manifest_again(&self) {
        if self.watches() {
            self.peer.manifest_changed(&self.manifest_of());
        }
    }

    /// Changes the marks on the newest file (what another run marked stays) and holds the
    /// result. Not kept (no lock in time, a write failed): changed here only, and said.
    fn change_marks<R>(&self, change: impl Fn(&mut Read) -> R) -> R {
        let mut marks = self.read();
        match self.marks_file.change(|kept| (change(kept), kept.clone())) {
            Ok((result, newest)) => {
                *marks = newest;
                result
            }
            Err(error) => {
                eprintln!("rss: keeping what was read: {error:#}");
                change(&mut marks)
            }
        }
    }

    /// The marks as the newest file has them (another run's marks shown at once).
    pub fn marks_again(&self) {
        *self.read() = self.marks_file.get();
    }

    /// The feeds as the newest `feeds.json` has them.
    pub fn kept_feeds(&self) -> Feeds {
        self.feeds_file.get()
    }

    /// The person acts in this run (the window's, the web page's), not an agent.
    pub fn person_acts(&self) -> bool {
        self.hello.person_acts()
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
        // The fields of a feed: the add form's, and (UnifyTerm 0.21) the sources view's.
        let fields = json!([
            {"id": "url", "label": words.url, "kind": "text", "required": true, "hint": words.url_hint},
            {"id": "name", "label": words.name, "kind": "text", "hint": words.name_hint}
        ]);
        // The articles' actions stand on the articles only: the sources view has its own keys.
        let mut actions = vec![
            json!({"id": "open", "title": words.open, "key": "o", "on": "item", "views": [VIEW]}),
            json!({"id": "toggle_read", "title": words.toggle_read, "key": "m", "on": "item", "views": [VIEW]}),
            json!({"id": "star", "title": words.star, "key": "s", "on": "item", "views": [VIEW]}),
            json!({"id": "read_all", "title": words.read_all, "key": "A", "on": "view", "views": [VIEW],
                   "confirm": words.read_all_confirm}),
            json!({"id": "refresh", "title": words.refresh, "key": "R", "on": "view"}),
            // While reading, `a` adds one at once (0.20.2: in any part of the view).
            json!({"id": "add", "title": words.add, "key": "a", "on": "view", "views": [VIEW],
                   "input": {"form": {"title": words.add_title, "submit": words.add_submit, "fields": fields}}}),
        ];
        let mut articles = json!({"id": VIEW, "kind": "inbox", "title": words.view, "filters": filters,
                                  "keys": ["ctrl-alt-r"]});
        let mut views = Vec::new();
        if self.can.components {
            // A list and an article: no writing part (rss writes nothing).
            articles["components"] = json!([{"type": "list"}, {"type": "detail"}]);
            if self.can.made_tools {
                // Agents read the articles (UnifyTerm's `rss_read`), never the feeds' addresses:
                // the feeds view is not theirs to read (a private feed's address may hold a key).
                articles["agents"] = json!("read");
            }
            views.push(articles);
            // The feeds themselves: shown, added, renamed, removed by UnifyTerm's own keys;
            // proposed by agents (0.22), taken or declined by the person.
            views.push(
                json!({"id": SOURCES, "kind": "sources", "title": words.sources_view,
                              "components": [sources::component(&fields, &["name"], self.can.made_tools)]}),
            );
        } else {
            views.push(articles);
            // A choice with nothing to choose is refused by UnifyTerm: offered only when there
            // is one to remove.
            if let Some(first) = added.first() {
                actions.push(
                    json!({"id": "remove", "title": words.remove, "key": "x", "on": "view", "views": [VIEW],
                    "confirm": words.remove_confirm, "input": {"form": {
                        "title": words.remove_title, "submit": words.remove, "fields": [
                            {"id": "name", "label": words.name, "kind": "choice", "choices": added,
                             "value": first, "required": true}
                        ]}}}),
                );
            }
        }
        json!({
            "protocol": rpc::PROTOCOL,
            "name": "rss",
            "title": words.title,
            "version": env!("CARGO_PKG_VERSION"),
            "icon": "R",
            "accent": "yellow",
            "views": views,
            "actions": actions,
            // UnifyTerm 0.22 makes `rss_read` of the articles view: the plugin's own tools would
            // be the same twice (and its `read` is a name UnifyTerm keeps then).
            "tools": if self.can.made_tools { json!([]) } else { tools::offered() },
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
        // An agent reading it is not the person reading it (and the window's run keeps the marks).
        if !self.for_tools && self.mark(id, true) {
            self.tell_changed(VIEW, Some(&[id.to_owned()]));
        }
        let author = if article.author.is_empty() {
            self.name_of(&article.feed)
        } else {
            article.author.clone()
        };
        let mut message = json!({"id": id, "author": author, "time": article.time});
        // A web address only: the base of its relative links and images, and its last line.
        let link = article.link.as_deref().filter(|link| feeds::is_web(link));
        // UnifyTerm 0.24 shows HTML (headings, lists, tables, links, images), keeping what is
        // safe: given as it came.
        if let (Some(html), true) = (&article.html, self.can.rich) {
            let mut text = html.clone();
            if let Some(link) = link {
                let shown = escape_html(link);
                let _ = write!(text, "\n<p><a href=\"{shown}\">{shown}</a></p>");
                message["base"] = json!(link);
            }
            message["text"] = json!(text);
            message["format"] = json!("html");
        } else {
            let mut text = article.text.clone();
            if let Some(link) = &article.link {
                if !text.is_empty() {
                    text.push_str("\n\n");
                }
                text.push_str(link);
            }
            message["text"] = json!(text);
        }
        Ok(json!({
            "id": id,
            "title": article.title,
            "people": [author],
            "messages": [message],
        }))
    }

    /// Marks an article read or unread; whether that changed anything. Tells the count.
    fn mark(&self, id: &str, read: bool) -> bool {
        let changed = self.change_marks(|marks| {
            if read {
                marks.read.insert(id.to_owned())
            } else {
                marks.read.remove(id)
            }
        });
        if changed {
            self.badge(&self.read());
        }
        changed
    }

    /// Tells the count of unread articles (with the marks held, so counts go in order).
    fn badge(&self, marks: &Read) {
        if !self.watches() {
            return;
        }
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
            "refresh" if self.watches() => {
                self.wake();
                Ok(json!({"note": words.refreshing}))
            }
            // No rounds here: read now, whatever the age of what is kept.
            "refresh" => {
                tools::fresh(self, true)?;
                Ok(json!({"note": words.refreshing}))
            }
            "add" => self.add(params),
            "remove" => self.remove(params),
            "read_all" => {
                let ids: Vec<String> = self.articles().into_iter().map(|a| a.id).collect();
                self.change_marks(|marks| marks.read.extend(ids.iter().cloned()));
                self.badge(&self.read());
                self.tell_changed(VIEW, None);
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
                        let starred = self.change_marks(|marks| {
                            if marks.starred.remove(id) {
                                false
                            } else {
                                marks.starred.insert(id.to_owned());
                                true
                            }
                        });
                        if starred {
                            words.starred
                        } else {
                            words.unstarred
                        }
                    }
                };
                self.tell_changed(VIEW, Some(&[id.to_owned()]));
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
            // In one pass: a feed's name that holds `{place}` stays as it was written.
            ut_plugin_kit::text::fill(self.words.taken, &[("name", &name), ("place", place)])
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
                    Err(error) => why = format!("{candidate}: {}: {error}", words.no_feed_here),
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

    /// `add`: the form's fields, as `add_feed` takes them.
    fn add(&self, params: &Value) -> Result<Value> {
        let field = |id: &str| {
            params
                .pointer(&format!("/form/{id}"))
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned()
        };
        let (_, note) = self.add_feed(&field("url"), &field("name"))?;
        Ok(json!({"note": note}))
    }

    /// The address read (a page's own feed found), kept with what it has, listed after the
    /// others: its id and the note to show. Nothing is kept when it fails.
    fn add_feed(&self, url: &str, name: &str) -> Result<(String, String)> {
        let words = self.words;
        let url = url.trim().to_owned();
        let name = one_line(name.trim());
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
        let (shown, read) = {
            let mut list = self.list();
            let mut feeds = self.feeds();
            let kept = feeds.entry(found.url.clone()).or_default();
            kept.marks = found.marks;
            kept.read = Some(chrono::Utc::now().timestamp_millis());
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
            list.sources.push(source.clone());
            list.names.push(shown.clone());
            // On the newest file: what another run added meanwhile stays, and the same address
            // added there is refused here.
            let kept = self.added_file.change(|added| {
                if added.iter().any(|other| other.url == source.url) {
                    bail!("{}", words.added_elsewhere);
                }
                added.push(source.clone());
                Ok(())
            });
            if let Err(error) = kept.and_then(|kept| kept) {
                list.sources.pop();
                list.names.pop();
                feeds.remove(&found.url);
                return Err(error);
            }
            (shown, feeds.get(&found.url).cloned())
        };
        // Kept once the feeds are let go (keep_feeds holds them again).
        if let Some(read) = read {
            self.keep_feeds(|kept| {
                kept.insert(found.url.clone(), read);
            });
        }
        // Its read just now is its last: no failure from before shows.
        self.failed().remove(&found.url);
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
        self.tell_changed(VIEW, None);
        self.sources_changed();
        // A round tells the status line (it may have said there were no feeds).
        self.wake();
        // In one pass: a feed's title that holds `{count}` stays as it was written.
        let mut note = ut_plugin_kit::text::fill(
            words.added,
            &[
                ("name", &shown),
                ("count", &count.to_string()),
                ("unread", &unread.to_string()),
            ],
        );
        if found.url != url {
            note.push_str(&words.found_at.replace("{url}", &found.url));
        }
        // Its filter, and `x`, now (UnifyTerm 0.20); an older UnifyTerm passes over it.
        self.manifest_again();
        if !self.can.live_manifest {
            note.push_str(words.filter_later);
        }
        Ok((source_id(&found.url), note))
    }

    /// `remove`: the form's choice, as `remove_named` takes it.
    fn remove(&self, params: &Value) -> Result<Value> {
        let name = params
            .pointer("/form/name")
            .and_then(Value::as_str)
            .unwrap_or_default();
        Ok(json!({"note": self.remove_named(name)?}))
    }

    /// A feed added in the window let go, its articles and their marks with it: the note.
    fn remove_named(&self, name: &str) -> Result<String> {
        let words = self.words;
        {
            let mut list = self.list();
            let at = list
                .names
                .iter()
                .position(|listed| *listed == name)
                .filter(|&at| list.sources[at].added)
                .with_context(|| words.not_added.replace("{name}", name))?;
            let source = list.sources.remove(at);
            let named = list.names.remove(at);
            // Kept apart first: a feed that could not be let go there stays listed here.
            if let Err(error) = self
                .added_file
                .change(|added| added.retain(|other| other.url != source.url))
            {
                list.sources.insert(at, source);
                list.names.insert(at, named);
                return Err(error);
            }
            // The names of those left stay as they were: their filters are UnifyTerm's still.
            self.feeds().remove(&source.url);
            self.keep_feeds(|kept| {
                kept.remove(&source.url);
            });
            drop(list);
            self.failed().remove(&source.url);
        }
        self.forget_gone();
        self.tell_changed(VIEW, None);
        self.sources_changed();
        self.manifest_again();
        let later = if self.can.live_manifest {
            ""
        } else {
            words.filter_later_gone
        };
        Ok(format!("{}{later}", words.removed.replace("{name}", name)))
    }

    /// Lists the feeds added as `added.json` has them now (any run adds, renames and removes):
    /// new ones after the others, those gone let go, the names of those that stay kept (a name
    /// given in another run taken). Whether the list changed.
    pub fn reload_added(&self) -> bool {
        if self.folder.is_none() {
            return false;
        }
        let kept = self.added_file.get();
        let mut list = self.list();
        let feeds = self.feeds();
        // A feed another run added is named by the title that run read (one name on both sides).
        let newest;
        let titles: &Feeds = if kept.iter().any(|added| !feeds.contains_key(&added.url)) {
            let mut file = self.feeds_file.get();
            for (url, held) in feeds.iter() {
                file.entry(url.clone()).or_insert_with(|| held.clone());
            }
            newest = file;
            &newest
        } else {
            &feeds
        };
        let before = list.clone();
        let mut fresh = List::default();
        for (source, name) in before.sources.iter().zip(&before.names) {
            if !source.added {
                fresh.sources.push(source.clone());
                fresh.names.push(name.clone());
                continue;
            }
            let Some(now) = kept.iter().find(|added| added.url == source.url) else {
                continue;
            };
            if now.name == source.name {
                fresh.sources.push(source.clone());
                fresh.names.push(name.clone());
            } else {
                let renamed = Source {
                    added: true,
                    ..now.clone()
                };
                let taken: Vec<String> = self
                    .words
                    .filters
                    .iter()
                    .map(|&word| word.to_owned())
                    .chain(fresh.names.iter().cloned())
                    .collect();
                fresh.names.push(name_for(&renamed, titles, &taken));
                fresh.sources.push(renamed);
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
                fresh.names.push(name_for(&source, titles, &taken));
                fresh.sources.push(source);
            }
        }
        let changed = fresh.sources != before.sources || fresh.names != before.names;
        *list = fresh;
        changed
    }

    /// What another run changed in the shared files, taken in before answering: the feeds
    /// added, removed or renamed (the window's filters and the feeds view told), and the marks.
    fn take_others(&self) {
        if self.reload_added() {
            // What the other run read of a feed it added is shown now; the round reads it too.
            if self.person_acts() {
                *self.feeds() = self.feeds_file.get();
            }
            self.wake();
            self.tell_changed(VIEW, None);
            self.sources_changed();
            self.manifest_again();
        }
        self.marks_again();
    }

    fn failed(&self) -> MutexGuard<'_, std::collections::HashMap<String, String>> {
        self.failed.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Tells UnifyTerm 0.21 the sources view is to be read again: a feed added, removed, renamed
    /// or read.
    fn sources_changed(&self) {
        if self.can.components && self.watches() {
            self.peer.changed(SOURCES, None);
        }
    }

    /// `sources/*` of the feeds view (UnifyTerm 0.21).
    fn sources_asked(&self, method: &str, params: &Value) -> Result<Value> {
        let asked = Asked::read(params)?;
        if asked.view != SOURCES {
            bail!("no sources view {:?}", asked.view);
        }
        match method {
            "sources/list" => Ok(sources::listed(&self.entries(), &self.proposed())),
            "sources/add" => {
                let (id, note) = self.add_feed(asked.text("url"), asked.text("name"))?;
                // Taken from a proposal (0.22): it is let go once the feed is added.
                if let (Some(proposal), Some(proposals)) = (&asked.proposal, &self.proposals) {
                    proposals.remove(SOURCES, proposal)?;
                    self.sources_changed();
                }
                Ok(json!({"id": id, "note": note}))
            }
            "sources/propose" => Ok(json!({"id": self.propose(&asked)?})),
            "sources/decline" => {
                let proposals = self.proposals.as_ref().context("no folder")?;
                if !proposals.remove(SOURCES, asked.id()?)? {
                    return Err(self.gone());
                }
                self.sources_changed();
                Ok(json!({"note": self.words.declined}))
            }
            "sources/update" => Ok(json!({"note": self.rename(asked.id()?, asked.text("name"))?})),
            "sources/remove" => {
                let name = self.name_by_id(asked.id()?)?;
                Ok(json!({"note": self.remove_named(&name)?}))
            }
            other => bail!("no method {other:?}"),
        }
    }

    /// The feeds agents proposed, waiting for the person.
    fn proposed(&self) -> Vec<sources::Proposal> {
        self.proposals
            .as_ref()
            .map(|proposals| proposals.of(SOURCES))
            .unwrap_or_default()
    }

    /// `sources/propose` (0.22, asked of the run for agents): a feed an agent proposes, checked as
    /// an add is but not read (the person's add reads it), kept for the person: its id. A
    /// refusal's words go to the agent as they are.
    fn propose(&self, asked: &Asked) -> Result<String> {
        let words = self.words;
        let proposals = self.proposals.as_ref().context("no folder")?;
        // The window's run may have added feeds since this run started (named by their titles).
        if self.for_tools {
            tools::reload_kept(self);
        }
        let url = asked.text("url");
        let name = one_line(asked.text("name"));
        if !feeds::is_web(url) {
            bail!("{}", words.not_web);
        }
        if let Some(taken) = self.taken(url) {
            bail!("{taken}");
        }
        let waiting = proposals.of(SOURCES);
        if waiting
            .iter()
            .any(|proposal| proposal.fields.get("url").is_some_and(|other| other == url))
        {
            bail!("{}", words.already_proposed);
        }
        if !name.is_empty()
            && (words.filters.contains(&name.as_str())
                || self.list().names.contains(&name)
                || waiting
                    .iter()
                    .any(|proposal| proposal.fields.get("name") == Some(&name)))
        {
            bail!("{}", words.name_taken.replace("{name}", &name));
        }
        let mut fields = std::collections::BTreeMap::from([("url".to_owned(), url.to_owned())]);
        if !name.is_empty() {
            fields.insert("name".to_owned(), name);
        }
        let by = if asked.by.is_empty() {
            words.an_agent.to_owned()
        } else {
            asked.by.clone()
        };
        proposals
            .add(SOURCES, fields, &by)?
            .with_context(|| words.too_many_proposals)
    }

    /// The window's run tells the person of each feed an agent proposed (the run for agents keeps
    /// them), and lists the feeds again.
    fn watch_proposals(&self) {
        let Some(proposals) = self.proposals.clone() else {
            return;
        };
        if !self.can.made_tools {
            return;
        }
        let peer = self.peer.clone();
        let words = self.words;
        proposals.watch(PROPOSALS_EVERY, move |view, proposal| {
            peer.changed(view, None);
            peer.notify(
                "notify",
                &json!({"view": view,
                        "title": words.proposed.replace("{by}", &one_line(&proposal.by)),
                        "body": one_line(proposal.fields.get("url").map_or("", String::as_str))}),
            );
        });
    }

    /// Every feed as the sources view shows it: its address and name, where it is from, how its
    /// last read went, when, and how many articles are kept.
    fn entries(&self) -> Vec<Entry> {
        let words = self.words;
        let list = self.list().clone();
        let failed = self.failed().clone();
        let feeds = self.feeds();
        list.sources
            .iter()
            .zip(&list.names)
            .map(|(source, name)| {
                let kept = feeds.get(&source.url);
                let state = match (failed.get(&source.url), kept) {
                    (Some(why), _) => (ut_plugin_kit::text::shortened(why, 200), "wrong"),
                    (None, Some(_)) => (words.state_fine.to_owned(), "fine"),
                    (None, None) => (words.state_waiting.to_owned(), "waiting"),
                };
                Entry {
                    id: source_id(&source.url),
                    fields: vec![
                        ("url".to_owned(), FieldValue::Text(source.url.clone())),
                        ("name".to_owned(), FieldValue::Text(name.clone())),
                    ],
                    from: if source.added {
                        sources::From::Here
                    } else {
                        sources::From::Settings
                    },
                    state: Some(state),
                    read: kept.and_then(|kept| kept.read),
                    count: kept.map(|kept| u64::try_from(kept.articles.len()).unwrap_or(u64::MAX)),
                }
            })
            .collect()
    }

    /// The name of the feed whose id is `id`.
    fn name_by_id(&self, id: &str) -> Result<String> {
        let list = self.list();
        list.sources
            .iter()
            .position(|source| source_id(&source.url) == id)
            .map(|at| list.names[at].clone())
            .ok_or_else(|| self.gone())
    }

    /// The refusal when the entry asked for is gone (removed since it was listed): the list
    /// is read again, so the person sees what is there.
    fn gone(&self) -> anyhow::Error {
        self.sources_changed();
        anyhow::anyhow!("{}", self.words.gone)
    }

    /// A feed added here given another name (none: its own title): the note.
    fn rename(&self, id: &str, name: &str) -> Result<String> {
        let words = self.words;
        let name = one_line(name.trim());
        let shown = {
            let mut list = self.list();
            let at = list
                .sources
                .iter()
                .position(|source| source_id(&source.url) == id)
                .ok_or_else(|| self.gone())?;
            if !list.sources[at].added {
                bail!("{}", words.in_settings_only);
            }
            let others: Vec<String> = words
                .filters
                .iter()
                .map(|&word| word.to_owned())
                .chain(
                    list.names
                        .iter()
                        .enumerate()
                        .filter(|(index, _)| *index != at)
                        .map(|(_, named)| named.clone()),
                )
                .collect();
            if !name.is_empty() && others.contains(&name) {
                bail!("{}", words.name_taken.replace("{name}", &name));
            }
            let before = (list.sources[at].clone(), list.names[at].clone());
            list.sources[at].name = (!name.is_empty()).then(|| name.clone());
            let shown = name_for(&list.sources[at], &self.feeds(), &others);
            list.names[at].clone_from(&shown);
            let url = list.sources[at].url.clone();
            let given = list.sources[at].name.clone();
            let kept = self.added_file.change(|added| {
                let one = added
                    .iter_mut()
                    .find(|other| other.url == url)
                    .with_context(|| words.gone)?;
                one.name.clone_from(&given);
                Ok(())
            });
            if let Err(error) = kept.and_then(|kept| kept) {
                (list.sources[at], list.names[at]) = before;
                return Err(error);
            }
            shown
        };
        self.tell_changed(VIEW, None);
        self.sources_changed();
        // Its filter's new name (0.20).
        self.manifest_again();
        Ok(words.renamed.replace("{name}", &shown))
    }

    /// Drops the marks (read, starred) of articles no longer kept, and tells the count.
    fn forget_gone(&self) {
        let present: std::collections::HashSet<String> = self
            .articles()
            .into_iter()
            .map(|article| article.id)
            .collect();
        let gone = {
            let marks = self.read();
            marks
                .read
                .iter()
                .chain(&marks.starred)
                .any(|id| !present.contains(id))
        };
        if gone {
            self.change_marks(|marks| {
                marks.read.retain(|id| present.contains(id));
                marks.starred.retain(|id| present.contains(id));
            });
        }
        self.badge(&self.read());
    }

    /// Changes `feeds.json` on the newest file (what another run read meanwhile stays) and holds
    /// the result. Not kept (no lock in time, a write failed): said, and held as it was.
    fn keep_feeds(&self, change: impl FnOnce(&mut Feeds)) {
        match self.feeds_file.change(|kept| {
            change(kept);
            kept.clone()
        }) {
            Ok(newest) => *self.feeds() = newest,
            Err(error) => eprintln!("rss: keeping the feeds: {error:#}"),
        }
    }

    /// What a read of every feed gave, taken into the feeds kept (on the newest file), with why
    /// each failed: the new articles' ids (none of a feed's first read) and the failures said.
    pub fn take_fetched(&self, fetched: Vec<(String, Fetched)>) -> (Vec<String>, Vec<String>) {
        let mut failed: Vec<String> = Vec::new();
        let mut new: Vec<String> = Vec::new();
        // Each feed's last read: why it failed, or none.
        let mut how: Vec<(String, Option<String>)> = Vec::new();
        let now = chrono::Utc::now().timestamp_millis();
        let keep = self.settings.keep;
        {
            // The list held too: a feed added or removed meanwhile is kept, or let go, whole.
            let list = self.list();
            self.keep_feeds(|feeds| {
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
                            kept.read = Some(now);
                            how.push((url.clone(), None));
                            let added = feeds::merge(kept, title, articles, keep);
                            // A feed's first articles are what it has, not news.
                            if !first {
                                new.extend(added);
                            }
                        }
                        Ok(None) => {
                            if let Some(kept) = feeds.get_mut(&url) {
                                kept.read = Some(now);
                            }
                            how.push((url, None));
                        }
                        Err(error) => {
                            failed.push(format!("{url}: {error:#}"));
                            how.push((url, Some(format!("{error:#}"))));
                        }
                    }
                }
                feeds.retain(|url, _| list.sources.iter().any(|source| &source.url == url));
            });
        }
        let mut why = self.failed();
        for (url, failure) in how {
            match failure {
                Some(failure) => why.insert(url, failure),
                None => why.remove(&url),
            };
        }
        (new, failed)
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
        let words = self.words;
        let threads: Vec<_> = marks
            .into_iter()
            .map(|(url, before)| {
                let fetcher = fetcher.clone();
                std::thread::spawn(move || {
                    let now = chrono::Utc::now().timestamp_millis();
                    let got = fetcher.get(&url, &before).and_then(|got| match got {
                        Got::Same => Ok(None),
                        Got::New { body, marks } => {
                            let (title, articles) = feeds::parse(&url, &body, now)
                                .map_err(|why| anyhow::anyhow!("{}: {why}", words.no_feed_here))?;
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
            // A feed added (here or by another run) lists one where there was none.
            self.take_others();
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
        let (new, failed) = self.take_fetched(fetched);
        self.forget_gone();
        self.tell_changed(VIEW, None);
        self.sources_changed();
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

    /// For the web page: feeds read when asked (what is read kept for every run), the feeds
    /// and the marks shared, nothing told.
    fn knows_web(&self) -> bool {
        true
    }

    fn answer(&self, method: &str, params: &Value) -> std::result::Result<Value, Refusal> {
        // Started for agents (UnifyTerm 0.22's `rss_read`) or the web page: what is kept now,
        // read again when it is old. The window's: what another run changed.
        if self.hello.reads_when_asked() && matches!(method, "items/list" | "thread/get") {
            tools::fresh(self, false)?;
        } else if self.hello.person_acts()
            && matches!(
                method,
                "items/list" | "thread/get" | "action/run" | "sources/list"
            )
        {
            self.take_others();
        }
        match method {
            "items/list" => Ok(self.items(params)),
            "thread/get" => Ok(self.thread(params)?),
            "action/run" => Ok(self.action(params)?),
            "tool/call" => Ok(tools::call(self, params)),
            method @ ("sources/list" | "sources/add" | "sources/update" | "sources/remove"
            | "sources/propose" | "sources/decline") => Ok(self.sources_asked(method, params)?),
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
        self.watch_proposals();
        std::thread::spawn(move || self.sync(&woken));
    }
}

fn main() {
    rpc::serve("rss", Rss::greeted);
}

/// Words as HTML text or an attribute's value: `&`, `<`, `>` and `"` written as entities.
fn escape_html(words: &str) -> String {
    let mut escaped = String::with_capacity(words.len());
    for char in words.chars() {
        match char {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '"' => escaped.push_str("&quot;"),
            other => escaped.push(other),
        }
    }
    escaped
}

/// A feed's id in the sources view: steady across runs, from its address.
fn source_id(url: &str) -> String {
    feeds::id_of(url, "")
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
