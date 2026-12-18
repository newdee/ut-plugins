//! The window UnifyTerm's message queue plugins share (kafka, rabbitmq, rocketmq, and queues
//! before them), read only. The topics and queues with their backlog, the consumer groups and how
//! far behind they are (an hour's chart of each), and the last messages of a topic, read without
//! consuming them; agents read the lag and, when the person says yes, peek. Nothing is produced,
//! deleted or moved. A plugin is a [`Product`] handed to [`run`]; each engine is behind a feature
//! of its name, so a plugin carries only its own client.
//! The design: `docs/design-queues.md`, and how it was split: `docs/design-batch-1211.md` §5.

// Proving rocketmq-rust's admin client is Send goes deeper than 128 (the crate itself uses 256).
#![recursion_limit = "256"]

mod engines;
mod kept;
mod model;
mod tools;
mod words;

pub use crate::engines::Engine;

use std::collections::{BTreeMap, HashMap};
use std::fmt::Write as _;
use std::panic::AssertUnwindSafe;
use std::path::PathBuf;
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result, bail};
use serde_json::{Value, json};
use ut_plugin_kit::command::Program;
use ut_plugin_kit::kept::Kept;
use ut_plugin_kit::rpc::{self, Hello, Peer, Refusal};
use ut_plugin_kit::series::History;
use ut_plugin_kit::sources::{self, Asked, Entry, FieldValue};
use ut_plugin_kit::text::{by_count, fill, one_line, shortened};

use crate::engines::{Client, Group, Mechanism, Message, Peek, Read, Target, Tls, Topic};
use crate::kept::{Connection, GroupLag, Lags};
use crate::model::Trend;
use crate::words::Words;

/// Which plugin the window is.
#[derive(Debug)]
/// The words a plugin's window names its things with.
#[derive(Clone, Copy)]
struct Nouns {
    topics: &'static str,
    topic: &'static str,
    topic_one: &'static str,
    topics_many: &'static str,
    groups: &'static str,
    offset: &'static str,
    key: &'static str,
    /// Its topics have partitions (Kafka, RocketMQ): the topics view has their column.
    partitions: bool,
}

pub struct Product {
    /// The plugin's name (`kafka`), as UnifyTerm and the catalog know it.
    pub name: &'static str,
    /// Its window's title: English, then Chinese.
    pub title: (&'static str, &'static str),
    pub icon: &'static str,
    /// The plugin's version: its own package's, not this library's.
    pub version: &'static str,
    /// The engines it reads: one, but for queues.
    pub engines: &'static [Engine],
    /// Its status line says which plugins to install instead (queues 0.2.0, its last release).
    pub moved: bool,
}

impl Product {
    /// Its one engine, when it has one.
    fn only(&self) -> Option<Engine> {
        match self.engines {
            [one] => Some(*one),
            _ => None,
        }
    }

    fn has(&self, engine: Engine) -> bool {
        self.engines.contains(&engine)
    }

    /// Its engines' names, for a person: `kafka, rabbitmq or rocketmq`.
    fn engine_names(&self, words: &Words) -> String {
        let names: Vec<&str> = self.engines.iter().map(|engine| engine.name()).collect();
        match names.split_last() {
            Some((last, rest)) if !rest.is_empty() => {
                format!("{} {} {last}", rest.join(words.comma), words.or)
            }
            _ => names.concat(),
        }
    }
}

/// Serves `product`'s window to UnifyTerm on standard input and output, until it stops.
pub fn run(product: &'static Product) -> ! {
    rpc::serve(product.name, |hello, peer| {
        Shared(Arc::new(Plugin::greeted(product, hello, peer)))
    })
}

/// The connections (UnifyTerm 0.21's sources view).
pub const CONNECTIONS: &str = "connections";
/// Connections, (RabbitMQ's virtual hosts,) topics and queues.
pub const TOPICS: &str = "topics";
/// Connections and their consumer groups.
pub const GROUPS: &str = "groups";
/// The last messages of the topic peeked at.
pub const MESSAGES: &str = "messages";
/// What parts of a row's id are put between.
const SEP: char = '\u{1f}';
/// Seconds between reads, when the settings say none, and the least and most they may say.
const REFRESH_DEFAULT: u64 = 10;
const REFRESH_LEAST: u64 = 5;
const REFRESH_MOST: u64 = 600;
/// A group lags past this many messages (`lag_warn`).
const LAG_WARN_DEFAULT: u64 = 1000;
/// Messages a peek reads of each partition (`peek_count`).
const PEEK_DEFAULT: u64 = 20;
/// What one read of a connection may take in the window.
const READ_WITHIN: Duration = Duration::from_secs(30);
/// What a read or a peek UnifyTerm waits for (a list, a tool) may take: the kit's (UnifyTerm waits
/// 10 s).
pub use ut_plugin_kit::rpc::ASKED_WITHIN;
/// How long UnifyTerm may take to give a secret.
const SECRET_WITHIN: Duration = Duration::from_secs(5);
/// The charts keep this many milliseconds: an hour.
const SPAN: i64 = 60 * 60 * 1000;
/// A trend is read from the last so many reads.
const TREND_READS: usize = 4;
/// Bytes of a message's value the details show: all the engines keep.
const DETAIL_MOST: usize = engines::MESSAGE_MOST;
/// What a reason is cut to in a cell or a status line.
const REASON_MOST: usize = 300;
/// The charts' ranges.
const RANGES: [&str; 3] = ["15m", "1h", "6h"];
/// UnifyTerm versions: sources views, agents reading a view, a chart below a table, the tree and
/// the numbers, counts beside the filters.
const SOURCES_FROM: (u64, u64) = (0, 21);
const AGENTS_FROM: (u64, u64) = (0, 22);
const CHART_FROM: (u64, u64) = (0, 23);
const TREE_FROM: (u64, u64) = (0, 25);
const COUNTS_FROM: (u64, u64) = (0, 32);

/// What a connection's last read came to.
#[derive(Debug, Clone, PartialEq, Eq)]
enum State {
    Reading,
    Fine,
    Failing(String),
}

/// One read of a connection.
#[derive(Debug, Clone)]
struct Snapshot {
    read: Read,
    /// When, in milliseconds.
    at: i64,
    took: Duration,
}

/// What is known of a connection: its last two reads (rates come from both) and its state.
#[derive(Debug, Clone, Default)]
struct Known {
    last: Option<Snapshot>,
    before: Option<Snapshot>,
    state: Option<(State, i64)>,
}

/// A connection's open client, and the connection as it was opened.
type Slot = Arc<Mutex<Option<(Connection, Box<dyn Client>)>>>;

/// What `p` read last.
#[derive(Debug, Clone)]
struct Peeked {
    connection: String,
    topic: String,
    messages: Vec<Message>,
}

/// A topic as the window shows it.
#[derive(Debug, Clone)]
pub struct TopicFacts {
    pub id: String,
    pub topic: Topic,
    pub backlog: u64,
    /// The largest lag of a group reading it.
    pub lag: Option<u64>,
    /// The groups reading it: name, row id, lag on it.
    pub readers: Vec<(String, String, u64)>,
    pub lagging: bool,
    pub rate_in: Option<f64>,
    pub rate_out: Option<f64>,
}

/// A group as the window shows it.
#[derive(Debug, Clone)]
pub struct GroupFacts {
    pub id: String,
    pub group: Group,
    pub lag: u64,
    pub lags: BTreeMap<String, u64>,
    pub trend: Trend,
    pub lagging: bool,
    pub empty: bool,
    pub rebalancing: bool,
}

/// A connection and what its last read shows.
#[derive(Debug, Clone)]
pub struct Facts {
    pub connection: Connection,
    pub engine: Option<Engine>,
    state: Option<(State, i64)>,
    pub at: Option<i64>,
    pub took: Option<Duration>,
    pub cut: bool,
    pub topics: Vec<TopicFacts>,
    pub groups: Vec<GroupFacts>,
}

impl Facts {
    /// Why its last read failed, if it did.
    pub fn failing(&self) -> Option<&str> {
        match &self.state {
            Some((State::Failing(why), _)) => Some(why),
            _ => None,
        }
    }
}

pub struct Plugin {
    pub product: &'static Product,
    peer: Peer,
    pub words: &'static Words,
    pub hello: Hello,
    folder: Option<PathBuf>,
    refresh: Duration,
    pub lag_warn: u64,
    pub peek_count: usize,
    named: Vec<Connection>,
    problems: Vec<String>,
    /// The connections added (kept in the folder, shared with the other runs).
    added: Kept<Vec<Connection>>,
    clients: Mutex<HashMap<String, Slot>>,
    known: Mutex<HashMap<String, Known>>,
    charts: Mutex<HashMap<String, History>>,
    peeked: Mutex<Option<Peeked>>,
    wake: Mutex<Option<Sender<()>>>,
}

fn guard<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

pub fn now_millis() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

impl Plugin {
    fn greeted(product: &'static Product, hello: &Hello, peer: Peer) -> Self {
        let words = Words::of(hello.chinese());
        let folder = hello.data_dir.clone();
        let (named, problems) =
            named_connections(hello.settings.get("connections"), product, words);
        let added = Kept::new(folder.as_ref().map(|dir| dir.join(kept::ADDED_FILE)));
        Self {
            product,
            peer,
            words,
            folder,
            refresh: Duration::from_secs(hello.number(
                "refresh_seconds",
                REFRESH_DEFAULT,
                REFRESH_LEAST,
                REFRESH_MOST,
            )),
            lag_warn: hello.number("lag_warn", LAG_WARN_DEFAULT, 0, u64::MAX),
            peek_count: usize::try_from(hello.number(
                "peek_count",
                PEEK_DEFAULT,
                1,
                engines::PEEK_MOST as u64,
            ))
            .unwrap_or(engines::PEEK_MOST),
            named,
            problems,
            added,
            clients: Mutex::new(HashMap::new()),
            known: Mutex::new(HashMap::new()),
            charts: Mutex::new(HashMap::new()),
            peeked: Mutex::new(None),
            wake: Mutex::new(None),
            hello: hello.clone(),
        }
    }

