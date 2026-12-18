//! UnifyTerm's gsc plugin: Google Search Console in one window, read only. Signed in as a service
//! account of the person's own Google Cloud project (its JSON key a UnifyTerm secret), it shows
//! each property's clicks, impressions, CTR and position against the period before, its searches
//! and pages, its sitemaps, and a page's index state on asking. It changes nothing at Google: the
//! token's scope is read only. The design: `docs/design-gsc.md`.

mod google;
mod model;
mod tools;
mod view;
mod words;

use std::collections::{BTreeMap, HashMap};
use std::fmt::Write as _;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result, anyhow, bail};
use serde_json::{Value, json};
use ut_plugin_kit::kept::Kept as KeptFile;
use ut_plugin_kit::rpc::{self, Hello, Peer, Refusal, StartedFor};
use ut_plugin_kit::sources::{self, Asked, Entry, FieldValue};
use ut_plugin_kit::text::{by_count, fill, one_line};

use crate::google::{Google, Key, Query, Row, Site, Token};
use crate::model::{KeyRead, Period, Property};
use crate::view::Named;
use crate::words::Words;

const KEYS: &str = "keys";
const SITES: &str = "sites";
const QUERIES: &str = "queries";
const PAGES: &str = "pages";
const SITEMAPS: &str = "sitemaps";
const SEP: char = '\u{1f}';
/// The keys added in the window: each one's name and its secret's.
const KEYS_FILE: &str = "keys.json";
/// The most requests read in the background at once (one property each).
const AT_ONCE: usize = 8;
/// The most properties read of a key.
const PROPERTIES_MOST: usize = 50;
const PERIOD_DEFAULT: u64 = 28;
/// Google keeps 16 months (at least 485 days): the most days one query covers.
const DAYS_MOST: u64 = 480;
/// The period and the one before it both within what Google keeps.
const PERIOD_MOST: u64 = DAYS_MOST / 2;
const REFRESH_DEFAULT: u64 = 3600;
const REFRESH_LEAST: u64 = 600;
const REFRESH_MOST: u64 = 86_400;
const SECRET_WITHIN: Duration = Duration::from_secs(5);
const OPEN_WITHIN: Duration = Duration::from_secs(10);
/// Answers asked for on the person's demand (a search's pages, a page's days) kept until the next
/// read; at most so many.
const ASKED_MOST: usize = 64;

/// "3 properties", or "50 of 73 properties" when a key lists more than are read.
fn properties_text(words: &Words, read: usize, listed: usize) -> String {
    let word = by_count(listed.max(read), words.property_one, words.properties_many);
    if listed > read {
        fill(
            words.read_of,
            &[
                ("read", &read.to_string()),
                ("listed", &listed.to_string()),
                ("properties", word),
            ],
        )
    } else {
        format!("{read} {word}")
    }
}

fn guard<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn now_millis() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

/// A key added in the window: its name and the name of the UnifyTerm secret that holds it.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Kept {
    pub name: String,
    pub secret: String,
}

pub struct Plugin {
    words: &'static Words,
    peer: Peer,
    hello: Hello,
    folder: Option<PathBuf>,
    google: std::result::Result<Google, String>,
    period: u64,
    refresh: Duration,
    /// The keys added, kept in the folder and shared with the other runs.
    keys: KeptFile<Vec<Kept>>,
    reads: Mutex<BTreeMap<String, KeyRead>>,
    /// Tokens by key name and secret.
    tokens: Mutex<HashMap<(String, String), Token>>,
    /// Answers asked for since the last read, by what was asked.
    asked: Mutex<HashMap<String, std::result::Result<Vec<Row>, String>>>,
    /// Pages inspected: what Google said, by page id.
    inspected: Mutex<HashMap<String, String>>,
    /// One read at a time.
    reading: Mutex<()>,
    wake: Mutex<Option<Sender<()>>>,
}