    /// The window's title in the person's language.
    pub fn title(&self) -> &'static str {
        if self.hello.chinese() {
            self.product.title.1
        } else {
            self.product.title.0
        }
    }

    /// The product reads queues, not topics (RabbitMQ's plugin): its words say so.
    /// The words of the plugin's engine: RabbitMQ's queues; NATS's streams, consumers,
    /// sequences and subjects; else topics, groups, offsets and keys.
    fn nouns(&self) -> Nouns {
        let words = self.words;
        let mut nouns = Nouns {
            topics: words.topics,
            topic: words.topic,
            topic_one: words.topic_one,
            topics_many: words.topics_many,
            groups: words.groups,
            offset: words.offset,
            key: words.key,
            partitions: true,
        };
        match self.product.only() {
            Some(Engine::Rabbitmq) => {
                nouns.topics = words.queues;
                nouns.topic = words.queue;
                nouns.topic_one = words.queue_one;
                nouns.topics_many = words.queues_many;
                nouns.partitions = false;
            }
            Some(Engine::Nats) => {
                nouns.topics = words.streams;
                nouns.topic = words.stream;
                nouns.topic_one = words.stream_one;
                nouns.topics_many = words.streams_many;
                nouns.groups = words.consumers;
                nouns.offset = words.sequence;
                nouns.key = words.subject;
                nouns.partitions = false;
            }
            _ => {}
        }
        nouns
    }

    /// "Topics", "Queues" in RabbitMQ's plugin, "Streams" in NATS's.
    fn topics_word(&self) -> &'static str {
        self.nouns().topics
    }

    /// The window's run: it reads in rounds, keeps the lag, and tells the window. Every other
    /// run (agents, the web page) reads when asked and tells nothing.
    pub fn watches(&self) -> bool {
        !self.hello.reads_when_asked()
    }

    /// Tells the window `view` changed (a run that reads when asked tells nothing).
    fn tell_changed(&self, view: &str) {
        if self.watches() {
            self.peer.changed(view, None);
        }
    }

    fn host(&self, (major, minor): (u64, u64)) -> bool {
        self.hello.host_at_least(major, minor)
    }

    /// Every connection: the settings' first, then those added (by any run: the newest file).
    pub fn connections(&self) -> Vec<Connection> {
        let mut all = self.named.clone();
        let added = self.added.get();
        all.extend(
            added
                .into_iter()
                .filter(|one| self.named.iter().all(|kept| kept.name != one.name)),
        );
        all
    }

    pub fn connection(&self, name: &str) -> Result<Connection> {
        self.connections()
            .into_iter()
            .find(|one| one.name == name)
            .with_context(|| fill(self.words.no_connection, &[("name", name)]))
    }

    /// Asks the person (`person/confirm`, from a tool): yes, no, or none when they cannot be asked.
    pub fn ask_person(&self, message: &str, within: Duration) -> Option<bool> {
        let answer = self
            .peer
            .ask("person/confirm", &json!({"message": message}), within)
            .ok()?;
        match answer.get("answer").and_then(Value::as_str) {
            Some("yes") => Some(true),
            Some("no") => Some(false),
            _ => None,
        }
    }

    // ---- Connecting and reading ----

    /// Where and as whom `connection` is reached: its password from UnifyTerm's secrets or from
    /// the environment variable the settings name.
    fn target(&self, connection: &Connection) -> Result<Target> {
        let words = self.words;
        let engine = engine_of(connection, self.product, words)?;
        let tls = Tls::of_name(&connection.tls)
            .with_context(|| fill(words.bad_tls, &[("tls", &connection.tls)]))?;
        let mechanism = Mechanism::of_name(&connection.mechanism)
            .with_context(|| fill(words.bad_mechanism, &[("mechanism", &connection.mechanism)]))?;
        let password = if let Some(name) = &connection.password_secret {
            match self.peer.secret(name, SECRET_WITHIN) {
                Ok(Some(value)) => Some(value),
                Ok(None) => bail!("{}", words.secret_gone),
                Err(error) => bail!("{}: {error:#}", words.secret_unread),
            }
        } else if let Some(variable) = &connection.password_env {
            Some(
                std::env::var(variable)
                    .ok()
                    .with_context(|| fill(words.env_unset, &[("name", variable)]))?,
            )
        } else {
            None
        };
        Ok(Target {
            engine,
            address: connection.address.clone(),
            user: connection.user.clone(),
            password,
            tls,
            mechanism,
            vhost: connection.vhost.clone(),
            creds: connection.creds.clone(),
        })
    }

    /// Runs `work` on `connection`'s client by `until`, connecting first when it is not open, or
    /// not as the connection is now. A client that failed is let go: the next time connects anew.
    pub fn with_client<T>(
        &self,
        connection: &Connection,
        until: Instant,
        work: impl FnOnce(&mut dyn Client, Instant) -> Result<T>,
    ) -> Result<T> {
        let slot = Arc::clone(
            guard(&self.clients)
                .entry(connection.name.clone())
                .or_default(),
        );
        let mut held = loop {
            match slot.try_lock() {
                Ok(held) => break held,
                Err(std::sync::TryLockError::Poisoned(poisoned)) => break poisoned.into_inner(),
                Err(std::sync::TryLockError::WouldBlock) => {
                    if Instant::now() >= until {
                        bail!("{}", self.words.busy);
                    }
                    std::thread::sleep(Duration::from_millis(50));
                }
            }
        };
        if held.as_ref().is_some_and(|(of, _)| of != connection) {
            *held = None;
        }
        if held.is_none() {
            let target = self.target(connection)?;
            let client = unpanicked(|| engines::connect(&target, until))?;
            *held = Some((connection.clone(), client));
        }
        let Some((_, client)) = held.as_mut() else {
            bail!("{}", self.words.busy);
        };
        let done = unpanicked(|| work(client.as_mut(), until));
        if done.is_err() {
            *held = None;
        }
        done
    }

    fn close(&self, name: &str) {
        guard(&self.clients).remove(name);
    }

    /// Reads every connection, side by side, each by `within`.
    fn read_all(&self, within: Duration) {
        let connections = self.connections();
        std::thread::scope(|scope| {
            for connection in &connections {
                scope.spawn(move || self.read_one(connection, within));
            }
        });
        let names: Vec<String> = connections.into_iter().map(|one| one.name).collect();
        guard(&self.known).retain(|name, _| names.contains(name));
        guard(&self.clients).retain(|name, _| names.contains(name));
        let oldest = now_millis() - SPAN;
        guard(&self.charts)
            .retain(|_, history| history.last_time().is_some_and(|last| last >= oldest));
        if self.watches() {
            self.keep_lags();
            self.say_how();
            for view in [CONNECTIONS, TOPICS, GROUPS] {
                self.peer.changed(view, None);
            }
        }
    }

    fn read_one(&self, connection: &Connection, within: Duration) {
        let name = connection.name.clone();
        {
            let mut known = guard(&self.known);
            let entry = known.entry(name.clone()).or_default();
            if entry.state.is_none() {
                entry.state = Some((State::Reading, now_millis()));
            }
        }
        let started = Instant::now();
        let read = self.with_client(connection, started + within, |client, until| {
            client.read(until).map(engines::plain_read)
        });
        let at = now_millis();
        let mut known = guard(&self.known);
        let entry = known.entry(name).or_default();
        match read {
            Ok(read) => {
                let snapshot = Snapshot {
                    read,
                    at,
                    took: started.elapsed(),
                };
                self.chart(connection, &snapshot);
                entry.before = entry.last.replace(snapshot);
                entry.state = Some((State::Fine, at));
            }
            Err(error) => {
                entry.state = Some((
                    State::Failing(shortened(&one_line(&format!("{error:#}")), REASON_MOST)),
                    at,
                ));
            }
        }
    }

    /// Adds a read's points to the charts: each topic's backlog and largest lag, each group's lag.
    fn chart(&self, connection: &Connection, snapshot: &Snapshot) {
        let read = &snapshot.read;
        let mut charts = guard(&self.charts);
        let mut push = |key: String, value: u64| {
            #[allow(clippy::cast_precision_loss)]
            charts
                .entry(key)
                .or_insert_with(|| History::new(SPAN))
                .push(snapshot.at, value as f64);
        };
        for topic in &read.topics {
            let id = topic_id(&connection.name, &topic.vhost, &topic.name);
            push(format!("b{SEP}{id}"), model::backlog(topic, read));
            if let Some(lag) = model::largest_lag(topic, read) {
                push(format!("l{SEP}{id}"), lag);
            }
        }
        for group in &read.groups {
            let id = group_id(&connection.name, group_space(group), &group.name);
            push(format!("g{SEP}{id}"), model::group_lag(group, read));
        }
    }

    /// Reads now what was not read within the refresh time: in a run for agents, where nothing
    /// reads by itself.
    fn read_if_old(&self) {
        let every = i64::try_from(self.refresh.as_millis()).unwrap_or(i64::MAX);
        let now = now_millis();
        let old = self.connections().iter().any(|connection| {
            guard(&self.known)
                .get(&connection.name)
                .and_then(|known| known.state.as_ref())
                .is_none_or(|(_, at)| now - at >= every)
        });
        if old {
            self.read_all(ASKED_WITHIN);
        }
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
            self.read_all(ASKED_WITHIN);
        }
    }

    // ---- What a read shows ----

    /// Every connection and what its last read shows.
    pub fn facts(&self) -> Vec<Facts> {
        let known = guard(&self.known).clone();
        let charts = guard(&self.charts).clone();
        let now = now_millis();
        self.connections()
            .into_iter()
            .map(|connection| {
                let engine = Engine::of_name(&connection.engine);
                let known = known.get(&connection.name).cloned().unwrap_or_default();
                let Some(last) = &known.last else {
                    return Facts {
                        connection,
                        engine,
                        state: known.state,
                        at: None,
                        took: None,
                        cut: false,
                        topics: Vec::new(),
                        groups: Vec::new(),
                    };
                };
                let read = &last.read;
                let groups = self.group_facts(&connection.name, read, &charts, now);
                let seconds = known
                    .before
                    .as_ref()
                    .map_or(0.0, |before| millis_seconds(last.at - before.at));
                let topics = read
                    .topics
                    .iter()
                    .map(|topic| {
                        let id = topic_id(&connection.name, &topic.vhost, &topic.name);
                        let readers: Vec<(String, String, u64)> = groups
                            .iter()
                            .filter_map(|facts| {
                                let lag = *facts.lags.get(&topic.name)?;
                                (facts.group.vhost == topic.vhost)
                                    .then(|| (group_name(&facts.group), facts.id.clone(), lag))
                            })
                            .collect();
                        let lagging = groups.iter().any(|facts| {
                            facts.group.vhost == topic.vhost
                                && facts.lags.get(&topic.name).is_some_and(|lag| {
                                    *lag > self.lag_warn || facts.trend == Trend::Rising
                                })
                        });
                        let before = known.before.as_ref().map(|before| &before.read);
                        let was = before.and_then(|before| {
                            before
                                .topics
                                .iter()
                                .find(|one| one.name == topic.name && one.vhost == topic.vhost)
                                .map(|one| (one, before))
                        });
                        TopicFacts {
                            backlog: model::backlog(topic, read),
                            lag: readers.iter().map(|(_, _, lag)| *lag).max(),
                            rate_in: model::rate(
                                was.and_then(|(one, _)| model::written(one)),
                                model::written(topic),
                                seconds,
                            ),
                            rate_out: model::rate(
                                was.and_then(|(one, before)| model::consumed(one, before)),
                                model::consumed(topic, read),
                                seconds,
                            ),
                            id,
                            topic: topic.clone(),
                            readers,
                            lagging,
                        }
                    })
                    .collect();
                Facts {
                    engine,
                    state: known.state.clone(),
                    at: Some(last.at),
                    took: Some(last.took),
                    cut: read.cut,
                    topics,
                    groups,
                    connection,
                }
            })
            .collect()
    }

    /// A read's groups with their lag, and its trend over the last reads the charts keep.
    fn group_facts(
        &self,
        name: &str,
        read: &Read,
        charts: &HashMap<String, History>,
        now: i64,
    ) -> Vec<GroupFacts> {
        read.groups
            .iter()
            .map(|group| {
                let id = group_id(name, group_space(group), &group.name);
                let lags = model::group_lags(group, read);
                let lag = lags.values().copied().fold(0, u64::saturating_add);
                let trend = charts
                    .get(&format!("g{SEP}{id}"))
                    .map_or(Trend::Flat, |history| {
                        model::trend(&history.recent(now, SPAN, TREND_READS))
                    });
                GroupFacts {
                    lagging: model::lagging(lag, trend, self.lag_warn),
                    empty: model::empty_group(group),
                    rebalancing: model::rebalancing(&group.state),
                    id,
                    group: group.clone(),
                    lag,
                    lags,
                    trend,
                }
            })
            .collect()
    }

    /// Writes the groups' lag of the last hour, for a run for agents.
    fn keep_lags(&self) {
        let charts = guard(&self.charts).clone();
        let mut lags = Lags {
            at: now_millis(),
            ..Lags::default()
        };
        for facts in self.facts() {
            if let Some(why) = facts.failing() {
                lags.failed
                    .push((facts.connection.name.clone(), why.to_owned()));
            }
            for group in &facts.groups {
                lags.groups.push(GroupLag {
                    connection: facts.connection.name.clone(),
                    engine: facts.connection.engine.clone(),
                    vhost: group.group.vhost.clone(),
                    group: group.group.name.clone(),
                    state: group.group.state.clone(),
                    members: group.group.members.len(),
                    topics: model::group_topics(&group.group),
                    lag: group.lag,
                    trend: trend_name(group.trend).to_owned(),
                    points: charts
                        .get(&format!("g{SEP}{}", group.id))
                        .map(|history| history.between(Some(lags.at - SPAN), None))
                        .unwrap_or_default(),
                });
            }
        }
        if let Some(dir) = &self.folder
            && let Err(error) = ut_plugin_kit::state::save(&dir.join(kept::LAG_FILE), &lags)
        {
            self.peer
                .status(&format!("{}: {error:#}", kept::LAG_FILE), "wrong");
        }
    }

    /// The status line: what lags, what fails.
    fn say_how(&self) {
        let words = self.words;
        let facts = self.facts();
        let failed = facts.iter().filter(|one| one.failing().is_some()).count();
        let lagging = facts
            .iter()
            .flat_map(|one| &one.groups)
            .filter(|group| group.lagging)
            .count();
        let topics: usize = facts.iter().map(|one| one.topics.len()).sum();
        let nouns = self.nouns();
        let mut line = format!(
            "{} {}",
            topics,
            by_count(topics, nouns.topic_one, nouns.topics_many)
        );
        if lagging > 0 {
            let _ = write!(
                line,
                " · {lagging} {}",
                by_count(lagging, words.group_lagging_one, words.groups_lagging_many)
            );
        }
        if failed > 0 {
            let _ = write!(line, " · {failed} {}", words.failed);
        }
        if self.product.moved {
            let _ = write!(line, " · {}", words.moved);
        }
        let tone = if failed > 0 {
            "wrong"
        } else if lagging > 0 {
            "waiting"
        } else {
            "fine"
        };
        self.peer.status(&line, tone);
    }

    // ---- The manifest ----

    /// The view of the last peek's messages.
    fn messages_view(&self, nouns: &Nouns) -> Value {
        let words = self.words;
        let peeked = guard(&self.peeked).clone();
        let title = peeked.as_ref().map_or_else(
            || words.messages.to_owned(),
            |peeked| format!("{} · {}", words.messages, peeked.topic),
        );
        let mut columns = vec![
            json!({"id": "offset", "title": nouns.offset, "kind": "number"}),
            json!({"id": "time", "title": words.time, "kind": "time"}),
            json!({"id": "key", "title": nouns.key, "kind": "text", "grow": true}),
            json!({"id": "size", "title": words.size, "kind": "text"}),
            json!({"id": "headers", "title": words.headers, "kind": "number"}),
        ];
        if nouns.partitions {
            columns.insert(
                0,
                json!({"id": "partition", "title": words.partition, "kind": "text"}),
            );
        }
        json!({"id": MESSAGES, "kind": "table", "title": title, "details": true, "columns": columns})
    }
    pub fn manifest_of(&self) -> Value {
        let words = self.words;
        let nouns = self.nouns();
        let sources = self.host(SOURCES_FROM);
        let chart = json!({"type": "line", "x": {"kind": "time"},
                           "y": {"kind": "number", "title": words.messages_word, "min": 0},
                           "ranges": RANGES});
        let mut topics = json!({
            "id": TOPICS, "kind": "table", "title": self.topics_word(), "details": true,
            "filters": words.topic_filters,
            "columns": [
                {"id": "name", "title": words.name, "kind": "text", "grow": true},
                {"id": "kind", "title": words.kind, "kind": "tag"},
                {"id": "partitions", "title": words.partitions, "kind": "number"},
                {"id": "backlog", "title": words.backlog, "kind": "number"},
                {"id": "in", "title": words.rate_in, "kind": "number"},
                {"id": "out", "title": words.rate_out, "kind": "number"},
                {"id": "groups", "title": nouns.groups, "kind": "number"},
                {"id": "lag", "title": words.lag, "kind": "number"},
                {"id": "state", "title": words.state, "kind": "text"}
            ]
        });
        let mut groups = json!({
            "id": GROUPS, "kind": "table", "title": nouns.groups, "details": true,
            "filters": words.group_filters,
            "columns": [
                {"id": "name", "title": words.name, "kind": "text", "grow": true},
                {"id": "state", "title": words.state, "kind": "tag"},
                {"id": "members", "title": words.members, "kind": "number"},
                {"id": "topics", "title": self.topics_word(), "kind": "text"},
                {"id": "lag", "title": words.lag, "kind": "number"},
                {"id": "trend", "title": words.trend, "kind": "tag"}
            ]
        });
        for view in [&mut topics, &mut groups] {
            if self.host(AGENTS_FROM) {
                // Agents read the rows (names, counts, lag), never a message.
                view["agents"] = json!("read");
            }
            if self.host(CHART_FROM) {
                let mut components = vec![
                    json!({"type": "table"}),
                    json!({"type": "detail"}),
                    json!({"type": "chart", "follows": "row"}),
                ];
                if self.host(TREE_FROM) {
                    components[0]["tree"] = json!(true);
                    components.insert(0, json!({"type": "stats"}));
                }
                view["components"] = json!(components);
                view["chart"] = chart.clone();
            }
        }
        let messages = self.messages_view(&nouns);
        if !nouns.partitions {
            // RabbitMQ's queues and NATS's streams have none: no column of zeros.
            if let Some(columns) = topics["columns"].as_array_mut() {
                columns.retain(|column| column["id"] != "partitions");
            }
        }
        let mut views = Vec::new();
        if sources {
            let fields = self.fields();
            let shown: Vec<&str> = fields
                .iter()
                .filter_map(|field| field["id"].as_str())
                .filter(|id| *id != "name")
                .collect();
            views.push(
                json!({"id": CONNECTIONS, "kind": "sources", "title": words.connections,
                "components": [sources::component(&json!(fields), &shown, false)]}),
            );
        }
        views.extend([topics, groups, messages]);
        let product = self.product;
        json!({
            "protocol": rpc::PROTOCOL,
            "name": product.name,
            "title": self.title(),
            "version": product.version,
            "icon": product.icon,
            "accent": "magenta",
            "views": views,
            "actions": self.actions(),
            "tools": tools::offered(product)
        })
    }

    /// The actions: those of the product's engines.
    fn actions(&self) -> Vec<Value> {
        let words = self.words;
        let product = self.product;
        let sources = self.host(SOURCES_FROM);
        let with_connections = |names: &[&'static str]| -> Vec<&'static str> {
            names
                .iter()
                .copied()
                .filter(|name| sources || *name != CONNECTIONS)
                .collect()
        };
        let rabbit = product.has(Engine::Rabbitmq);
        let peek_title = if product.only() == Some(Engine::Rabbitmq) {
            words.peek_rabbit
        } else {
            words.peek_requeue
        };
        let mut actions = vec![
            json!({"id": "peek", "title": words.peek, "key": "p", "on": "item", "views": [TOPICS]}),
            json!({"id": "peek_requeue", "title": peek_title, "key": "P", "on": "item",
                   "views": [TOPICS], "confirm": words.requeue_confirm}),
            json!({"id": "readers", "title": words.readers, "key": "c", "on": "item", "views": [TOPICS]}),
            json!({"id": "terminal", "title": words.terminal, "key": "T", "on": "item",
                   "views": with_connections(&[CONNECTIONS, TOPICS, GROUPS])}),
            json!({"id": "refresh", "title": words.refresh, "key": "R", "on": "view",
                   "views": with_connections(&[CONNECTIONS, TOPICS, GROUPS])}),
        ];
        // RabbitMQ alone: `p` would only say to press `P`; anything without it: no `P`.
        actions.retain(|action| match action["id"].as_str() {
            Some("peek") => product
                .engines
                .iter()
                .any(|engine| engine.peek_is_harmless()),
            Some("peek_requeue") => rabbit,
            _ => true,
        });
        actions
    }

    /// A connection's fields in the sources view: those of the product's engines.
    fn fields(&self) -> Vec<Value> {
        let words = self.words;
        let product = self.product;
        let hints = |hint: fn(Engine, &Words) -> &'static str| -> String {
            let hints: Vec<&str> = product
                .engines
                .iter()
                .map(|engine| hint(*engine, words))
                .collect();
            hints.join(" · ")
        };
        let mut fields =
            vec![json!({"id": "name", "label": words.name, "kind": "text", "required": true})];
        if product.only().is_none() {
            let choices: Vec<&str> = product.engines.iter().map(|engine| engine.name()).collect();
            fields.push(
                json!({"id": "engine", "label": words.engine, "kind": "choice",
                               "choices": choices, "value": choices.first(), "required": true}),
            );
        }
        fields.extend([
            json!({"id": "address", "label": words.address, "kind": "text", "required": true,
                   "hint": hints(Words::address_hint)}),
            json!({"id": "user", "label": words.user, "kind": "text", "hint": hints(Words::user_hint)}),
            json!({"id": "password", "label": words.password, "kind": "secret"}),
        ]);
        // RocketMQ's client speaks no TLS: a field for it alone would only be refused.
        if product
            .engines
            .iter()
            .any(|engine| *engine != Engine::Rocketmq)
        {
            fields.push(json!({"id": "tls", "label": "TLS", "kind": "choice",
                               "choices": ["off", "on", "insecure"], "value": "off"}));
        }
        if product.has(Engine::Kafka) {
            let mut field = json!({"id": "mechanism", "label": words.mechanism, "kind": "choice",
                                   "choices": ["none", "PLAIN", "SCRAM-SHA-256", "SCRAM-SHA-512"],
                                   "value": "none"});
            if product.only().is_none() {
                field["hint"] = json!(words.mechanism_hint);
            }
            fields.push(field);
        }
        if product.has(Engine::Rabbitmq) {
            let hint = if product.only().is_none() {
                words.vhost_hint
            } else {
                words.vhost_hint_one
            };
            fields.push(json!({"id": "vhost", "label": words.vhost, "kind": "text", "hint": hint}));
        }
        if product.has(Engine::Nats) {
            fields.push(json!({"id": "creds", "label": words.creds, "kind": "text",
                               "hint": words.creds_hint}));
        }
        fields
    }

    fn manifest_again(&self) {
        if self.watches() {
            self.peer.manifest_changed(&self.manifest_of());
        }
    }

    // ---- Rows ----

    fn rows(&self, params: &Value) -> Result<Value> {
        let view = rpc::text(params, "view")?;
        if !self.watches() && view != MESSAGES {
            self.read_if_old();
        }
        let filter = params.get("filter").and_then(Value::as_str).unwrap_or("");
        let query = params
            .get("query")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_lowercase();
        match view {
            TOPICS => Ok(self.topic_rows(filter, &query)),
            GROUPS => Ok(self.group_rows(filter, &query)),
            MESSAGES => Ok(self.message_rows(&query)),
            view => bail!("no table {view:?}"),
        }
    }

    /// Which of the filters `filters` names `filter` is (none or unknown: the first, All).
    fn filter_at(filters: &[&str], filter: &str) -> usize {
        filters.iter().position(|one| *one == filter).unwrap_or(0)
    }

    fn connection_row(&self, facts: &Facts, cells: Value) -> Value {
        let words = self.words;
        let mut cells = cells;
        cells["name"] = json!(facts.connection.name);
        cells["kind"] = json!(facts.connection.engine);
        let (state, tone) = self.state_text(facts);
        cells["state"] = json!(state);
        let mut row = json!({"id": connection_id(&facts.connection.name), "cells": cells});
        if tone == "wrong" {
            row["tone"] = json!("red");
        } else if facts.cut {
            row["cells"]["state"] = json!(format!("{state} · {}", words.cut_short));
        }
        row
    }

    fn state_text(&self, facts: &Facts) -> (String, &'static str) {
        let words = self.words;
        match &facts.state {
            None | Some((State::Reading, _)) if facts.at.is_none() => {
                (words.reading.to_owned(), "waiting")
            }
            Some((State::Failing(why), _)) => (format!("{}: {why}", words.failing_state), "wrong"),
            _ => (facts.at.map(when_text).unwrap_or_default(), "fine"),
        }
    }

    pub fn topic_rows(&self, filter: &str, query: &str) -> Value {
        let filter = Self::filter_at(&self.words.topic_filters, filter);
        let kept = |topic: &TopicFacts, filter: usize| -> bool {
            match filter {
                // All, Lagging, No consumers: not the engines' own.
                0 => !topic.topic.internal,
                1 => !topic.topic.internal && topic.lagging,
                2 => {
                    !topic.topic.internal
                        && topic.readers.is_empty()
                        && topic.topic.consumers.unwrap_or(0) == 0
                }
                _ => topic.topic.internal,
            }
        };
        let found = |topic: &TopicFacts| {
            query.is_empty() || topic.topic.name.to_lowercase().contains(query)
        };
        let all = self.facts();
        let mut counts = BTreeMap::new();
        for (at, name) in self.words.topic_filters.iter().enumerate() {
            let count = all
                .iter()
                .flat_map(|facts| &facts.topics)
                .filter(|topic| kept(topic, at) && found(topic))
                .count();
            counts.insert((*name).to_owned(), count);
        }
        let mut rows = Vec::new();
        for facts in &all {
            let shown: Vec<&TopicFacts> = facts
                .topics
                .iter()
                .filter(|topic| kept(topic, filter) && found(topic))
                .collect();
            if (filter != 0 || !query.is_empty()) && shown.is_empty() {
                continue;
            }
            let backlog = facts
                .topics
                .iter()
                .filter(|topic| !topic.topic.internal)
                .map(|topic| topic.backlog)
                .fold(0, u64::saturating_add);
            let mut cells = json!({"groups": facts.groups.len()});
            if facts.at.is_some() {
                cells["backlog"] = json!(backlog);
            }
            rows.push(self.connection_row(facts, cells));
            let parent = connection_id(&facts.connection.name);
            let rabbit = facts.engine == Some(Engine::Rabbitmq);
            let mut vhosts: Vec<&str> = Vec::new();
            for topic in shown {
                let mut under = parent.clone();
                if rabbit {
                    let vhost = topic.topic.vhost.as_str();
                    under = vhost_id(&facts.connection.name, vhost);
                    if !vhosts.contains(&vhost) {
                        vhosts.push(vhost);
                        rows.push(json!({"id": under, "parent": parent,
                                         "cells": {"name": vhost, "kind": self.words.vhost_kind}}));
                    }
                }
                rows.push(self.topic_row(facts, topic, &under));
            }
        }
        let mut answer = json!({"rows": rows});
        if self.host(COUNTS_FROM) {
            answer["counts"] = json!(counts);
        }
        answer
    }

    fn topic_row(&self, facts: &Facts, topic: &TopicFacts, parent: &str) -> Value {
        let words = self.words;
        let kind = match (facts.engine, topic.topic.internal) {
            (_, true) => words.internal_kind,
            (Some(Engine::Rabbitmq), _) => words.queue_kind,
            (Some(Engine::Nats), _) => words.stream_kind,
            _ => words.topic_kind,
        };
        let mut cells = json!({
            "name": topic.topic.name, "kind": kind, "backlog": topic.backlog,
            "groups": topic.readers.len(), "state": topic.topic.state
        });
        if !topic.topic.partitions.is_empty() {
            cells["partitions"] = json!(topic.topic.partitions.len());
        }
        if let Some(rate) = topic.rate_in {
            cells["in"] = json!(rounded(rate));
        }
        if let Some(rate) = topic.rate_out {
            cells["out"] = json!(rounded(rate));
        }
        if let Some(lag) = topic.lag {
            cells["lag"] = json!(lag);
        }
        let mut row = json!({"id": topic.id, "parent": parent, "cells": cells});
        if topic.lagging {
            row["tone"] = json!("yellow");
        } else if topic.topic.internal {
            row["tone"] = json!("faint");
        }
        row
    }

    pub fn group_rows(&self, filter: &str, query: &str) -> Value {
        let filter = Self::filter_at(&self.words.group_filters, filter);
        let kept = |group: &GroupFacts, filter: usize| -> bool {
            match filter {
                0 => true,
                1 => group.lagging,
                2 => group.empty,
                _ => group.rebalancing,
            }
        };
        let found = |group: &GroupFacts| {
            query.is_empty() || group_name(&group.group).to_lowercase().contains(query)
        };
        let all = self.facts();
        let mut counts = BTreeMap::new();
        for (at, name) in self.words.group_filters.iter().enumerate() {
            let count = all
                .iter()
                .flat_map(|facts| &facts.groups)
                .filter(|group| kept(group, at) && found(group))
                .count();
            counts.insert((*name).to_owned(), count);
        }
        let mut rows = Vec::new();
        for facts in &all {
            let shown: Vec<&GroupFacts> = facts
                .groups
                .iter()
                .filter(|group| kept(group, filter) && found(group))
                .collect();
            if (filter != 0 || !query.is_empty()) && shown.is_empty() {
                continue;
            }
            let mut cells = json!({"members": facts.groups.iter().map(|group| group.group.members.len()).sum::<usize>()});
            if facts.at.is_some() {
                cells["lag"] = json!(
                    facts
                        .groups
                        .iter()
                        .map(|group| group.lag)
                        .fold(0, u64::saturating_add)
                );
            }
            rows.push(self.connection_row(facts, cells));
            let parent = connection_id(&facts.connection.name);
            for group in shown {
                rows.push(self.group_row(group, &parent));
            }
        }
        let mut answer = json!({"rows": rows});
        if self.host(COUNTS_FROM) {
            answer["counts"] = json!(counts);
        }
        answer
    }

    fn group_row(&self, group: &GroupFacts, parent: &str) -> Value {
        let topics = model::group_topics(&group.group);
        let state = if group.group.state.is_empty() {
            self.words.unknown.to_owned()
        } else {
            group.group.state.clone()
        };
        let mut row = json!({"id": group.id, "parent": parent, "cells": {
            "name": group_name(&group.group), "state": state,
            "members": group.group.members.len(),
            "topics": shortened(&topics.join(", "), 80), "lag": group.lag,
            "trend": self.trend_word(group.trend)
        }});
        if group.lagging || group.rebalancing {
            row["tone"] = json!("yellow");
        } else if group.empty {
            row["tone"] = json!("faint");
        }
        row
    }

    fn trend_word(&self, trend: Trend) -> &'static str {
        match trend {
            Trend::Rising => self.words.rising,
            Trend::Falling => self.words.falling,
            Trend::Flat => self.words.flat,
        }
    }

    fn message_rows(&self, query: &str) -> Value {
        let peeked = guard(&self.peeked).clone();
        let Some(peeked) = peeked else {
            return json!({"rows": []});
        };
        let rows: Vec<Value> = peeked
            .messages
            .iter()
            .enumerate()
            .filter(|(_, message)| {
                query.is_empty()
                    || String::from_utf8_lossy(&message.key)
                        .to_lowercase()
                        .contains(query)
                    || String::from_utf8_lossy(&message.value)
                        .to_lowercase()
                        .contains(query)
            })
            .map(|(at, message)| {
                let mut cells = json!({
                    "partition": message.partition, "offset": message.offset,
                    "key": shortened(&one_line(&String::from_utf8_lossy(&message.key)), 200),
                    "size": size_text(message.size), "headers": message.headers.len()
                });
                if let Some(time) = message.time {
                    cells["time"] = json!(time);
                }
                json!({"id": format!("m{SEP}{at}"), "cells": cells})
            })
            .collect();
        json!({"rows": rows})
    }

    fn stats(&self, params: &Value) -> Result<Value> {
        let words = self.words;
        let all = self.facts();
        let toned = |label: &str, value: usize, tone: &str| {
            let mut stat = json!({"label": label, "value": value, "kind": "number"});
            if value > 0 {
                stat["tone"] = json!(tone);
            }
            stat
        };
        let groups = || all.iter().flat_map(|facts| &facts.groups);
        match rpc::text(params, "view")? {
            TOPICS => {
                let topics: Vec<&TopicFacts> = all
                    .iter()
                    .flat_map(|facts| &facts.topics)
                    .filter(|topic| !topic.topic.internal)
                    .collect();
                let backlog = topics
                    .iter()
                    .map(|topic| topic.backlog)
                    .fold(0, u64::saturating_add);
                Ok(json!({"stats": [
                    {"label": words.connections, "value": all.len(), "kind": "number"},
                    toned(words.failing, all.iter().filter(|facts| facts.failing().is_some()).count(), "red"),
                    {"label": self.topics_word(), "value": topics.len(), "kind": "number"},
                    {"label": words.backlog, "value": backlog, "kind": "number"},
                    toned(words.lagging, groups().filter(|group| group.lagging).count(), "yellow")
                ]}))
            }
            GROUPS => Ok(json!({"stats": [
                {"label": self.nouns().groups, "value": groups().count(), "kind": "number"},
                toned(words.lagging, groups().filter(|group| group.lagging).count(), "yellow"),
                toned(words.empty, groups().filter(|group| group.empty).count(), "yellow"),
                toned(words.rebalancing, groups().filter(|group| group.rebalancing).count(), "yellow")
            ]})),
            _ => bail!("no numbers for this view"),
        }
    }

    // ---- Details ----

    fn row(&self, params: &Value) -> Result<Value> {
        let view = rpc::text(params, "view")?;
        let id = rpc::text(params, "id")?;
        if view == MESSAGES {
            return self.message_details(id);
        }
        let parts: Vec<&str> = id.split(SEP).collect();
        let all = self.facts();
        let facts_of = |name: &str| {
            all.iter()
                .find(|facts| facts.connection.name == name)
                .with_context(|| self.words.gone)
        };
        match parts.as_slice() {
            [name] if view == CONNECTIONS => Ok(self.connection_details(facts_of(name)?)),
            ["c", name] => Ok(self.connection_details(facts_of(name)?)),
            ["v", name, vhost] => {
                let facts = facts_of(name)?;
                let queues = facts
                    .topics
                    .iter()
                    .filter(|topic| topic.topic.vhost == *vhost)
                    .count();
                Ok(json!({"title": vhost, "fields": [
                    {"label": self.words.connection, "value": name},
                    {"label": self.words.queues, "value": queues.to_string()}
                ]}))
            }
            ["t", name, ..] => {
                let facts = facts_of(name)?;
                let topic = facts
                    .topics
                    .iter()
                    .find(|topic| topic.id == id)
                    .with_context(|| self.words.gone)?;
                Ok(self.topic_details(facts, topic))
            }
            ["g", name, ..] => {
                let facts = facts_of(name)?;
                let group = facts
                    .groups
                    .iter()
                    .find(|group| group.id == id)
                    .with_context(|| self.words.gone)?;
                Ok(self.group_details(facts, group))
            }
            _ => bail!("{}", self.words.gone),
        }
    }

    fn connection_details(&self, facts: &Facts) -> Value {
        let words = self.words;
        let connection = &facts.connection;
        let field = |label: &str, value: String| json!({"label": label, "value": value});
        let (state, _) = self.state_text(facts);
        let mut fields = Vec::new();
        if self.product.only().is_none() {
            fields.push(field(words.engine, connection.engine.clone()));
        }
        fields.push(field(words.address, connection.address.clone()));
        if !connection.user.is_empty() {
            fields.push(field(words.user, connection.user.clone()));
        }
        if !connection.tls.is_empty() && connection.tls != "off" {
            fields.push(field("TLS", connection.tls.clone()));
        }
        if !connection.mechanism.is_empty() && connection.mechanism != "none" {
            fields.push(field(words.mechanism, connection.mechanism.clone()));
        }
        if !connection.vhost.is_empty() {
            fields.push(field(words.vhost, connection.vhost.clone()));
        }
        if !connection.creds.is_empty() {
            fields.push(field(words.creds, connection.creds.clone()));
        }
        fields.push(field(words.state, state));
        if let Some(took) = facts.took {
            fields.push(field(words.took, took_text(took)));
        }
        if facts.at.is_some() {
            fields.push(field(self.topics_word(), facts.topics.len().to_string()));
            fields.push(field(self.nouns().groups, facts.groups.len().to_string()));
        }
        if facts.cut {
            fields.push(field(words.cut_short, words.cut.to_owned()));
        }
        json!({"title": connection.name, "fields": fields})
    }

    fn topic_details(&self, facts: &Facts, topic: &TopicFacts) -> Value {
        let words = self.words;
        let field = |label: &str, value: String| json!({"label": label, "value": value});
        let mut fields = vec![
            field(words.connection, facts.connection.name.clone()),
            field(words.backlog, topic.backlog.to_string()),
        ];
        let one = &topic.topic;
        if !one.vhost.is_empty() {
            fields.push(field(words.vhost, one.vhost.clone()));
        }
        if let Some(ready) = one.ready {
            fields.push(field(words.ready, ready.to_string()));
        }
        if let Some(unacked) = one.unacked {
            fields.push(field(words.unacked, unacked.to_string()));
        }
        if let Some(consumers) = one.consumers {
            fields.push(field(words.consumers, consumers.to_string()));
        }
        if !one.state.is_empty() {
            fields.push(field(words.state, one.state.clone()));
        }
        if let Some(rate) = topic.rate_in {
            fields.push(field(words.rate_in, format!("{}", rounded(rate))));
        }
        if let Some(rate) = topic.rate_out {
            fields.push(field(words.rate_out, format!("{}", rounded(rate))));
        }
        for (label, value) in &one.facts {
            fields.push(field(label, value.clone()));
        }
        let mut text = String::new();
        if !one.partitions.is_empty() {
            let _ = writeln!(text, "{}", words.partitions_heading);
            for part in &one.partitions {
                let _ = write!(
                    text,
                    "  {}  {} {}..{}  {} {}",
                    part.id, words.offsets, part.start, part.end, words.leader, part.leader
                );
                if !part.replicas.is_empty() {
                    let _ = write!(text, "  {}", part.replicas);
                }
                text.push('\n');
            }
        }
        let _ = writeln!(text, "{}", words.readers_heading);
        if topic.readers.is_empty() {
            let _ = writeln!(text, "  {}", words.none);
        }
        for (name, _, lag) in &topic.readers {
            let _ = writeln!(text, "  {name}  {} {lag}", words.lag);
        }
        json!({"title": one.name, "fields": fields, "text": text})
    }

    fn group_details(&self, facts: &Facts, group: &GroupFacts) -> Value {
        let words = self.words;
        let field = |label: &str, value: String| json!({"label": label, "value": value});
        let one = &group.group;
        let mut fields = vec![
            field(words.connection, facts.connection.name.clone()),
            field(words.state, one.state.clone()),
            field(words.members, one.members.len().to_string()),
            field(words.lag, group.lag.to_string()),
            field(words.trend, self.trend_word(group.trend).to_owned()),
        ];
        for (label, value) in &one.facts {
            fields.push(field(label, value.clone()));
        }
        let mut text = String::new();
        if !one.offsets.is_empty() {
            let _ = writeln!(text, "{}", words.offsets_heading);
            let ends: HashMap<(&str, &str), i64> =
                facts
                    .topics
                    .iter()
                    .flat_map(|topic| {
                        topic.topic.partitions.iter().map(move |part| {
                            ((topic.topic.name.as_str(), part.id.as_str()), part.end)
                        })
                    })
                    .collect();
            for committed in &one.offsets {
                let end = committed.end.or_else(|| {
                    ends.get(&(committed.topic.as_str(), committed.partition.as_str()))
                        .copied()
                });
                let lag = end
                    .and_then(|end| model::partition_lag(end, committed.offset))
                    .map_or_else(|| "-".to_owned(), |lag| lag.to_string());
                let offset = if committed.offset < 0 {
                    words.none.to_owned()
                } else {
                    committed.offset.to_string()
                };
                let _ = write!(
                    text,
                    "  {} {}  {} {offset}  {} {}  {} {lag}",
                    committed.topic,
                    committed.partition,
                    words.offset,
                    words.end,
                    end.map_or_else(|| "-".to_owned(), |end| end.to_string()),
                    words.lag
                );
                if !committed.member.is_empty() {
                    let _ = write!(text, "  {}", committed.member);
                }
                text.push('\n');
            }
        } else if !group.lags.is_empty() {
            let _ = writeln!(text, "{}", words.offsets_heading);
            for (topic, lag) in &group.lags {
                let _ = writeln!(text, "  {topic}  {} {lag}", words.lag);
            }
        }
        let _ = writeln!(text, "{}", words.members_heading);
        if one.members.is_empty() {
            let _ = writeln!(text, "  {}", words.none);
        }
        for member in &one.members {
            let _ = writeln!(text, "  {}  {}", member.client, member.host);
        }
        json!({"title": group_name(one), "fields": fields, "text": text})
    }

    fn message_details(&self, id: &str) -> Result<Value> {
        let words = self.words;
        let peeked = guard(&self.peeked).clone().with_context(|| words.gone)?;
        let at: usize = id
            .strip_prefix(&format!("m{SEP}"))
            .and_then(|at| at.parse().ok())
            .with_context(|| words.gone)?;
        let message = peeked.messages.get(at).with_context(|| words.gone)?;
        let field = |label: &str, value: String| json!({"label": label, "value": value});
        let nouns = self.nouns();
        let mut fields = vec![field(nouns.topic, peeked.topic.clone())];
        if !message.partition.is_empty() {
            fields.push(field(words.partition, message.partition.clone()));
        }
        fields.push(field(nouns.offset, message.offset.to_string()));
        if let Some(time) = message.time {
            fields.push(field(words.time, when_text(time)));
        }
        if !message.key.is_empty() {
            fields.push(field(nouns.key, shown_bytes(&message.key, false).0));
        }
        fields.push(field(words.size, size_text(message.size)));
        if message.redelivered {
            fields.push(field(words.redelivered, words.yes.to_owned()));
        }
        for (name, value) in &message.headers {
            fields.push(field(name, value.clone()));
        }
        let cut = u64::try_from(message.value.len()).unwrap_or(u64::MAX) < message.size;
        let (text, format) = shown_bytes(&message.value, cut);
        let mut details = json!({"title": format!("{} {}", nouns.offset, message.offset),
                                 "fields": fields, "text": text});
        if let Some(format) = format {
            details["format"] = json!(format);
        }
        Ok(details)
    }

    // ---- Charts ----

    fn series(&self, params: &Value) -> Result<Value> {
        let words = self.words;
        let view = rpc::text(params, "view")?;
        if ![TOPICS, GROUPS].contains(&view) {
            bail!("no chart {view:?}");
        }
        let item = params.get("item").and_then(Value::as_str).unwrap_or("");
        let from = params.get("from").and_then(Value::as_i64);
        let to = params.get("to").and_then(Value::as_i64);
        let charts = guard(&self.charts);
        let points = |key: String| {
            charts
                .get(&key)
                .map(|history| history.between(from, to))
                .unwrap_or_default()
        };
        let series = match item.split(SEP).next() {
            Some("t") => vec![
                json!({"id": "backlog", "title": words.backlog, "color": "blue",
                       "points": points(format!("b{SEP}{item}"))}),
                json!({"id": "lag", "title": words.largest_lag, "color": "yellow",
                       "points": points(format!("l{SEP}{item}"))}),
            ],
            Some("g") => vec![json!({"id": "lag", "title": words.lag, "color": "yellow",
                                     "points": points(format!("g{SEP}{item}"))})],
            _ => Vec::new(),
        };
        Ok(json!({"series": series}))
    }

    // ---- Actions ----

    fn act(&self, params: &Value) -> Result<Value> {
        let words = self.words;
        let action = rpc::text(params, "action")?;
        let item = params.get("item").and_then(Value::as_str).unwrap_or("");
        match action {
            "refresh" => {
                self.read_soon();
                Ok(json!({"note": words.reading_again}))
            }
            "peek" | "peek_requeue" => {
                let (facts, topic) = self.topic_at(item)?;
                let engine = facts.engine.with_context(|| words.gone)?;
                if action == "peek" && !engine.peek_is_harmless() {
                    return Ok(json!({"note": words.rabbit_use_requeue}));
                }
                let peek = Peek {
                    topic: topic.topic.name.clone(),
                    vhost: topic.topic.vhost.clone(),
                    partition: None,
                    count: self.peek_count,
                };
                let messages = self.with_client(
                    &facts.connection,
                    Instant::now() + ASKED_WITHIN,
                    |client, until| client.peek(&peek, until).map(engines::plain_messages),
                )?;
                let count = messages.len();
                *guard(&self.peeked) = Some(Peeked {
                    connection: facts.connection.name.clone(),
                    topic: topic.topic.name.clone(),
                    messages,
                });
                self.manifest_again();
                self.tell_changed(MESSAGES);
                let note = fill(
                    if engine.peek_is_harmless() {
                        words.peeked
                    } else {
                        words.peeked_next
                    },
                    &[
                        ("count", &count.to_string()),
                        (
                            "messages",
                            by_count(count, words.message_one, words.messages_many),
                        ),
                        ("topic", &topic.topic.name),
                    ],
                );
                if count == 0 {
                    return Ok(json!({"note": note}));
                }
                Ok(json!({"note": note, "open": {"view": MESSAGES, "item": format!("m{SEP}0")}}))
            }
            "readers" => {
                let (_, topic) = self.topic_at(item)?;
                match topic.readers.first() {
                    Some((_, id, _)) => Ok(json!({"open": {"view": GROUPS, "item": id}})),
                    None => Ok(json!({"note": words.no_readers})),
                }
            }
            "terminal" => self.terminal(item),
            other => bail!("no action {other:?}"),
        }
    }

    fn topic_at(&self, item: &str) -> Result<(Facts, TopicFacts)> {
        let words = self.words;
        let parts: Vec<&str> = item.split(SEP).collect();
        let ["t", name, ..] = parts.as_slice() else {
            bail!("{}", words.on_a_topic);
        };
        let facts = self
            .facts()
            .into_iter()
            .find(|facts| facts.connection.name == *name)
            .with_context(|| words.gone)?;
        let topic = facts
            .topics
            .iter()
            .find(|topic| topic.id == item)
            .cloned()
            .with_context(|| words.gone)?;
        Ok((facts, topic))
    }

    /// The `nats` CLI's arguments for `T` on a row: the streams; one stream's info; one
    /// consumer's info (its stream is the one it reads). Never a password.
    fn nats_arguments(
        &self,
        connection: &Connection,
        item: &str,
        kind: &str,
        what: &str,
    ) -> Vec<String> {
        let stream = (kind == "g")
            .then(|| {
                self.facts()
                    .into_iter()
                    .flat_map(|facts| facts.groups)
                    .find(|group| group.id == item)
                    .and_then(|group| model::group_topics(&group.group).into_iter().next())
            })
            .flatten()
            .unwrap_or_default();
        // A name starting with `-` is not passed: nats would read it as an option.
        let named = |name: &str| !name.is_empty() && !name.starts_with('-');
        let mut args: Vec<String> = match kind {
            "t" if named(what) => vec!["stream".into(), "info".into(), what.to_owned()],
            "g" if named(what) && named(&stream) => {
                vec!["consumer".into(), "info".into(), stream, what.to_owned()]
            }
            _ => vec!["stream".into(), "ls".into()],
        };
        args.extend(["-s".to_owned(), connection.address.clone()]);
        if !connection.user.is_empty() {
            args.extend(["--user".to_owned(), connection.user.clone()]);
        }
        if !connection.creds.is_empty() {
            args.extend(["--creds".to_owned(), connection.creds.clone()]);
        }
        args
    }

    /// The engine's own tool for what the cursor is on: Kafka's kcat in a tab, RocketMQ's
    /// mqadmin in a tab, NATS's `nats` in a tab, RabbitMQ's management page in the browser.
    // Only RabbitMQ's page is per virtual host.
    #[cfg_attr(not(feature = "rabbitmq"), allow(unused_variables))]
    fn terminal(&self, item: &str) -> Result<Value> {
        let words = self.words;
        let parts: Vec<&str> = item.split(SEP).collect();
        let (name, kind, vhost, what) = match parts.as_slice() {
            [name] | ["c", name] => (*name, "c", "", ""),
            ["v", name, vhost] => (*name, "v", *vhost, ""),
            [kind @ ("t" | "g"), name, vhost, what] => (*name, *kind, *vhost, *what),
            _ => bail!("{}", words.gone),
        };
        let connection = self.connection(name)?;
        let engine = engine_of(&connection, self.product, words)?;
        let settings = &self.hello.settings;
        let tab = |program: &Program, args: Vec<String>, title: &str| {
            let mut command: Vec<String> = vec![program.program.to_string_lossy().into_owned()];
            command.extend(program.before.iter().cloned());
            command.extend(args);
            json!({"tab": {"title": title, "command": command}})
        };
        match engine {
            #[cfg(feature = "kafka")]
            Engine::Kafka => {
                let program = Program::from_setting(settings.get("kcat"), "kcat", "kcat")?;
                let mut args = vec!["-L".to_owned(), "-b".to_owned(), connection.address.clone()];
                let target = Target {
                    engine,
                    address: connection.address.clone(),
                    user: connection.user.clone(),
                    password: None,
                    tls: Tls::of_name(&connection.tls).unwrap_or_default(),
                    mechanism: Mechanism::of_name(&connection.mechanism).unwrap_or_default(),
                    vhost: String::new(),
                    creds: String::new(),
                };
                args.extend(engines::kafka::kcat_arguments(&target));
                // A name starting with `-` is not passed: kcat would read it as an option.
                if kind == "t" && !what.starts_with('-') {
                    args.extend(["-t".to_owned(), what.to_owned()]);
                }
                Ok(tab(&program, args, &connection.name))
            }
            Engine::Nats => {
                let program = Program::from_setting(settings.get("nats_cli"), "nats", "nats")?;
                let args = self.nats_arguments(&connection, item, kind, what);
                Ok(tab(&program, args, &connection.name))
            }
            Engine::Rocketmq => {
                let program = Program::from_setting(settings.get("mqadmin"), "mqadmin", "mqadmin")?;
                // A name starting with `-` is not passed: mqadmin would read it as an option.
                let mut args = match kind {
                    "t" if !what.starts_with('-') => {
                        vec!["topicStatus".to_owned(), "-t".to_owned(), what.to_owned()]
                    }
                    "g" if !what.starts_with('-') => vec![
                        "consumerProgress".to_owned(),
                        "-g".to_owned(),
                        what.to_owned(),
                    ],
                    _ => vec!["topicList".to_owned()],
                };
                args.extend(["-n".to_owned(), connection.address.clone()]);
                Ok(tab(&program, args, &connection.name))
            }
            #[cfg(feature = "rabbitmq")]
            Engine::Rabbitmq => {
                let base = connection.address.trim_end_matches('/');
                let encode = |text: &str| {
                    percent_encoding::utf8_percent_encode(text, percent_encoding::NON_ALPHANUMERIC)
                        .to_string()
                };
                let url = match kind {
                    "t" => format!("{base}/#/queues/{}/{}", encode(vhost), encode(what)),
                    "v" => format!("{base}/#/queues"),
                    _ => format!("{base}/"),
                };
                self.peer.open(&url, SECRET_WITHIN)?;
                Ok(json!({"note": fill(words.opened, &[("url", &url)])}))
            }
            #[cfg(not(all(feature = "kafka", feature = "rabbitmq")))]
            other => bail!("{}", engines::not_built(other)),
        }
    }

    // ---- Connections (the sources view) ----

    /// What is changed is kept: there is a folder to keep it in.
    fn saved(&self) -> Result<()> {
        self.folder
            .as_ref()
            .map(drop)
            .with_context(|| self.words.no_folder)
    }

    fn sources_asked(&self, method: &str, params: &Value) -> Result<Value> {
        let words = self.words;
        let asked = Asked::read(params)?;
        if asked.view != CONNECTIONS {
            bail!("no sources view {:?}", asked.view);
        }
        match method {
            "sources/list" => Ok(sources::listed(&self.entries(), &[])),
            "sources/add" => self.add(&asked),
            "sources/update" => {
                let id = asked.id()?.to_owned();
                if self.named.iter().any(|one| one.name == id) {
                    bail!("{}", words.in_settings);
                }
                self.saved()?;
                // On the newest file: what another run changed meanwhile stays.
                self.added.change(|added| -> Result<()> {
                    let one = added
                        .iter_mut()
                        .find(|one| one.name == id)
                        .with_context(|| words.gone)?;
                    let mut changed = one.clone();
                    let text = |field: &str| one_line(asked.text(field)).trim().to_owned();
                    for (field, into) in [
                        ("engine", &mut changed.engine),
                        ("address", &mut changed.address),
                        ("user", &mut changed.user),
                        ("tls", &mut changed.tls),
                        ("mechanism", &mut changed.mechanism),
                        ("vhost", &mut changed.vhost),
                        ("creds", &mut changed.creds),
                    ] {
                        if asked.fields.contains_key(field) {
                            *into = text(field);
                        }
                    }
                    match asked.fields.get("password") {
                        Some(FieldValue::Secret(name)) => {
                            changed.password_secret = Some(name.clone());
                        }
                        Some(FieldValue::Text(text)) if text.trim().is_empty() => {
                            changed.password_secret = None;
                        }
                        _ => {}
                    }
                    let changed = normalized(changed, self.product);
                    check(&changed, self.product, words)?;
                    *one = changed;
                    Ok(())
                })??;
                self.forget(&id);
                self.read_soon();
                Ok(json!({"note": words.changed}))
            }
            "sources/remove" => {
                let id = asked.id()?.to_owned();
                if self.named.iter().any(|one| one.name == id) {
                    bail!("{}", words.in_settings);
                }
                self.saved()?;
                self.added.change(|added| -> Result<()> {
                    let at = added
                        .iter()
                        .position(|one| one.name == id)
                        .with_context(|| words.gone)?;
                    added.remove(at);
                    Ok(())
                })??;
                self.forget(&id);
                Ok(json!({"note": words.removed}))
            }
            other => bail!("no method {other:?}"),
        }
    }

    /// Lets go of what was read of `name` (removed or changed): its client, reads, charts and
    /// messages peeked.
    fn forget(&self, name: &str) {
        self.close(name);
        guard(&self.known).remove(name);
        let prefixes = [
            format!("b{SEP}t{SEP}{name}{SEP}"),
            format!("l{SEP}t{SEP}{name}{SEP}"),
            format!("g{SEP}g{SEP}{name}{SEP}"),
        ];
        guard(&self.charts).retain(|key, _| !prefixes.iter().any(|prefix| key.starts_with(prefix)));
        let peeked_here = guard(&self.peeked)
            .as_ref()
            .is_some_and(|peeked| peeked.connection == name);
        if peeked_here {
            *guard(&self.peeked) = None;
            self.manifest_again();
            self.tell_changed(MESSAGES);
        }
        for view in [CONNECTIONS, TOPICS, GROUPS] {
            self.tell_changed(view);
        }
    }

    fn add(&self, asked: &Asked) -> Result<Value> {
        let words = self.words;
        let name = one_line(asked.text("name")).trim().to_owned();
        if self.connections().iter().any(|one| one.name == name) {
            bail!("{}", words.taken);
        }
        let password_secret = match asked.fields.get("password") {
            Some(FieldValue::Secret(secret)) => Some(secret.clone()),
            _ => None,
        };
        let text = |field: &str| one_line(asked.text(field)).trim().to_owned();
        let connection = normalized(
            Connection {
                name: name.clone(),
                engine: text("engine"),
                address: text("address"),
                user: text("user"),
                password_secret,
                password_env: None,
                tls: text("tls"),
                mechanism: text("mechanism"),
                vhost: text("vhost"),
                creds: text("creds"),
                from_settings: false,
            },
            self.product,
        );
        check(&connection, self.product, words)?;
        self.saved()?;
        // On the newest file: a name another run took meanwhile is refused.
        self.added.change(|added| -> Result<()> {
            if added.iter().any(|one| one.name == name) {
                bail!("{}", words.taken);
            }
            added.push(connection);
            Ok(())
        })??;
        self.forget(&name);
        self.read_soon();
        Ok(json!({"id": name, "note": words.added}))
    }

    fn entries(&self) -> Vec<Entry> {
        let all = self.facts();
        let form = self.fields();
        let in_form = |field: &str| form.iter().any(|one| one["id"] == field);
        all.iter()
            .map(|facts| {
                let connection = &facts.connection;
                let mut fields: Vec<(String, FieldValue)> = [
                    ("name", &connection.name),
                    ("engine", &connection.engine),
                    ("address", &connection.address),
                    ("user", &connection.user),
                    ("tls", &connection.tls),
                    ("mechanism", &connection.mechanism),
                    ("vhost", &connection.vhost),
                    ("creds", &connection.creds),
                ]
                .into_iter()
                .filter(|(field, _)| in_form(field))
                .map(|(field, value)| (field.to_owned(), FieldValue::Text(value.clone())))
                .collect();
                if let Some(secret) = &connection.password_secret {
                    fields.push(("password".to_owned(), FieldValue::Secret(secret.clone())));
                }
                Entry {
                    id: connection.name.clone(),
                    fields,
                    from: if connection.from_settings {
                        sources::From::Settings
                    } else {
                        sources::From::Here
                    },
                    state: Some(self.state_text(facts)),
                    read: facts.at,
                    count: facts
                        .at
                        .map(|_| u64::try_from(facts.topics.len()).unwrap_or(u64::MAX)),
                }
            })
            .collect()
    }
}

/// A connection with its words as the plugin keeps them: engine and TLS in lower case (no engine:
/// the product's, when it has one), the SASL mechanism as librdkafka names it.
fn normalized(mut connection: Connection, product: &Product) -> Connection {
    connection.engine = connection.engine.trim().to_lowercase();
    if connection.engine.is_empty()
        && let Some(engine) = product.only()
    {
        engine.name().clone_into(&mut connection.engine);
    }
    connection.tls = connection.tls.trim().to_lowercase();
    if let Some(mechanism) = Mechanism::of_name(&connection.mechanism) {
        mechanism.name().clone_into(&mut connection.mechanism);
    }
    connection
}

/// A connection's engine: one of the product's.
pub(crate) fn engine_of(
    connection: &Connection,
    product: &Product,
    words: &Words,
) -> Result<Engine> {
    Engine::of_name(&connection.engine)
        .filter(|engine| product.has(*engine))
        .with_context(|| {
            fill(
                words.bad_engine,
                &[
                    ("engine", &connection.engine),
                    ("engines", &product.engine_names(words)),
                ],
            )
        })
}

/// A connection as given: a name, one of the product's engines, TLS and mechanism, an address.
fn check(connection: &Connection, product: &Product, words: &Words) -> Result<()> {
    if connection.name.is_empty() || connection.name.contains(SEP) {
        bail!("{}", words.name_needed);
    }
    let engine = engine_of(connection, product, words)?;
    if Tls::of_name(&connection.tls).is_none() {
        bail!("{}", fill(words.bad_tls, &[("tls", &connection.tls)]));
    }
    if Mechanism::of_name(&connection.mechanism).is_none() {
        bail!(
            "{}",
            fill(words.bad_mechanism, &[("mechanism", &connection.mechanism)])
        );
    }
    let address = connection.address.trim();
    let host_port = |one: &str| {
        one.trim()
            .rsplit_once(':')
            .is_some_and(|(host, port)| !host.is_empty() && port.parse::<u16>().is_ok())
    };
    let fits = match engine {
        Engine::Rabbitmq => address.starts_with("http://") || address.starts_with("https://"),
        Engine::Kafka | Engine::Rocketmq => {
            !address.is_empty()
                && !address.contains("://")
                && address.split([',', ';']).all(host_port)
        }
        // nats://, tls:// or none; the port may be left out (4222). No `user:password@`: the
        // password goes in its own field, a UnifyTerm secret.
        Engine::Nats => {
            !address.is_empty()
                && address.split(',').all(|one| {
                    let one = one.trim();
                    let rest = one
                        .strip_prefix("nats://")
                        .or_else(|| one.strip_prefix("tls://"))
                        .unwrap_or(one);
                    !rest.is_empty()
                        && !rest.contains("://")
                        && !rest.contains('/')
                        && !rest.contains('@')
                        && (!rest.contains(':') || host_port(rest))
                })
        }
    };
    if !fits {
        let form = match engine {
            Engine::Rabbitmq => words.url_form,
            Engine::Kafka | Engine::Rocketmq => words.host_port_form,
            Engine::Nats => words.nats_form,
        };
        bail!(
            "{}",
            fill(
                words.not_an_address,
                &[("engine", engine.name()), ("form", form)]
            )
        );
    }
    Ok(())
}