impl Plugin {
    fn greeted(hello: &Hello, peer: Peer) -> Self {
        let words = Words::of(hello.chinese());
        let folder = hello.data_dir.clone();
        let keys = KeptFile::new(folder.as_ref().map(|dir| dir.join(KEYS_FILE)));
        let user_agent = format!("unifyterm-gsc/{}", env!("CARGO_PKG_VERSION"));
        Self {
            words,
            peer,
            folder,
            google: Google::new(hello.proxy.as_deref(), &user_agent, words)
                .map_err(|error| format!("{error:#}")),
            period: hello.number("period", PERIOD_DEFAULT, 1, PERIOD_MOST),
            refresh: Duration::from_secs(hello.number(
                "refresh_seconds",
                REFRESH_DEFAULT,
                REFRESH_LEAST,
                REFRESH_MOST,
            )),
            keys,
            reads: Mutex::new(BTreeMap::new()),
            tokens: Mutex::new(HashMap::new()),
            asked: Mutex::new(HashMap::new()),
            inspected: Mutex::new(HashMap::new()),
            reading: Mutex::new(()),
            wake: Mutex::new(None),
            hello: hello.clone(),
        }
    }

    /// The window's run: it reads in rounds and tells the window. Every other run (agents, the
    /// web page) reads when asked and tells nothing.
    fn watches(&self) -> bool {
        !self.hello.reads_when_asked()
    }

    fn google(&self) -> Result<&Google> {
        self.google.as_ref().map_err(|error| anyhow!("{error}"))
    }

    /// The keys, as the newest file has them (another run's too).
    fn keys(&self) -> Vec<Kept> {
        self.keys.get()
    }

    /// What was read of each key, by name.
    pub fn reads(&self) -> BTreeMap<String, KeyRead> {
        guard(&self.reads).clone()
    }

    /// A property as read, with its key's read.
    pub fn property(&self, key: &str, site: &str) -> Option<(KeyRead, Property)> {
        let reads = guard(&self.reads);
        let read = reads.get(key)?;
        let property = read
            .properties
            .iter()
            .find(|one| one.site.url == site)?
            .clone();
        Some((read.clone(), property))
    }

    // ---- Google ----

    /// The JSON key `kept` names, from UnifyTerm's secrets.
    fn key_of(&self, kept: &Kept) -> Result<Key> {
        let words = self.words;
        let json = match self.peer.secret(&kept.secret, SECRET_WITHIN) {
            Ok(Some(json)) => json,
            Ok(None) => bail!("{}", words.secret_gone),
            Err(error) => bail!("{}: {error:#}", words.secret_unread),
        };
        Key::read(&json, words)
    }

    /// A token for `kept`: the one Google gave, while it lasts.
    fn token(&self, kept: &Kept) -> Result<Token> {
        let id = (kept.name.clone(), kept.secret.clone());
        if let Some(token) = guard(&self.tokens)
            .get(&id)
            .filter(|token| token.until > Instant::now())
        {
            return Ok(token.clone());
        }
        let key = self.key_of(kept)?;
        // Google's answer refusing the key says so; no answer is not a refusal.
        let token = self.google()?.token(&key).map_err(|error| {
            if error.is::<google::Unanswered>() {
                error
            } else {
                anyhow!(
                    "{} ({error:#})",
                    fill(self.words.refused, &[("email", &key.email)])
                )
            }
        })?;
        guard(&self.tokens).insert(id, token.clone());
        Ok(token)
    }

    fn kept(&self, name: &str) -> Result<Kept> {
        self.keys()
            .into_iter()
            .find(|one| one.name == name)
            .with_context(|| self.words.gone)
    }

    /// Reads every key, one after another; each one's properties [`AT_ONCE`] at a time.
    fn read_all(&self) {
        let _one = guard(&self.reading);
        let keys = self.keys();
        let before = self.reads();
        let mut reads = BTreeMap::new();
        for kept in &keys {
            reads.insert(
                kept.name.clone(),
                self.read_key(kept, before.get(&kept.name)),
            );
        }
        // A key removed while it was read is not put back: kept now is checked under the lock
        // that removing takes after it drops the key.
        let mut stored = guard(&self.reads);
        let kept: Vec<String> = self.keys().into_iter().map(|one| one.name).collect();
        reads.retain(|name, _| kept.contains(name));
        *stored = reads;
        drop(stored);
        guard(&self.asked).clear();
    }

    /// A run that does not watch (agents, the web page): reads when a key was never read, or
    /// not within `refresh_seconds`.
    pub fn read_if_old(&self) {
        if self.watches() {
            return;
        }
        let fresh = i64::try_from(self.refresh.as_millis()).unwrap_or(i64::MAX);
        let now = now_millis();
        let names: Vec<String> = self.keys().into_iter().map(|one| one.name).collect();
        let old = {
            let reads = guard(&self.reads);
            names
                .iter()
                .any(|name| reads.get(name).is_none_or(|read| now - read.at >= fresh))
        };
        if old {
            self.read_all();
        }
    }