/// The connections the setting `connections` names, and what in it could not be read.
fn named_connections(
    setting: Option<&Value>,
    product: &Product,
    words: &Words,
) -> (Vec<Connection>, Vec<String>) {
    let mut connections: Vec<Connection> = Vec::new();
    let mut problems = Vec::new();
    let Some(setting) = setting else {
        return (connections, problems);
    };
    let Some(list) = setting.as_array() else {
        problems.push(words.setting_not_list.to_owned());
        return (connections, problems);
    };
    for (n, item) in list.iter().enumerate() {
        let text = |key: &str| {
            item.get(key)
                .and_then(Value::as_str)
                .map(|text| one_line(text).trim().to_owned())
                .unwrap_or_default()
        };
        let connection = normalized(
            Connection {
                name: text("name"),
                engine: text("engine"),
                address: text("address"),
                user: text("user"),
                password_secret: None,
                password_env: Some(text("password_env")).filter(|name| !name.is_empty()),
                tls: text("tls"),
                mechanism: text("mechanism"),
                vhost: text("vhost"),
                creds: text("creds"),
                from_settings: true,
            },
            product,
        );
        if let Err(error) = check(&connection, product, words) {
            problems.push(format!(
                "{}: {error:#}",
                fill(words.setting_entry_bad, &[("n", &(n + 1).to_string())])
            ));
            continue;
        }
        if connections.iter().any(|one| one.name == connection.name) {
            problems.push(fill(
                words.setting_entry_twice,
                &[("name", &connection.name)],
            ));
            continue;
        }
        connections.push(connection);
    }
    (connections, problems)
}