    /// Reads one key. What failed keeps what was read before (`last`), with why it is not
    /// new: a moment's failure does not empty the window until the next read.
    fn read_key(&self, kept: &Kept, last: Option<&KeyRead>) -> KeyRead {
        let at = now_millis();
        let failed = |error: anyhow::Error| KeyRead {
            at,
            error: Some(one_line(&format!("{error:#}"))),
            ..last.cloned().unwrap_or_default()
        };
        let (google, token) = match self
            .google()
            .and_then(|google| Ok((google, self.token(kept)?)))
        {
            Ok(both) => both,
            Err(error) => return failed(error),
        };
        let mut sites = match google.sites(&token) {
            Ok(sites) => sites,
            Err(error) => return failed(error),
        };
        let listed = sites.len();
        sites.truncate(PROPERTIES_MOST);
        let (now, before) = Period::of(model::google_today(), self.period);
        let mut properties: Vec<Property> = Vec::new();
        let token = &token;
        for chunk in sites.chunks(AT_ONCE) {
            let read: Vec<Property> = std::thread::scope(|scope| {
                let started: Vec<_> = chunk
                    .iter()
                    .map(|site| {
                        let was = last.and_then(|last| {
                            last.properties.iter().find(|one| one.site.url == site.url)
                        });
                        scope.spawn(move || read_property(google, token, site, (now, before), was))
                    })
                    .collect();
                started
                    .into_iter()
                    .zip(chunk)
                    .map(|(thread, site)| {
                        thread.join().unwrap_or_else(|_| Property {
                            site: site.clone(),
                            error: Some("the read stopped".to_owned()),
                            ..Property::default()
                        })
                    })
                    .collect()
            });
            properties.extend(read);
        }
        KeyRead {
            at,
            now: Some(now),
            before: Some(before),
            properties,
            listed,
            error: None,
        }
    }

    /// A query asked on the person's demand: kept until the next read.
    pub fn asked_query(&self, key: &str, site: &str, query: &Query) -> Result<Vec<Row>> {
        let id = format!("{key}{SEP}{site}{SEP}{query:?}");
        if let Some(answer) = guard(&self.asked).get(&id) {
            return answer.clone().map_err(|error| anyhow!("{error}"));
        }
        let answer = self
            .kept(key)
            .and_then(|kept| self.token(&kept))
            .and_then(|token| self.google()?.query(&token, site, query))
            .map_err(|error| one_line(&format!("{error:#}")));
        {
            let mut asked = guard(&self.asked);
            if asked.len() >= ASKED_MOST {
                asked.clear();
            }
            asked.insert(id, answer.clone());
        }
        answer.map_err(|error| anyhow!("{error}"))
    }

    /// Rows of `dimension` for what `filter` names, over the period.
    pub fn asked_rows(
        &self,
        key: &str,
        site: &str,
        read: &KeyRead,
        dimension: &str,
        filter: (&str, &str),
    ) -> Result<Vec<Row>> {
        let now = read.now.context(self.words.gone)?;
        self.asked_query(
            key,
            site,
            &Query {
                start: now.start,
                end: now.end,
                dimensions: vec![dimension.to_owned()],
                filter: Some((filter.0.to_owned(), filter.1.to_owned())),
                rows: google::ROWS_MOST,
            },
        )
    }

    /// Each day of both periods for what `dimension` equal to `name` names.
    pub fn days_of(
        &self,
        key: &str,
        site: &str,
        read: &KeyRead,
        dimension: &str,
        name: &str,
    ) -> Result<Vec<Row>> {
        let (Some(now), Some(before)) = (read.now, read.before) else {
            bail!("{}", self.words.gone);
        };
        self.asked_query(
            key,
            site,
            &Query {
                start: before.start,
                end: now.end,
                dimensions: vec!["date".to_owned()],
                filter: Some((dimension.to_owned(), name.to_owned())),
                rows: google::ROWS_MOST,
            },
        )
    }

    /// What Google said of a page inspected, as details' lines.
    pub fn inspected(&self, key: &str, site: &str, page: &str) -> Option<String> {
        guard(&self.inspected)
            .get(&format!("{key}{SEP}{site}{SEP}{page}"))
            .cloned()
    }

    // ---- The window ----

    /// Tells UnifyTerm the views changed and says how it is in the status line.
    fn told(&self) {
        if !self.watches() {
            return;
        }
        for view in [KEYS, SITES, QUERIES, PAGES, SITEMAPS] {
            self.peer.changed(view, None);
        }
        let (line, tone) = self.status_line();
        self.peer.status(&line, tone);
    }

    fn status_line(&self) -> (String, &'static str) {
        let words = self.words;
        let reads = self.reads();
        if reads.is_empty() {
            return (words.no_keys.to_owned(), "waiting");
        }
        let properties: Vec<&Property> = reads.values().flat_map(|read| &read.properties).collect();
        let listed: usize = reads
            .values()
            .map(|read| read.listed.max(read.properties.len()))
            .sum();
        let mut line = properties_text(words, properties.len(), listed);
        let now: f64 = properties.iter().map(|one| one.now.clicks).sum();
        let before: f64 = properties.iter().map(|one| one.before.clicks).sum();
        #[allow(clippy::cast_possible_truncation)]
        let clicks = now.round() as i64;
        let _ = write!(line, " · {clicks} {}", words.clicks_word);
        if let Some(change) = model::change(now, before) {
            let _ = write!(line, " ({})", model::change_tag(Some(change), "").0);
        }
        let errors: u64 = properties.iter().map(|one| one.sitemap_errors()).sum();
        if errors > 0 {
            let errors_count = usize::try_from(errors).unwrap_or(usize::MAX);
            let _ = write!(
                line,
                " · {errors} {}",
                by_count(
                    errors_count,
                    words.sitemap_error_one,
                    words.sitemap_errors_many
                )
            );
        }
        let failed = reads.values().filter(|read| read.error.is_some()).count();
        if failed > 0 {
            let _ = write!(
                line,
                " · {failed} {}",
                by_count(failed, words.key_failed_one, words.keys_failed_many)
            );
        }
        (line, if failed > 0 { "wrong" } else { "fine" })
    }

    fn wake(&self) {
        if let Some(wake) = guard(&self.wake).as_ref() {
            let _ = wake.send(());
        }
    }

    /// Reads again soon: the window's rounds woken, else (no rounds) now.
    fn read_soon(&self) {
        if self.watches() {
            self.wake();
        } else {
            self.read_all();
        }
    }