/// Runs `work`; a panic in it (an engine's library) is an error, not the plugin's end.
fn unpanicked<T>(work: impl FnOnce() -> Result<T>) -> Result<T> {
    match std::panic::catch_unwind(AssertUnwindSafe(work)) {
        Ok(done) => done,
        Err(panic) => {
            let why = panic
                .downcast_ref::<&str>()
                .map(|why| (*why).to_owned())
                .or_else(|| panic.downcast_ref::<String>().cloned())
                .unwrap_or_default();
            bail!(
                "the client failed: {}",
                shortened(&one_line(&why), REASON_MOST)
            )
        }
    }
}

pub fn connection_id(name: &str) -> String {
    format!("c{SEP}{name}")
}

fn vhost_id(name: &str, vhost: &str) -> String {
    format!("v{SEP}{name}{SEP}{vhost}")
}

pub fn topic_id(name: &str, vhost: &str, topic: &str) -> String {
    format!("t{SEP}{name}{SEP}{vhost}{SEP}{topic}")
}

pub fn group_id(name: &str, vhost: &str, group: &str) -> String {
    format!("g{SEP}{name}{SEP}{vhost}{SEP}{group}")
}

/// Where a group's name is unique past its connection, for its id: RabbitMQ's virtual host,
/// NATS's stream, or nothing.
pub fn group_space(group: &Group) -> &str {
    if group.scope.is_empty() {
        &group.vhost
    } else {
        &group.scope
    }
}