    fn watch(&self, woken: &Receiver<()>) {
        if let Err(why) = &self.google {
            self.peer.status(why, "wrong");
            return;
        }
        loop {
            if !self.keys().is_empty() {
                self.peer.status(self.words.reading, "waiting");
            }
            self.read_all();
            self.told();
            match woken.recv_timeout(self.refresh) {
                Ok(()) | Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
            while woken.try_recv().is_ok() {}
        }
    }

    // ---- Actions ----

    fn act(&self, params: &Value) -> Result<Value> {
        let words = self.words;
        let action = rpc::text(params, "action")?;
        let item = params
            .get("item")
            .and_then(Value::as_str)
            .unwrap_or_default();
        match action {
            "read" => {
                self.read_soon();
                Ok(json!({"note": words.reading}))
            }
            "open" => {
                let url = match view::named(item).with_context(|| words.on_a_row)? {
                    Named::Property(_, site) => format!(
                        "https://search.google.com/search-console?resource_id={}",
                        google::encoded(site)
                    ),
                    Named::Search(_, _, search) => format!(
                        "https://www.google.com/search?q={}",
                        google::encoded(search)
                    ),
                    Named::Page(_, _, page) | Named::Sitemap(_, _, page) => page.to_owned(),
                    Named::Key(_) => bail!("{}", words.on_a_row),
                };
                self.peer.open(&url, OPEN_WITHIN)?;
                Ok(json!({}))
            }
            "inspect" => {
                let Some(Named::Page(key, site, page)) = view::named(item) else {
                    bail!("{}", words.on_a_page);
                };
                let kept = self.kept(key)?;
                let token = self.token(&kept)?;
                let language = if self.hello.chinese() {
                    "zh-CN"
                } else {
                    "en-US"
                };
                let result = self.google()?.inspect(&token, site, page, language)?;
                let (note, lines) = inspection(words, &result);
                guard(&self.inspected).insert(format!("{key}{SEP}{site}{SEP}{page}"), lines);
                if self.watches() {
                    self.peer.changed(PAGES, Some(&[item.to_owned()]));
                }
                Ok(json!({"note": note}))
            }
            other => bail!("no action {other:?}"),
        }
    }

    // ---- The keys (sources) ----

    fn sources_asked(&self, method: &str, params: &Value) -> Result<Value> {
        let words = self.words;
        let asked = Asked::read(params)?;
        if asked.view != KEYS {
            bail!("no sources view {:?}", asked.view);
        }
        match method {
            "sources/list" => Ok(sources::listed(&self.entries(), &[])),
            "sources/add" => {
                let name = one_line(asked.text("name"));
                if name.is_empty() {
                    bail!("{}", words.name_needed);
                }
                if self.keys().iter().any(|one| one.name == name) {
                    bail!("{}", words.taken);
                }
                let Some(FieldValue::Secret(secret)) = asked.fields.get("key") else {
                    bail!("{}", words.key_needed);
                };
                let kept = Kept {
                    name: name.clone(),
                    secret: secret.clone(),
                };
                let sites = self.tried(&kept)?;
                // On the newest file: a name another run took meanwhile is refused.
                self.change_keys(|keys| {
                    if keys.iter().any(|one| one.name == name) {
                        bail!("{}", words.taken);
                    }
                    keys.push(kept);
                    Ok(())
                })?;
                self.read_soon();
                Ok(json!({"id": name, "note": self.found_note(&sites)}))
            }
            "sources/update" => {
                let id = asked.id()?.to_owned();
                let Some(FieldValue::Secret(secret)) = asked.fields.get("key") else {
                    return Ok(json!({"note": words.changed}));
                };
                let kept = Kept {
                    name: id.clone(),
                    secret: secret.clone(),
                };
                let sites = self.tried(&kept)?;
                self.change_keys(|keys| {
                    let one = keys
                        .iter_mut()
                        .find(|one| one.name == id)
                        .with_context(|| words.gone)?;
                    *one = kept;
                    Ok(())
                })?;
                guard(&self.tokens).retain(|(name, kept), _| *name != id || *kept == *secret);
                self.read_soon();
                Ok(json!({"note": self.found_note(&sites)}))
            }
            "sources/remove" => {
                let id = asked.id()?.to_owned();
                self.change_keys(|keys| {
                    let before = keys.len();
                    keys.retain(|one| one.name != id);
                    if keys.len() == before {
                        bail!("{}", words.gone);
                    }
                    Ok(())
                })?;
                guard(&self.tokens).retain(|(name, _), _| *name != id);
                guard(&self.reads).remove(&id);
                self.told();
                Ok(json!({"note": words.removed}))
            }
            other => bail!("no method {other:?}"),
        }
    }

    /// A key tried before it is kept: a token, and its properties. Refused with Google's words.
    fn tried(&self, kept: &Kept) -> Result<Vec<Site>> {
        let token = self.token(kept)?;
        self.google()?.sites(&token)
    }

    fn found_note(&self, sites: &[Site]) -> String {
        let words = self.words;
        let count = sites.len();
        let mut note = fill(
            words.added,
            &[(
                "count",
                &format!(
                    "{count} {}",
                    by_count(count, words.property_one, words.properties_many)
                ),
            )],
        );
        if count == 0 {
            let _ = write!(note, " · {}", words.add_the_email);
        }
        note
    }

    /// The keys changed by `change` on the newest file (what another run changed meanwhile
    /// stays).
    fn change_keys(&self, change: impl FnOnce(&mut Vec<Kept>) -> Result<()>) -> Result<()> {
        self.folder.as_ref().with_context(|| self.words.no_folder)?;
        self.keys.change(change)?
    }

    fn entries(&self) -> Vec<Entry> {
        let words = self.words;
        let reads = self.reads();
        self.keys()
            .into_iter()
            .map(|kept| {
                let read = reads.get(&kept.name);
                let state = match (read, read.and_then(|read| read.error.as_ref())) {
                    (None, _) => (words.not_read_yet.to_owned(), "waiting"),
                    (Some(_), Some(error)) => (error.clone(), "wrong"),
                    (Some(read), None) => (
                        properties_text(words, read.properties.len(), read.listed),
                        "fine",
                    ),
                };
                Entry {
                    id: kept.name.clone(),
                    fields: vec![
                        ("name".to_owned(), FieldValue::Text(kept.name.clone())),
                        ("key".to_owned(), FieldValue::Secret(kept.secret.clone())),
                    ],
                    from: sources::From::Here,
                    state: Some(state),
                    read: read.map(|read| read.at),
                    count: read.map(|read| read.properties.len() as u64),
                }
            })
            .collect()
    }
}

/// Reads one property: its numbers now and before, its days, searches, pages, countries,
/// devices and sitemaps. A part that fails is kept as it was read last (`last`), the first
/// failure said; the rest is new. So a moment's failure empties nothing, and a part that always
/// fails does not keep the others from being read again.
fn read_property(
    google: &Google,
    token: &Token,
    site: &Site,
    (now, before): (Period, Period),
    last: Option<&Property>,
) -> Property {
    let mut first_error: Option<String> = None;
    let mut failed = |error: anyhow::Error| {
        first_error.get_or_insert_with(|| one_line(&format!("{error:#}")));
    };
    let mut asked = |period: Period, dimensions: &[&str], start: Option<Period>| {
        let query = Query {
            start: start.map_or(period.start, |from| from.start),
            end: period.end,
            dimensions: dimensions.iter().map(|one| (*one).to_owned()).collect(),
            filter: None,
            rows: google::ROWS_MOST,
        };
        google
            .query(token, &site.url, &query)
            .map_err(&mut failed)
            .ok()
    };
    let total = |rows: Vec<Row>| rows.first().map(|row| row.numbers).unwrap_or_default();
    let totals_now = asked(now, &[], None).map(total);
    let totals_before = asked(before, &[], None).map(total);
    let days = asked(now, &["date"], Some(before)).map(|rows| view::days_of(&rows));
    let ranked =
        |now: Option<Vec<Row>>, before: Option<Vec<Row>>| Some(model::ranked(&now?, &before?));
    let queries = ranked(
        asked(now, &["query"], None),
        asked(before, &["query"], None),
    );
    let pages = ranked(asked(now, &["page"], None), asked(before, &["page"], None));
    let countries = ranked(asked(now, &["country"], None), Some(Vec::new()));
    let devices = ranked(asked(now, &["device"], None), Some(Vec::new()));
    let sitemaps = google.sitemaps(token, &site.url).map_err(&mut failed).ok();
    let was = last.cloned().unwrap_or_default();
    Property {
        site: site.clone(),
        now: totals_now.unwrap_or(was.now),
        before: totals_before.unwrap_or(was.before),
        days: days.unwrap_or(was.days),
        queries: queries.unwrap_or(was.queries),
        pages: pages.unwrap_or(was.pages),
        countries: countries.unwrap_or(was.countries),
        devices: devices.unwrap_or(was.devices),
        sitemaps: sitemaps.unwrap_or(was.sitemaps),
        error: first_error,
    }
}
/// What an inspection says: a note (the verdict and coverage) and the details' lines.
fn inspection(words: &Words, result: &Value) -> (String, String) {
    let text = |value: &Value, name: &str| {
        value
            .get(name)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned()
    };
    let index = result.get("indexStatusResult").cloned().unwrap_or_default();
    let verdict = text(&index, "verdict");
    let coverage = text(&index, "coverageState");
    let note = fill(
        words.inspected_note,
        &[("verdict", &verdict), ("coverage", &coverage)],
    );
    let mut lines = format!("{}\n", words.index_state);
    for (label, name) in [
        (words.verdict, "verdict"),
        (words.coverage, "coverageState"),
        (words.indexing, "indexingState"),
        (words.robots, "robotsTxtState"),
        (words.fetch, "pageFetchState"),
        (words.crawled_as, "crawledAs"),
        (words.last_crawl, "lastCrawlTime"),
        (words.google_canonical, "googleCanonical"),
        (words.user_canonical, "userCanonical"),
    ] {
        let value = text(&index, name);
        if !value.is_empty() {
            let _ = writeln!(lines, "  {label}: {value}");
        }
    }
    if let Some(mobile) = result.get("mobileUsabilityResult") {
        let value = text(mobile, "verdict");
        if !value.is_empty() {
            let _ = writeln!(lines, "  {}: {value}", words.mobile);
        }
    }
    let link = text(result, "inspectionResultLink");
    if !link.is_empty() {
        let _ = writeln!(lines, "  {}: {link}", words.in_console);
    }
    (note, lines)
}

/// The plugin as the protocol's loop holds it: shared with the reading thread.
struct Shared(Arc<Plugin>);

impl rpc::Plugin for Shared {
    fn manifest(&self) -> Value {
        view::manifest(&self.0)
    }