/// A group's name as shown: a RabbitMQ queue's with its virtual host, unless that is `/`; a
/// NATS consumer's with its stream.
pub fn group_name(group: &Group) -> String {
    let space = group_space(group);
    if space.is_empty() || space == "/" {
        group.name.clone()
    } else {
        format!("{space}/{}", group.name)
    }
}

pub fn trend_name(trend: Trend) -> &'static str {
    match trend {
        Trend::Rising => "rising",
        Trend::Falling => "falling",
        Trend::Flat => "flat",
    }
}

#[allow(clippy::cast_precision_loss)]
fn millis_seconds(millis: i64) -> f64 {
    millis as f64 / 1000.0
}

/// A rate to one place after the point.
fn rounded(rate: f64) -> f64 {
    (rate * 10.0).round() / 10.0
}

/// Bytes as text to show, and how the details read it: JSON laid out, text as it is, other bytes
/// as hex; at most [`DETAIL_MOST`] bytes of it. `cut`: they are the start of a longer value.
fn shown_bytes(bytes: &[u8], cut: bool) -> (String, Option<&'static str>) {
    let cut = cut || bytes.len() > DETAIL_MOST;
    let bytes = &bytes[..bytes.len().min(DETAIL_MOST)];
    if let Some(text) = ut_plugin_kit::text::utf8_of(bytes, cut) {
        if let Ok(value) = serde_json::from_str::<Value>(text)
            && (value.is_object() || value.is_array())
            && let Ok(laid_out) = serde_json::to_string_pretty(&value)
        {
            return (laid_out, Some("json"));
        }
        return (text.to_owned(), None);
    }
    let mut hex = String::new();
    for (at, line) in bytes.chunks(16).enumerate() {
        let _ = write!(hex, "{:08x} ", at * 16);
        for byte in line {
            let _ = write!(hex, " {byte:02x}");
        }
        hex.push('\n');
    }
    (hex, None)
}