    fn answer(&self, method: &str, params: &Value) -> std::result::Result<Value, Refusal> {
        let plugin = &self.0;
        // A run for agents asks nothing of Google but reads, and changes no list.
        if !plugin.hello.person_acts() && (method == "action/run" || method.starts_with("sources/"))
        {
            return Err(anyhow!("{}", plugin.words.agents_only_read).into());
        }
        match method {
            "rows/list" => Ok(view::rows(plugin, params)?),
            "row/get" => Ok(view::row(plugin, params)?),
            "series/list" => Ok(view::series(plugin, params)?),
            "action/run" => Ok(plugin.act(params)?),
            "tool/call" => Ok(tools::call(plugin, params)),
            method @ ("sources/list" | "sources/add" | "sources/update" | "sources/remove") => {
                Ok(plugin.sources_asked(method, params)?)
            }
            other => Err(Refusal::no_method(other)),
        }
    }

    /// For the web page: read when asked, nothing told, the keys changed on the newest file.
    fn knows_web(&self) -> bool {
        true
    }

    fn start(self: Arc<Self>) {
        let plugin = Arc::clone(&self.0);
        if plugin.hello.started_for != StartedFor::Window {
            return;
        }
        let (wake, woken) = std::sync::mpsc::channel();
        *guard(&plugin.wake) = Some(wake);
        std::thread::spawn(move || plugin.watch(&woken));
    }

    fn stop(&self) {
        guard(&self.0.wake).take();
    }
}

fn main() {
    rpc::serve("gsc", |hello, peer| {
        Shared(Arc::new(Plugin::greeted(hello, peer)))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_longest_period_and_the_one_before_are_within_what_google_keeps() {
        let today = chrono::NaiveDate::from_ymd_opt(2026, 12, 11).expect("a day");
        let (now, before) = Period::of(today, PERIOD_MOST);
        assert_eq!(
            (now.start, now.end),
            (today - chrono::Days::new(239), today)
        );
        let oldest = today - chrono::Days::new(DAYS_MOST - 1);
        assert_eq!(
            before.start, oldest,
            "both periods: exactly {DAYS_MOST} days"
        );
        let (one, one_before) = Period::of(today, 1);
        assert_eq!((one.start, one.end), (today, today));
        let yesterday = today.pred_opt().expect("a day");
        assert_eq!((one_before.start, one_before.end), (yesterday, yesterday));
    }

    #[test]
    fn properties_say_how_many_are_read_of_how_many() {
        let words = Words::of(false);
        assert_eq!(properties_text(words, 1, 1), "1 property");
        assert_eq!(properties_text(words, 0, 0), "0 properties");
        assert_eq!(properties_text(words, 3, 2), "3 properties");
        assert_eq!(
            properties_text(words, 50, 51),
            "50 of 51 properties (the first by address)"
        );
        assert_eq!(
            properties_text(Words::of(true), 50, 51),
            "51 个资源中的前 50 个（按地址排序）"
        );
    }

    #[test]
    fn an_inspection_says_its_verdict_and_why() {
        let (note, lines) = inspection(
            Words::of(false),
            &json!({"inspectionResultLink": "https://search.google.com/made-up",
                    "indexStatusResult": {"verdict": "NEUTRAL", "coverageState": "Discovered - currently not indexed",
                                          "robotsTxtState": "ALLOWED", "crawledAs": "MOBILE"}}),
        );
        assert_eq!(note, "NEUTRAL: Discovered - currently not indexed");
        assert!(lines.contains("Robots.txt: ALLOWED"), "{lines}");
        assert!(
            lines.contains("https://search.google.com/made-up"),
            "{lines}"
        );
        assert!(!lines.contains("Mobile"), "{lines}");
    }
}