fn size_text(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["B", "KB", "MB", "GB"];
    #[allow(clippy::cast_precision_loss)]
    let mut size = bytes as f64;
    let mut unit = 0;
    while size >= 1024.0 && unit + 1 < UNITS.len() {
        size /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{size:.1} {}", UNITS[unit])
    }
}

fn took_text(took: Duration) -> String {
    if took < Duration::from_secs(1) {
        format!("{} ms", took.as_millis())
    } else {
        format!("{:.1} s", took.as_secs_f64())
    }
}

pub fn when_text(millis: i64) -> String {
    chrono::DateTime::from_timestamp_millis(millis)
        .map(|at| {
            at.with_timezone(&chrono::Local)
                .format("%Y-%m-%d %H:%M:%S")
                .to_string()
        })
        .unwrap_or_default()
}

/// The plugin as the protocol's loop holds it: shared with the reading thread.
struct Shared(Arc<Plugin>);

impl rpc::Plugin for Shared {
    fn manifest(&self) -> Value {
        self.0.manifest_of()
    }

    fn answer(&self, method: &str, params: &Value) -> std::result::Result<Value, Refusal> {
        let plugin = &self.0;
        // A run for agents acts on nothing and changes no list: held here, whatever is asked.
        if !plugin.hello.person_acts() && (method == "action/run" || method.starts_with("sources/"))
        {
            return Err(anyhow::anyhow!("{}", plugin.words.agents_only_read).into());
        }
        match method {
            "rows/list" => Ok(plugin.rows(params)?),
            "row/get" => Ok(plugin.row(params)?),
            "stats/get" if plugin.host(TREE_FROM) => Ok(plugin.stats(params)?),
            "series/list" if plugin.host(CHART_FROM) => Ok(plugin.series(params)?),
            "action/run" => Ok(plugin.act(params)?),
            "tool/call" => Ok(tools::call(plugin, params)),
            method @ ("sources/list" | "sources/add" | "sources/update" | "sources/remove")
                if plugin.host(SOURCES_FROM) =>
            {
                Ok(plugin.sources_asked(method, params)?)
            }
            other => Err(Refusal::no_method(other)),
        }
    }

    /// For the web page: read when asked, nothing told, no lag kept (the window's), the
    /// connections changed on the newest file.
    fn knows_web(&self) -> bool {
        true
    }

    fn start(self: Arc<Self>) {
        let plugin = Arc::clone(&self.0);
        let (wake, woken) = std::sync::mpsc::channel();
        *guard(&plugin.wake) = Some(wake);
        for problem in &plugin.problems {
            plugin.peer.status(problem, "wrong");
        }
        std::thread::spawn(move || {
            loop {
                plugin.read_all(READ_WITHIN);
                if !rpc::rest(&woken, plugin.refresh) {
                    return;
                }
            }
        });
    }

    fn stop(&self) {
        *guard(&self.0.wake) = None;
        guard(&self.0.clients).clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: Product = Product {
        name: "queues",
        title: ("Message queues", "消息队列"),
        icon: "MQ",
        version: "0.0.0",
        engines: &Engine::ALL,
        moved: true,
    };
    const KAFKA: Product = Product {
        name: "kafka",
        title: ("Kafka", "Kafka"),
        icon: "KF",
        version: "0.0.0",
        engines: &[Engine::Kafka],
        moved: false,
    };

    fn connection(engine: &str, address: &str) -> Connection {
        normalized(
            Connection {
                name: "shop".into(),
                engine: engine.into(),
                address: address.into(),
                mechanism: "plain".into(),
                ..Connection::default()
            },
            &ALL,
        )
    }

    #[test]
    fn a_connection_s_address_is_held_to_its_engine() {
        let words = Words::of(false);
        assert!(
            check(
                &connection("Kafka", "10.0.0.5:9092,10.0.0.6:9092"),
                &ALL,
                words
            )
            .is_ok()
        );
        assert!(
            check(
                &connection("rocketmq", "10.0.0.5:9876;10.0.0.6:9876"),
                &ALL,
                words
            )
            .is_ok()
        );
        assert!(
            check(
                &connection("rabbitmq", "http://10.0.0.5:15672"),
                &ALL,
                words
            )
            .is_ok()
        );
        assert!(check(&connection("rabbitmq", "10.0.0.5:15672"), &ALL, words).is_err());
        assert!(check(&connection("kafka", "http://10.0.0.5:9092"), &ALL, words).is_err());
        assert!(check(&connection("kafka", "10.0.0.5"), &ALL, words).is_err());
        for good in [
            "10.0.0.5:4222",
            "nats://10.0.0.5:4222, tls://10.0.0.6:4222",
            "nats.example.test",
        ] {
            assert!(
                check(&connection("nats", good), &ALL, words).is_ok(),
                "{good}"
            );
        }
        // No user or password in the address: they have fields of their own (the password a
        // secret).
        for bad in [
            "nats://demo:made-up-secret@10.0.0.5:4222",
            "http://10.0.0.5:8222",
            "10.0.0.5:port",
            "nats://",
        ] {
            assert!(
                check(&connection("nats", bad), &ALL, words).is_err(),
                "{bad}"
            );
        }
        assert_eq!(connection("Kafka", "x:1").mechanism, "PLAIN");
        // A plugin of one engine: no engine is its own; another is refused, naming its own.
        let bare = normalized(
            Connection {
                name: "shop".into(),
                address: "10.0.0.5:9092".into(),
                ..Connection::default()
            },
            &KAFKA,
        );
        assert_eq!(bare.engine, "kafka");
        assert!(check(&bare, &KAFKA, words).is_ok());
        let other = check(
            &connection("rabbitmq", "http://10.0.0.5:15672"),
            &KAFKA,
            words,
        );
        assert_eq!(
            other.map_err(|error| error.to_string()),
            Err("No engine rabbitmq: kafka".to_owned())
        );
        let none = check(&connection("pulsar", "x:1"), &ALL, words);
        assert_eq!(
            none.map_err(|error| error.to_string()),
            Err("No engine pulsar: kafka, rabbitmq, rocketmq or nats".to_owned())
        );
    }

    #[test]
    fn the_settings_name_connections_and_say_what_is_wrong() {
        let words = Words::of(false);
        let (named, problems) = named_connections(
            Some(&json!([
                {"name": "orders", "engine": "kafka", "address": "10.0.0.5:9092", "password_env": "ORDERS_PASSWORD"},
                {"name": "orders", "engine": "kafka", "address": "10.0.0.6:9092"},
                {"name": "mail", "engine": "rabbitmq", "address": "nowhere"}
            ])),
            &ALL,
            words,
        );
        assert_eq!(named.len(), 1);
        assert_eq!(named[0].password_env.as_deref(), Some("ORDERS_PASSWORD"));
        assert_eq!(problems.len(), 2, "{problems:?}");
    }

    #[test]
    fn values_are_shown_as_json_text_or_hex() {
        let (text, format) = shown_bytes(br#"{"id":7,"items":[1,2]}"#, false);
        assert_eq!(format, Some("json"));
        assert!(text.contains("\n  \"id\": 7"), "{text}");
        assert_eq!(
            shown_bytes(b"plain words", false),
            ("plain words".to_owned(), None)
        );
        assert_eq!(shown_bytes(b"42", false).1, None, "a lone number is text");
        let (hex, format) = shown_bytes(&[0xff, 0x00, 0x10], false);
        assert_eq!((hex.as_str(), format), ("00000000  ff 00 10\n", None));
        // A value cut inside a character is still text; one not cut is not.
        let order = "订单".as_bytes();
        assert_eq!(shown_bytes(&order[..4], true), ("订".to_owned(), None));
        assert_eq!(shown_bytes(&order[..4], false).0, "00000000  e8 ae a2 e5\n");
    }

    #[test]
    fn sizes_and_ids_read_as_meant() {
        assert_eq!(size_text(512), "512 B");
        assert_eq!(size_text(1536), "1.5 KB");
        assert_eq!(rounded(2.345_6), 2.3);
        let id = topic_id("shop", "/", "orders");
        assert_eq!(
            id.split(SEP).collect::<Vec<_>>(),
            ["t", "shop", "/", "orders"]
        );
        assert_eq!(
            group_name(&Group {
                name: "orders".into(),
                vhost: "eu".into(),
                ..Group::default()
            }),
            "eu/orders"
        );
        // Two NATS streams may each have a consumer `worker`: their ids and names differ.
        let worker = |stream: &str| Group {
            name: "worker".into(),
            scope: stream.into(),
            ..Group::default()
        };
        let (orders, audit) = (worker("orders"), worker("audit"));
        assert_ne!(
            group_id("shop", group_space(&orders), &orders.name),
            group_id("shop", group_space(&audit), &audit.name)
        );
        assert_eq!(group_name(&orders), "orders/worker");
        assert_eq!(
            group_id("shop", group_space(&orders), &orders.name)
                .split(SEP)
                .collect::<Vec<_>>(),
            ["g", "shop", "orders", "worker"],
            "the consumer's own name stays last: `T` passes it to nats"
        );
    }
}
