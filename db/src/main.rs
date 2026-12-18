//! UnifyTerm's database plugin: the person's PostgreSQL, MySQL and SQLite databases in the window
//! (their schemas and tables as a tree, a table's first rows a page at a time, statements run, and
//! what ran), and the same for agents through tools. Read-only by default, enforced by the server:
//! a session is read-only unless the person turned writes on for that connection, and every
//! statement read-only runs in a read-only transaction. An agent changes data only through three
//! gates: the person's `agents = "send"`, the connection's writes switch, and a yes to each
//! statement. The design: `docs/design-db.md`.

mod engines;
mod kept;
mod sql;
mod tools;
mod words;

use std::collections::HashMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result, bail};
use serde_json::{Value, json};
use ut_plugin_kit::kept::Kept as KeptFile;
use ut_plugin_kit::rpc::{self, Hello, Peer, Refusal};
use ut_plugin_kit::sources::{self, Asked, Entry, FieldValue};
use ut_plugin_kit::text::{by_count, fill, one_line, shortened};

use crate::engines::{Answer, Bounds, Cell, Key, Mode, PageAsked, Table, Target, Tls};
use crate::kept::{Connection, Ran, Writes};
use crate::sql::Engine;
use crate::words::Words;

/// The connections (UnifyTerm 0.21's sources view).
pub const CONNECTIONS: &str = "connections";
/// The tree of connections, schemas and tables.
pub const TABLES: &str = "tables";
/// A table's rows, a page at a time.
pub const ROWS: &str = "rows";
/// The last statement's result.
pub const RESULT: &str = "result";
/// The statements run.
pub const HISTORY: &str = "history";
/// What parts of a row's id are put between.
const SEP: char = '\u{1f}';
/// Rows a page of a preview.
const PAGE: usize = 500;
/// Characters of a value in a table's cell; details show more.
const CELL_MOST: usize = 200;
/// Characters (or bytes) of a value read for a page or a result.
const VALUE_MOST: usize = 4096;
/// Characters (or bytes) of a value read for a row's details.
const DETAIL_VALUE_MOST: usize = 64 * 1024;
/// Rows of a result kept.
const RESULT_ROWS: usize = 500;
/// How long connecting may take.
pub const CONNECT_WITHIN: Duration = Duration::from_secs(10);
/// A connection unused this long is closed.
const IDLE: Duration = Duration::from_mins(5);
/// How often idle connections and the history file are looked at.
const LOOK_EVERY: Duration = Duration::from_secs(30);
/// How long UnifyTerm may take to give a secret.
const SECRET_WITHIN: Duration = Duration::from_secs(5);
/// How long a request waits for a connection another one is using.
/// What a request keeps after its statement, to end it and answer.
pub const END_MARGIN: Duration = Duration::from_secs(1);
/// What a request UnifyTerm waits for (about 10 s: a list, details, an action) may spend on a link.
pub const ASKED_BUDGET: Duration = Duration::from_secs(9);
/// What reading a connection's schemas may spend (in the window's own thread, not waited for).
const READ_BUDGET: Duration = Duration::from_mins(1);
pub const BUSY_WAIT: Duration = Duration::from_secs(5);
/// How long a page of a preview, a count or a table's details may take: UnifyTerm waits about
/// 10 s for a list.
pub const ASKED_STATEMENT: Duration = Duration::from_secs(7);
/// The statement time, in seconds, when the settings say none.
const QUERY_DEFAULT: u64 = 30;
const QUERY_MOST: u64 = 300;
/// Schemas and tables read of one connection.
const SCHEMAS_MOST: usize = 50;
const TABLES_MOST: usize = 2000;
/// What a reason is cut to in a status line.
const REASON_MOST: usize = 300;
/// The schema tree is read again this often in the window (and at once on `R`).
const READ_EVERY: Duration = Duration::from_mins(10);
/// The first UnifyTerm with the tree and the numbers.
const TREE_FROM: (u64, u64) = (0, 25);
/// The first UnifyTerm with sources views.
const SOURCES_FROM: (u64, u64) = (0, 21);

/// What became of a connection lately.
#[derive(Debug, Clone, PartialEq, Eq)]
enum State {
    Reading,
    Connected(String),
    Failing(String),
}

/// What was read of a connection's schema.
#[derive(Debug, Clone)]
struct SchemaRead {
    /// Each schema and its tables.
    schemas: Vec<(String, Vec<Table>)>,
    /// Some were left out (more schemas or tables than are read).
    cut: bool,
    of: Connection,
}

/// An open connection, and what it was opened as.
struct Opened {
    link: Box<dyn engines::Connection>,
    of: Connection,
    writes: bool,
    used: Instant,
}

type Slot = Arc<Mutex<Option<Opened>>>;

/// The table the rows view shows, and how.
#[derive(Debug, Clone)]
struct Preview {
    connection: String,
    schema: String,
    table: String,
    filter: String,
    order: String,
    columns: Vec<(String, String)>,
    /// The primary key's columns, in order: the order when none is given.
    keys: Vec<String>,
}

/// The last statement of the window.
#[derive(Debug, Clone)]
enum Last {
    Running {
        connection: String,
        sql: String,
    },
    Done {
        connection: String,
        sql: String,
        answer: Answer,
        took: Duration,
    },
    Failed {
        connection: String,
        sql: String,
        why: String,
    },
}

pub struct Plugin {
    peer: Peer,
    pub words: &'static Words,
    pub hello: Hello,
    folder: Option<PathBuf>,
    /// The statement time the settings give.
    pub query_within: Duration,
    named: Vec<Connection>,
    problems: Vec<String>,
    /// The connections added, and the writes switches: kept in the folder and shared with the
    /// other runs.
    added: KeptFile<Vec<Connection>>,
    writes: KeptFile<Writes>,
    open: Arc<Mutex<HashMap<String, Slot>>>,
    states: Mutex<HashMap<String, (State, i64)>>,
    schemas: Mutex<HashMap<String, SchemaRead>>,
    preview: Mutex<Option<Preview>>,
    last: Mutex<Option<Last>>,
    /// Table counts asked with `c`, by row id.
    counts: Mutex<HashMap<String, String>>,
    wake: Mutex<Option<Sender<()>>>,
    looking: AtomicBool,
}

fn guard<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn now_millis() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

impl Plugin {
    fn greeted(hello: &Hello, peer: Peer) -> Self {
        let words = Words::of(hello.chinese());
        let folder = hello.data_dir.clone();
        let (named, problems) = named_connections(hello.settings.get("connections"), words);
        let file = |name: &str| folder.as_ref().map(|dir| dir.join(name));
        let (added, writes) = (
            KeptFile::new(file(kept::ADDED_FILE)),
            KeptFile::new(file(kept::WRITES_FILE)),
        );
        Self {
            peer,
            words,
            folder,
            query_within: Duration::from_secs(hello.number(
                "query_seconds",
                QUERY_DEFAULT,
                1,
                QUERY_MOST,
            )),
            named,
            problems,
            added,
            writes,
            open: Arc::new(Mutex::new(HashMap::new())),
            states: Mutex::new(HashMap::new()),
            schemas: Mutex::new(HashMap::new()),
            preview: Mutex::new(None),
            last: Mutex::new(None),
            counts: Mutex::new(HashMap::new()),
            wake: Mutex::new(None),
            looking: AtomicBool::new(false),
            hello: hello.clone(),
        }
    }

    /// The window's run: it reads in rounds and tells the window. Every other run (agents, the
    /// web page) reads when asked and tells nothing.
    fn watches(&self) -> bool {
        !self.hello.reads_when_asked()
    }

    /// Tells the window `view` changed (a run that reads when asked tells nothing).
    fn tell_changed(&self, view: &str) {
        if self.watches() {
            self.peer.changed(view, None);
        }
    }

    /// A run for agents changes nothing.
    fn may_change(&self) -> Result<()> {
        if !self.hello.person_acts() {
            bail!("{}", self.words.agents_only_read);
        }
        Ok(())
    }

    fn tree(&self) -> bool {
        self.hello.host_at_least(TREE_FROM.0, TREE_FROM.1)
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

    /// The writes switches, as the newest file has them (another run may have switched one).
    pub fn kept_writes(&self) -> Writes {
        self.writes.get()
    }

    pub fn writes_on(&self, connection: &Connection) -> bool {
        kept::writes_on(&self.kept_writes(), connection)
    }

    fn state_of(&self, name: &str) -> Option<(State, i64)> {
        guard(&self.states).get(name).cloned()
    }

    /// The last state of `name`, for agents: none when not opened in this run.
    pub fn state_line(&self, name: &str) -> Option<String> {
        self.state_of(name).map(|(state, _)| match state {
            State::Reading => self.words.reading.to_owned(),
            State::Connected(version) => version,
            State::Failing(why) => format!("{}: {}", self.words.failing, one_line(&why)),
        })
    }

    /// Asks UnifyTerm (`person/confirm`).
    pub fn ask(&self, method: &str, params: &Value, within: Duration) -> Result<Value> {
        self.peer.ask(method, params, within)
    }

    fn set_state(&self, name: &str, state: State) {
        guard(&self.states).insert(name.to_owned(), (state, now_millis()));
    }

    // ---- Connecting ----

    /// Where and as whom `connection` is opened: its password from UnifyTerm's secrets or from
    /// the environment variable the settings name.
    fn target(&self, connection: &Connection, within: Duration) -> Result<Target> {
        let words = self.words;
        let engine = Engine::from_name(&connection.engine)
            .with_context(|| fill(words.bad_engine, &[("engine", &connection.engine)]))?;
        let tls = Tls::from_name(&connection.tls)
            .with_context(|| fill(words.bad_tls, &[("tls", &connection.tls)]))?;
        let password = if let Some(name) = &connection.password_secret {
            match self.peer.secret(name, SECRET_WITHIN.min(within)) {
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
        let address = if engine == Engine::Sqlite {
            expanded(&connection.address).to_string_lossy().into_owned()
        } else {
            connection.address.clone()
        };
        Ok(Target {
            engine,
            address,
            database: connection.database.clone(),
            user: connection.user.clone(),
            password,
            tls,
            keys: connection.keys.clone(),
        })
    }

    /// Runs `work` on `connection`'s open link, opening it first when it is not open, or not as
    /// it is now (another address, user, writes). A link that broke is closed for the next time.
    ///
    /// All of it by `until`: waiting for a busy link, reading a secret and opening the link
    /// take from it, and `work` gets what is left for its statement (less MySQL's stop and a
    /// margin to end), so the answer comes within the time its caller is waited for.
    pub fn with_link<T>(
        &self,
        connection: &Connection,
        until: Instant,
        work: impl FnOnce(&mut dyn engines::Connection, Duration) -> Result<T>,
    ) -> Result<T> {
        let left = || until.saturating_duration_since(Instant::now());
        let writes = self.writes_on(connection);
        let slot = Arc::clone(
            guard(&self.open)
                .entry(connection.name.clone())
                .or_default(),
        );
        let mut held =
            lock_within(&slot, BUSY_WAIT.min(left())).with_context(|| self.words.busy)?;
        if held
            .as_ref()
            .is_some_and(|opened| opened.of != *connection || opened.writes != writes)
        {
            *held = None;
        }
        if held.is_none() {
            let target = self.target(connection, left()).inspect_err(|error| {
                self.set_state(&connection.name, State::Failing(format!("{error:#}")));
            })?;
            let (opened, _) = unpanicked(|| {
                engines::connect(
                    &target,
                    writes,
                    CONNECT_WITHIN.min(left()).max(Duration::from_secs(1)),
                )
                .and_then(|mut link| {
                    let version = link.version()?;
                    Ok((link, version))
                })
            });
            match opened {
                Ok((link, version)) => {
                    self.set_state(&connection.name, State::Connected(version));
                    *held = Some(Opened {
                        link,
                        of: connection.clone(),
                        writes,
                        used: Instant::now(),
                    });
                    self.look_after_links();
                }
                Err(error) => {
                    let why = format!("{error:#}");
                    self.set_state(&connection.name, State::Failing(why.clone()));
                    self.tell_changed(CONNECTIONS);
                    bail!("{why}");
                }
            }
        }
        let opened = held.as_mut().context("not open")?;
        opened.used = Instant::now();
        // A driver that panics fails this work only: the link, in a state not known, is closed,
        // and the caller (a statement's thread too) gets an error, so nothing is left running.
        let room = left().saturating_sub(engines::KILL_AFTER + END_MARGIN);
        let (done, panicked) = unpanicked(|| {
            if room.is_zero() {
                bail!("{}", self.words.no_time_left);
            }
            work(opened.link.as_mut(), room)
        });
        if panicked || (done.is_err() && !opened.link.alive()) {
            *held = None;
            self.set_state(
                &connection.name,
                State::Failing(self.words.link_lost.to_owned()),
            );
        }
        done
    }

    /// Closes `name`'s link, if open: it opens again when next needed. A link in use is not
    /// waited for (a statement may run minutes): taken out of the map, it closes when the work
    /// holding it ends, and the next request opens a new one.
    fn close(&self, name: &str) {
        let slot = guard(&self.open).remove(name);
        if let Some(slot) = slot
            && let Ok(mut held) = slot.try_lock()
        {
            *held = None;
        }
        guard(&self.states).remove(name);
    }

    /// Starts, once a run, the thread that closes links unused for [`IDLE`] and, in the window,
    /// shows statements agents ran.
    fn look_after_links(&self) {
        if self.looking.swap(true, Ordering::SeqCst) {
            return;
        }
        let open = Arc::clone(&self.open);
        let peer = self.peer.clone();
        let window = self.watches();
        let history = self.folder.as_ref().map(|dir| dir.join(kept::HISTORY_FILE));
        std::thread::spawn(move || {
            let mut length = history.as_ref().map_or(0, |path| file_length(path));
            loop {
                std::thread::sleep(LOOK_EVERY);
                let slots: Vec<Slot> = guard(&open).values().cloned().collect();
                for slot in slots {
                    if let Ok(mut held) = slot.try_lock()
                        && held
                            .as_ref()
                            .is_some_and(|opened| opened.used.elapsed() > IDLE)
                    {
                        *held = None;
                    }
                }
                if window && let Some(path) = &history {
                    let now = file_length(path);
                    if now != length {
                        length = now;
                        peer.changed(HISTORY, None);
                    }
                }
            }
        });
    }

    // ---- The manifest ----

    #[allow(clippy::too_many_lines)]
    pub fn manifest_of(&self) -> Value {
        let words = self.words;
        // A UnifyTerm without sources views has no connections view: no action names it there.
        let sources = self.hello.host_at_least(SOURCES_FROM.0, SOURCES_FROM.1);
        let tree = self.tree();
        let mut tables = json!({
            "id": TABLES, "kind": "table", "title": words.tables, "details": true,
            "columns": [
                {"id": "name", "title": words.name, "kind": "text", "grow": true},
                {"id": "kind", "title": words.kind, "kind": "text"},
                {"id": "rows", "title": words.rows_estimate, "kind": "number"},
                {"id": "size", "title": words.size, "kind": "text"},
                {"id": "comment", "title": words.comment, "kind": "text"}
            ]
        });
        if tree {
            tables["components"] = json!([
                {"type": "stats"},
                {"type": "table", "tree": true},
                {"type": "detail"}
            ]);
        }
        let preview = guard(&self.preview).clone();
        let rows_title = preview.as_ref().map_or_else(
            || words.rows.to_owned(),
            |preview| format!("{} · {}", words.rows, preview.table),
        );
        let mut row_columns: Vec<Value> = preview
            .as_ref()
            .map(|preview| columns_json(&preview.columns))
            .unwrap_or_default();
        if row_columns.is_empty() {
            row_columns
                .push(json!({"id": "c0", "title": words.no_preview, "kind": "text", "grow": true}));
        }
        let rows = json!({"id": ROWS, "kind": "table", "title": rows_title, "details": true,
                          "columns": row_columns});
        let mut result_columns: Vec<Value> = match &*guard(&self.last) {
            Some(Last::Done { answer, .. }) if !answer.columns.is_empty() => {
                columns_json(&answer.columns)
            }
            _ => Vec::new(),
        };
        if result_columns.is_empty() {
            result_columns
                .push(json!({"id": "c0", "title": words.result, "kind": "text", "grow": true}));
        }
        let result = json!({"id": RESULT, "kind": "table", "title": words.result, "details": true,
                            "columns": result_columns});
        let history = json!({
            "id": HISTORY, "kind": "table", "title": words.history, "details": true,
            "filters": words.history_filters,
            "columns": [
                {"id": "when", "title": words.when, "kind": "time"},
                {"id": "connection", "title": words.connection, "kind": "text"},
                {"id": "sql", "title": words.statement, "kind": "text", "grow": true},
                {"id": "rows", "title": words.rows_count, "kind": "number"},
                {"id": "took", "title": words.took, "kind": "text"},
                {"id": "by", "title": words.by, "kind": "tag"}
            ]
        });
        let mut views = Vec::new();
        if sources {
            views.push(json!({"id": CONNECTIONS, "kind": "sources", "title": words.connections,
                "components": [sources::component(&self.fields(), &["address", "database", "user", "password", "tls", "keys"], false)]}));
        }
        views.extend([tables, rows, result, history]);
        let names: Vec<String> = self.connections().into_iter().map(|one| one.name).collect();
        let mut connection_field = json!({"id": "connection", "label": words.connection, "kind": "choice",
                                          "required": true});
        if names.is_empty() {
            connection_field["kind"] = json!("text");
            connection_field["hint"] = json!(words.add_first);
        } else {
            connection_field["value"] = json!(names[0]);
            connection_field["choices"] = json!(names);
        }
        let these = |names: &[&'static str]| -> Vec<&'static str> {
            names
                .iter()
                .copied()
                .filter(|name| sources || *name != CONNECTIONS)
                .collect()
        };
        let all_views = these(&[CONNECTIONS, TABLES, ROWS, RESULT, HISTORY]);
        let connection_views = these(&[CONNECTIONS, TABLES]);
        json!({
            "protocol": rpc::PROTOCOL,
            "name": "db",
            "title": words.title,
            "version": env!("CARGO_PKG_VERSION"),
            "icon": "DB",
            "accent": "blue",
            "views": views,
            "actions": [
                {"id": "preview", "title": words.preview, "key": "v", "on": "item", "views": [TABLES]},
                {"id": "filter", "title": words.filter, "key": "V", "on": "item", "views": [TABLES, ROWS],
                 "input": {"form": {"title": words.filter_title, "submit": words.preview, "fields": [
                     {"id": "where", "label": "WHERE", "kind": "text", "hint": words.where_hint},
                     {"id": "order", "label": "ORDER BY", "kind": "text", "hint": words.order_hint}
                 ]}}},
                {"id": "count", "title": words.count, "key": "c", "on": "item", "views": [TABLES]},
                {"id": "query", "title": words.query, "key": "r", "on": "view", "views": all_views,
                 "input": {"form": {"title": words.query_title, "submit": words.run, "fields": [
                     connection_field,
                     {"id": "sql", "label": "SQL", "kind": "multiline", "required": true, "hint": words.sql_hint},
                     {"id": "run", "label": words.run_as, "kind": "choice", "choices": words.run_choices,
                      "value": words.run_choices[0]}
                 ]}}},
                {"id": "again", "title": words.again, "key": "a", "on": "item", "views": [HISTORY]},
                {"id": "writes", "title": words.writes_switch, "key": "w", "on": "item",
                 "views": connection_views, "confirm": words.writes_confirm},
                {"id": "terminal", "title": words.terminal, "key": "T", "on": "item", "views": connection_views},
                {"id": "refresh", "title": words.refresh, "key": "R", "on": "view", "views": connection_views}
            ],
            "tools": tools::offered()
        })
    }

    /// A connection's fields in the sources view.
    fn fields(&self) -> Value {
        let words = self.words;
        json!([
            {"id": "name", "label": words.name, "kind": "text", "required": true},
            {"id": "engine", "label": words.engine, "kind": "choice", "choices": ["postgres", "mysql", "sqlite", "redis"],
             "value": "postgres", "required": true},
            {"id": "address", "label": words.address, "kind": "text", "required": true, "hint": words.address_hint},
            {"id": "database", "label": words.database, "kind": "text", "hint": words.database_hint},
            {"id": "user", "label": words.user, "kind": "text"},
            {"id": "password", "label": words.password, "kind": "secret"},
            {"id": "tls", "label": "TLS", "kind": "choice", "choices": ["auto", "verify", "off"], "value": "auto"},
            {"id": "keys", "label": words.keys, "kind": "text", "hint": words.keys_hint}
        ])
    }

    fn manifest_again(&self) {
        if self.watches() {
            self.peer.manifest_changed(&self.manifest_of());
        }
    }

    // ---- Reading the schemas ----

    /// Reads every connection's schemas and tables, one connection after another.
    fn read_all(&self) {
        for connection in self.connections() {
            self.read_one(&connection);
        }
    }

    /// Where nothing reads in rounds: reads the connections whose schemas were not read as they
    /// are now, or not within [`READ_EVERY`] (one failing is tried again after it).
    fn read_if_old(&self) {
        if self.watches() {
            return;
        }
        let every = i64::try_from(READ_EVERY.as_millis()).unwrap_or(i64::MAX);
        let now = now_millis();
        for connection in self.connections() {
            let read = guard(&self.schemas)
                .get(&connection.name)
                .is_some_and(|read| read.of == connection);
            let fresh = self.state_of(&connection.name).is_some_and(|(state, at)| {
                now - at < every && (read || matches!(state, State::Failing(_)))
            });
            if !fresh {
                self.read_one(&connection);
            }
        }
    }

    fn read_one(&self, connection: &Connection) {
        self.set_state(&connection.name, State::Reading);
        self.tell_changed(CONNECTIONS);
        self.tell_changed(TABLES);
        let read = self.with_link(connection, Instant::now() + READ_BUDGET, |link, _| {
            let mut names = link.schemas()?;
            let schemas_cut = names.len() > SCHEMAS_MOST;
            names.truncate(SCHEMAS_MOST);
            let (schemas, tables_cut) = engines::tables_of(link, &names, TABLES_MOST)?;
            let cut = schemas_cut || tables_cut;
            Ok(SchemaRead {
                schemas,
                cut,
                of: connection.clone(),
            })
        });
        match read {
            Ok(read) => {
                // A connection changed or removed meanwhile: its read is not kept.
                if self.connections().contains(&read.of) {
                    guard(&self.schemas).insert(connection.name.clone(), read);
                }
            }
            Err(error) => {
                guard(&self.schemas).remove(&connection.name);
                if !matches!(
                    self.state_of(&connection.name),
                    Some((State::Failing(_), _))
                ) {
                    self.set_state(&connection.name, State::Failing(format!("{error:#}")));
                }
            }
        }
        self.tell_changed(CONNECTIONS);
        self.tell_changed(TABLES);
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

    // ---- The tables ----

    fn rows(&self, params: &Value) -> Result<Value> {
        match rpc::text(params, "view")? {
            TABLES => Ok(self.table_rows(params)),
            ROWS => self.preview_rows(params),
            RESULT => Ok(self.result_rows()),
            HISTORY => Ok(self.history_rows(params)),
            view => bail!("no table {view:?}"),
        }
    }

    fn state_text(&self, connection: &Connection) -> (String, &'static str) {
        let words = self.words;
        let writes = if self.writes_on(connection) {
            words.writes_on
        } else {
            words.writes_off
        };
        match self.state_of(&connection.name) {
            None => (format!("{} · {writes}", words.not_opened), "waiting"),
            Some((State::Reading, _)) => (words.reading.to_owned(), "waiting"),
            Some((State::Connected(version), _)) => (format!("{version} · {writes}"), "fine"),
            Some((State::Failing(why), _)) => (
                shortened(
                    &format!("{}: {}", words.failing, one_line(&why)),
                    REASON_MOST,
                ),
                "wrong",
            ),
        }
    }

    fn table_rows(&self, params: &Value) -> Value {
        self.read_if_old();
        let query = params
            .get("query")
            .and_then(Value::as_str)
            .map(|query| query.trim().to_lowercase())
            .filter(|query| !query.is_empty());
        let tree = self.tree();
        let schemas = guard(&self.schemas).clone();
        let mut rows = Vec::new();
        for connection in self.connections() {
            let connection_id = format!("c{SEP}{}", connection.name);
            let (state, tone) = self.state_text(&connection);
            let color = match tone {
                "fine" => "green",
                "wrong" => "red",
                _ => "yellow",
            };
            let mut connection_row = json!({"id": connection_id, "cells": {
                "name": connection.name,
                "kind": {"text": shortened(&state, CELL_MOST), "color": color},
            }});
            let read = schemas.get(&connection.name);
            if let Some(read) = read
                && read.cut
            {
                connection_row["cells"]["comment"] = json!(self.words.cut_note);
            }
            let mut under = Vec::new();
            for (schema, tables) in read.map(|read| read.schemas.as_slice()).unwrap_or_default() {
                let schema_id = format!("s{SEP}{}{SEP}{schema}", connection.name);
                let shown: Vec<&Table> = tables
                    .iter()
                    .filter(|table| {
                        query.as_ref().is_none_or(|query| {
                            table.name.to_lowercase().contains(query)
                                || table.comment.to_lowercase().contains(query)
                                || schema.to_lowercase().contains(query)
                        })
                    })
                    .collect();
                if shown.is_empty() && query.is_some() {
                    continue;
                }
                let mut schema_row = json!({"id": schema_id, "cells": {
                    "name": schema, "kind": self.words.schema, "rows": shown.len()}});
                if tree {
                    schema_row["parent"] = json!(connection_id);
                }
                under.push(schema_row);
                for table in shown {
                    let mut row = self.table_row(&connection.name, table);
                    if tree {
                        row["parent"] = json!(schema_id);
                    }
                    under.push(row);
                }
            }
            if query.is_some() && under.is_empty() {
                continue;
            }
            rows.push(connection_row);
            rows.extend(under);
        }
        json!({"rows": rows})
    }

    fn table_row(&self, connection: &str, table: &Table) -> Value {
        let words = self.words;
        let comment = match table.expires_in {
            Some(millis) => fill(words.expires_in, &[("left", &left_text(millis))]),
            None => shortened(&one_line(&table.comment), CELL_MOST),
        };
        let kind = table
            .kind
            .clone()
            .unwrap_or_else(|| (if table.view { words.view } else { words.table }).to_owned());
        let mut cells = json!({
            "name": table.name,
            "kind": kind,
            "comment": comment,
        });
        if let Some(rows) = table.rows {
            cells["rows"] = json!(rows);
        }
        if let Some(bytes) = table.bytes {
            cells["size"] = json!(size_text(bytes));
        }
        json!({"id": table_id(connection, &table.schema, &table.name), "cells": cells})
    }

    fn preview_rows(&self, params: &Value) -> Result<Value> {
        let Some(preview) = guard(&self.preview).clone() else {
            return Ok(json!({"rows": []}));
        };
        let offset: usize = params
            .get("cursor")
            .and_then(Value::as_str)
            .and_then(|cursor| cursor.parse().ok())
            .unwrap_or(0);
        let connection = self.connection(&preview.connection)?;
        let answer = self.page(
            &connection,
            &preview,
            (offset, PAGE, VALUE_MOST),
            Instant::now() + ASKED_BUDGET,
        )?;
        let rows: Vec<Value> = answer
            .rows
            .iter()
            .enumerate()
            .map(|(n, values)| json!({"id": format!("r{}", offset + n), "cells": cells_json(values)}))
            .collect();
        let mut listed = json!({"rows": rows});
        if answer.more {
            listed["next"] = json!((offset + PAGE).to_string());
        }
        Ok(listed)
    }

    /// `rows` rows of the preview's table from `offset`, read-only, by `until`.
    fn page(
        &self,
        connection: &Connection,
        preview: &Preview,
        (offset, rows, value): (usize, usize, usize),
        until: Instant,
    ) -> Result<Answer> {
        self.with_link(connection, until, |link, room| {
            link.page(
                &PageAsked {
                    schema: &preview.schema,
                    table: &preview.table,
                    filter: &preview.filter,
                    order: &preview.order,
                    keys: &preview.keys,
                    offset,
                },
                Bounds {
                    rows,
                    value,
                    within: ASKED_STATEMENT.min(self.query_within).min(room),
                },
            )
        })
    }
    fn result_rows(&self) -> Value {
        match &*guard(&self.last) {
            Some(Last::Done { answer, .. }) if !answer.columns.is_empty() => {
                let rows: Vec<Value> = answer
                    .rows
                    .iter()
                    .enumerate()
                    .map(|(n, values)| json!({"id": format!("r{n}"), "cells": cells_json(values)}))
                    .collect();
                json!({"rows": rows})
            }
            Some(Last::Done { answer, took, .. }) => json!({"rows": [{"id": "r0", "cells": {"c0":
                fill(counted_words(answer.affected.unwrap_or(0), self.words.affected_one, self.words.affected),
                     &[("n", &answer.affected.unwrap_or(0).to_string()),
                                             ("took", &took_text(*took))])}}]}),
            Some(Last::Running { connection, .. }) => json!({"rows": [{"id": "r0", "cells": {"c0":
                fill(self.words.running_on, &[("name", connection)])}}]}),
            Some(Last::Failed { why, .. }) => {
                json!({"rows": [{"id": "r0", "cells": {"c0": shortened(&one_line(why), REASON_MOST)}}]})
            }
            None => json!({"rows": []}),
        }
    }

    fn history(&self) -> Vec<Ran> {
        self.folder.as_ref().map_or_else(Vec::new, |dir| {
            kept::read(&dir.join(kept::HISTORY_FILE), kept::HISTORY_MOST)
        })
    }

    fn history_rows(&self, params: &Value) -> Value {
        let words = self.words;
        let filter = params
            .get("filter")
            .and_then(Value::as_str)
            .and_then(|filter| {
                words
                    .history_filters
                    .iter()
                    .position(|name| *name == filter)
            })
            .unwrap_or(0);
        let all = self.history();
        let mut counts = [0_usize; 3];
        let mut rows = Vec::new();
        for (n, ran) in all.iter().enumerate().rev() {
            let classes = [true, ran.error.is_some(), ran.by.is_some()];
            for (count, on) in counts.iter_mut().zip(classes) {
                *count += usize::from(on);
            }
            if !classes[filter] {
                continue;
            }
            let by = match (&ran.by, &ran.error) {
                (_, Some(_)) => json!({"text": words.failed, "color": "red"}),
                (Some(agent), None) => json!({"text": agent, "color": "blue"}),
                (None, None) => json!({"text": words.you, "color": "green"}),
            };
            let mut cells = json!({
                "when": ran.at,
                "connection": ran.connection,
                "sql": shortened(&one_line(&ran.sql), CELL_MOST),
                "took": took_text(Duration::from_millis(ran.took)),
                "by": by,
            });
            if let Some(rows) = ran.rows {
                cells["rows"] = json!(rows);
            }
            rows.push(json!({"id": format!("h{n}{SEP}{}", ran.at), "cells": cells}));
        }
        let counts: serde_json::Map<String, Value> = words
            .history_filters
            .iter()
            .zip(counts)
            .map(|(name, count)| ((*name).to_owned(), json!(count)))
            .collect();
        json!({"rows": rows, "counts": counts})
    }

    fn stats(&self, params: &Value) -> Result<Value> {
        let words = self.words;
        if rpc::text(params, "view")? != TABLES {
            bail!("no numbers for this view");
        }
        let connections = self.connections();
        let failing = connections
            .iter()
            .filter(|one| matches!(self.state_of(&one.name), Some((State::Failing(_), _))))
            .count();
        let writes = connections.iter().filter(|one| self.writes_on(one)).count();
        let tables: usize = guard(&self.schemas)
            .values()
            .map(|read| {
                read.schemas
                    .iter()
                    .map(|(_, tables)| tables.len())
                    .sum::<usize>()
            })
            .sum();
        let midnight = chrono::Local::now()
            .date_naive()
            .and_hms_opt(0, 0, 0)
            .and_then(|at| at.and_local_timezone(chrono::Local).earliest())
            .map_or(0, |at| at.timestamp_millis());
        let today = self
            .history()
            .iter()
            .filter(|ran| ran.at >= midnight)
            .count();
        let toned = |label: &str, value: usize, tone: &str| {
            let mut stat = json!({"label": label, "value": value, "kind": "number"});
            if value > 0 {
                stat["tone"] = json!(tone);
            }
            stat
        };
        Ok(json!({"stats": [
            {"label": words.connections, "value": connections.len(), "kind": "number"},
            toned(words.failing, failing, "red"),
            toned(words.writes_on, writes, "yellow"),
            {"label": words.tables, "value": tables, "kind": "number"},
            {"label": words.today, "value": today, "kind": "number"}
        ]}))
    }

    // ---- Details ----

    fn row(&self, params: &Value) -> Result<Value> {
        let words = self.words;
        let view = rpc::text(params, "view")?;
        let id = rpc::text(params, "id")?;
        match view {
            TABLES => {
                let parts: Vec<&str> = id.split(SEP).collect();
                match parts.as_slice() {
                    ["c", name] => Ok(self.connection_details(&self.connection(name)?)),
                    ["s", name, schema] => Ok(self.schema_details(name, schema)),
                    ["t", name, schema, table] => self.table_details(name, schema, table, id),
                    _ => bail!("{}", words.no_row),
                }
            }
            ROWS => {
                let preview = guard(&self.preview).clone().context(words.no_row)?;
                let n: usize = id
                    .strip_prefix('r')
                    .and_then(|n| n.parse().ok())
                    .context(words.no_row)?;
                let connection = self.connection(&preview.connection)?;
                let answer = self.page(
                    &connection,
                    &preview,
                    (n, 1, DETAIL_VALUE_MOST),
                    Instant::now() + ASKED_BUDGET,
                )?;
                let values = answer.rows.first().context(words.no_row)?;
                Ok(row_details(&preview.table, &answer.columns, values))
            }
            RESULT => match &*guard(&self.last) {
                Some(Last::Done {
                    connection,
                    sql,
                    answer,
                    took,
                }) => {
                    let n: usize = id
                        .strip_prefix('r')
                        .and_then(|n| n.parse().ok())
                        .unwrap_or(0);
                    let mut details = match answer.rows.get(n) {
                        Some(values) => row_details(connection, &answer.columns, values),
                        None => json!({"title": connection, "fields": [], "text": ""}),
                    };
                    let more = if answer.more { words.more_rows } else { "" };
                    details["text"] = json!(format!(
                        "{}{}\n\n{} · {}{more}",
                        details["text"].as_str().unwrap_or_default(),
                        sql,
                        took_text(*took),
                        fill(
                            by_count(answer.rows.len(), words.rows_one, words.rows_n),
                            &[("n", &answer.rows.len().to_string())]
                        )
                    ));
                    Ok(details)
                }
                Some(Last::Failed {
                    connection,
                    sql,
                    why,
                }) => Ok(
                    json!({"title": connection, "fields": [], "text": format!("{why}\n\n{sql}")}),
                ),
                Some(Last::Running { connection, sql }) => {
                    Ok(json!({"title": connection, "fields": [], "text": sql}))
                }
                None => bail!("{}", words.no_row),
            },
            HISTORY => {
                let (n, at) = id
                    .strip_prefix('h')
                    .and_then(|rest| rest.split_once(SEP))
                    .context(words.no_row)?;
                let n: usize = n.parse().context(words.no_row)?;
                let all = self.history();
                let ran = all
                    .get(n)
                    .filter(|ran| ran.at.to_string() == at)
                    .context(words.no_row)?;
                let mut fields = vec![
                    json!({"label": words.connection, "value": ran.connection}),
                    json!({"label": words.when, "value": when_text(ran.at)}),
                    json!({"label": words.took, "value": took_text(Duration::from_millis(ran.took))}),
                    json!({"label": words.by, "value": ran.by.clone().unwrap_or_else(|| words.you.to_owned())}),
                    json!({"label": words.run_as, "value": if ran.changing { words.run_choices[1] } else { words.run_choices[0] }}),
                ];
                if let Some(rows) = ran.rows {
                    fields.push(json!({"label": words.rows_count, "value": rows.to_string()}));
                }
                let mut text = ran.sql.clone();
                if let Some(error) = &ran.error {
                    let _ = write!(text, "\n\n{}: {error}", words.failed);
                }
                Ok(json!({"title": ran.connection, "fields": fields, "text": text}))
            }
            view => bail!("no table {view:?}"),
        }
    }

    fn connection_details(&self, connection: &Connection) -> Value {
        let words = self.words;
        let (state, _) = self.state_text(connection);
        let mut fields = vec![
            (words.engine, connection.engine.clone()),
            (words.address, connection.address.clone()),
            (words.database, connection.database.clone()),
            (words.user, connection.user.clone()),
            (
                "TLS",
                Tls::from_name(&connection.tls)
                    .map_or_else(|| connection.tls.clone(), |tls| tls.name().to_owned()),
            ),
            (words.state, state),
            (
                words.from,
                if connection.from_settings {
                    words.from_settings.to_owned()
                } else {
                    words.from_here.to_owned()
                },
            ),
        ];
        if let Some(secret) = &connection.password_secret {
            fields.push((words.password, format!("{} ({secret})", words.secret_kept)));
        }
        if let Some(variable) = &connection.password_env {
            fields.push((words.password, format!("${variable}")));
        }
        let fields: Vec<Value> = fields
            .into_iter()
            .filter(|(_, value)| !value.is_empty())
            .map(|(label, value)| json!({"label": label, "value": value}))
            .collect();
        json!({"title": connection.name, "fields": fields, "text": words.connection_note})
    }

    fn schema_details(&self, name: &str, schema: &str) -> Value {
        let schemas = guard(&self.schemas);
        let tables: Vec<String> = schemas
            .get(name)
            .and_then(|read| read.schemas.iter().find(|(each, _)| each == schema))
            .map(|(_, tables)| tables.iter().map(|table| table.name.clone()).collect())
            .unwrap_or_default();
        json!({"title": schema, "fields": [
            {"label": self.words.connection, "value": name},
            {"label": self.words.tables, "value": tables.len().to_string()}
        ], "text": tables.join("\n")})
    }

    fn table_details(&self, name: &str, schema: &str, table: &str, id: &str) -> Result<Value> {
        let words = self.words;
        let connection = self.connection(name)?;
        let (key, columns, indexes, foreign) =
            self.with_link(&connection, Instant::now() + ASKED_BUDGET, |link, _| {
                // An engine whose tables are keys (Redis) says what a key is instead.
                if let Some(key) = link.key(schema, table, DETAIL_VALUE_MOST)? {
                    return Ok((Some(key), Vec::new(), Vec::new(), Vec::new()));
                }
                Ok((
                    None,
                    link.columns(schema, table)?,
                    link.indexes(schema, table)?,
                    link.foreign_keys(schema, table)?,
                ))
            })?;
        if let Some(key) = key {
            return Ok(self.key_details(name, schema, table, id, &key));
        }
        let mut text = format!("{}\n", words.columns);
        for column in &columns {
            let _ = write!(text, "  {}  {}", column.name, column.kind);
            if !column.nullable {
                text.push_str("  NOT NULL");
            }
            if let Some(default) = &column.default {
                let _ = write!(text, "  DEFAULT {}", one_line(default));
            }
            if let Some(key) = column.key {
                let _ = write!(text, "  {} {key}", words.key);
            }
            text.push('\n');
        }
        if !indexes.is_empty() {
            let _ = write!(text, "\n{}\n", words.indexes);
            for index in &indexes {
                let unique = if index.unique { " UNIQUE" } else { "" };
                let _ = writeln!(
                    text,
                    "  {}{unique} ({})",
                    index.name,
                    index.columns.join(", ")
                );
            }
        }
        if !foreign.is_empty() {
            let _ = write!(text, "\n{}\n", words.foreign_keys);
            for key in &foreign {
                let _ = writeln!(
                    text,
                    "  ({}) → {} ({})",
                    key.columns.join(", "),
                    key.table,
                    key.to.join(", ")
                );
            }
        }
        let mut fields = vec![
            json!({"label": words.connection, "value": name}),
            json!({"label": words.schema_label, "value": schema}),
        ];
        if let Some(count) = guard(&self.counts).get(id) {
            fields.push(json!({"label": words.rows_counted, "value": count}));
        }
        Ok(json!({"title": table, "fields": fields, "text": text}))
    }

    /// A key's details: its type, length, time to live, encoding and memory, then its value.
    fn key_details(&self, name: &str, schema: &str, table: &str, id: &str, key: &Key) -> Value {
        let words = self.words;
        let mut fields = vec![
            json!({"label": words.connection, "value": name}),
            json!({"label": words.schema_label, "value": schema}),
            json!({"label": words.kind, "value": key.kind}),
        ];
        if let Some(length) = key.length {
            fields.push(json!({"label": words.length, "value": length.to_string()}));
        }
        fields.push(json!({"label": words.time_to_live, "value": key
            .expires_in
            .map_or_else(|| words.no_expiry.to_owned(), left_text)}));
        if !key.encoding.is_empty() {
            fields.push(json!({"label": words.encoding, "value": key.encoding}));
        }
        if let Some(bytes) = key.bytes {
            fields.push(json!({"label": words.size, "value": size_text(bytes)}));
        }
        if let Some(count) = guard(&self.counts).get(id) {
            fields.push(json!({"label": words.rows_counted, "value": count}));
        }
        let mut details = json!({"title": table, "fields": fields, "text": key.value});
        // UnifyTerm 0.38 lays JSON out and colors it; an older one shows the text as it is.
        if key.json && self.hello.host_at_least(0, 38) {
            details["format"] = json!("json");
        }
        details
    }

    // ---- Actions ----

    #[allow(clippy::too_many_lines)]
    fn act(self: &Arc<Self>, params: &Value) -> Result<Value> {
        let words = self.words;
        match rpc::text(params, "action")? {
            "refresh" => {
                for connection in self.connections() {
                    self.close(&connection.name);
                }
                guard(&self.counts).clear();
                self.read_soon();
                Ok(json!({"note": words.refreshing}))
            }
            "preview" => {
                let (name, schema, table) =
                    table_of(rpc::text(params, "item")?).context(words.not_a_table)?;
                self.start_preview(name, schema, table, String::new(), String::new())
            }
            "filter" => {
                let form = |key: &str| {
                    params
                        .pointer(&format!("/form/{key}"))
                        .and_then(Value::as_str)
                        .map(|text| one_line(text).trim().to_owned())
                        .unwrap_or_default()
                };
                let (filter, order) = (form("where"), form("order"));
                if rpc::text(params, "view")? == ROWS {
                    let preview = guard(&self.preview).clone().context(words.no_preview)?;
                    self.start_preview(
                        &preview.connection,
                        &preview.schema,
                        &preview.table,
                        filter,
                        order,
                    )
                } else {
                    let (name, schema, table) =
                        table_of(rpc::text(params, "item")?).context(words.not_a_table)?;
                    self.start_preview(name, schema, table, filter, order)
                }
            }
            "count" => {
                let item = rpc::text(params, "item")?;
                let (name, schema, table) = table_of(item).context(words.not_a_table)?;
                let connection = self.connection(name)?;
                let answer =
                    self.with_link(&connection, Instant::now() + ASKED_BUDGET, |link, room| {
                        link.count(
                            schema,
                            table,
                            Bounds {
                                rows: 1,
                                value: 100,
                                within: ASKED_STATEMENT.min(self.query_within).min(room),
                            },
                        )
                    })?;
                let count = answer
                    .rows
                    .first()
                    .and_then(|row| row.first())
                    .map(|cell| cell.shown(100))
                    .unwrap_or_default();
                guard(&self.counts).insert(item.to_owned(), count.clone());
                if self.watches() {
                    self.peer.changed(TABLES, Some(&[item.to_owned()]));
                }
                let one = count.trim().parse::<u64>().unwrap_or(0);
                let said = counted_words(one, words.counted_one, words.counted);
                Ok(json!({"note": fill(said, &[("table", table), ("n", &count)])}))
            }
            "query" => {
                let form = |key: &str| {
                    params
                        .pointer(&format!("/form/{key}"))
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_owned()
                };
                let connection = self.connection(form("connection").trim())?;
                let chosen = words
                    .run_choices
                    .iter()
                    .position(|choice| *choice == form("run"))
                    .unwrap_or(0);
                self.start_statement(&connection, form("sql"), chosen)
            }
            "again" => {
                let id = rpc::text(params, "item")?;
                let (n, at) = id
                    .strip_prefix('h')
                    .and_then(|rest| rest.split_once(SEP))
                    .context(words.no_row)?;
                let n: usize = n.parse().context(words.no_row)?;
                let ran = self
                    .history()
                    .into_iter()
                    .nth(n)
                    .filter(|ran| ran.at.to_string() == at)
                    .context(words.no_row)?;
                let connection = self.connection(&ran.connection)?;
                // Again read-only: what changed data is run as changing only by the person's choice.
                self.start_statement(&connection, ran.sql, 0)
            }
            "writes" => {
                let connection = self.connection(connection_of(rpc::text(params, "item")?))?;
                self.may_change()?;
                // On the newest file: switched from what it says now.
                let on = self.writes.change(|writes| {
                    let on = !kept::writes_on(writes, &connection);
                    if on {
                        writes.insert(connection.name.clone(), connection.identity());
                    } else {
                        writes.remove(&connection.name);
                    }
                    on
                })?;
                // The open link was opened as the old switch said.
                self.close(&connection.name);
                self.tell_changed(CONNECTIONS);
                self.tell_changed(TABLES);
                let said = if on {
                    words.writes_turned_on
                } else {
                    words.writes_turned_off
                };
                Ok(json!({"note": fill(said, &[("name", &connection.name)])}))
            }
            "terminal" => {
                let connection = self.connection(connection_of(rpc::text(params, "item")?))?;
                let command = self.client_command(&connection)?;
                Ok(json!({"tab": {"title": connection.name, "command": command}}))
            }
            other => bail!("no action {other:?}"),
        }
    }

    fn start_preview(
        &self,
        name: &str,
        schema: &str,
        table: &str,
        filter: String,
        order: String,
    ) -> Result<Value> {
        let words = self.words;
        let connection = self.connection(name)?;
        let engine = Engine::from_name(&connection.engine).context("engine")?;
        // SQL: parts of one statement (a `;` outside strings would end it); Redis: a pattern.
        match engine.preview_parts(&filter, &order) {
            Ok(()) => {}
            Err(sql::PartRefused::OneStatement) => bail!("{}", words.one_statement),
            Err(sql::PartRefused::NoOrder) => bail!("{}", words.redis_no_order),
        }
        // The columns and the check of the filter share one time: UnifyTerm waits for the action.
        let until = Instant::now() + ASKED_BUDGET;
        let columns = self.with_link(&connection, until, |link, _| link.columns(schema, table))?;
        if columns.is_empty() {
            bail!("{}", fill(words.no_columns, &[("table", table)]));
        }
        let mut keys: Vec<(u32, String)> = columns
            .iter()
            .filter_map(|column| column.key.map(|key| (key, column.name.clone())))
            .collect();
        keys.sort();
        let preview = Preview {
            connection: name.to_owned(),
            schema: schema.to_owned(),
            table: table.to_owned(),
            filter,
            order,
            columns: columns
                .iter()
                .map(|column| (column.name.clone(), column.kind.clone()))
                .collect(),
            keys: keys.into_iter().map(|(_, name)| name).collect(),
        };
        // The filter is the person's SQL: tried once here, so a mistake is said now.
        self.page(&connection, &preview, (0, 1, 100), until)?;
        *guard(&self.preview) = Some(preview);
        self.manifest_again();
        self.tell_changed(ROWS);
        Ok(json!({"note": fill(words.previewing, &[("table", table)]),
                  "open": {"view": ROWS, "item": "r0"}}))
    }

    /// Runs `sql` on `connection` in the background: `chosen` is the index of the form's choice
    /// (read only, may change, may change and dangerous).
    #[allow(clippy::too_many_lines)]
    fn start_statement(
        self: &Arc<Self>,
        connection: &Connection,
        sql: String,
        chosen: usize,
    ) -> Result<Value> {
        let words = self.words;
        let engine = Engine::from_name(&connection.engine).context("engine")?;
        if engine.empty(&sql) {
            bail!("{}", words.no_statement);
        }
        let mode = if chosen == 0 {
            Mode::ReadOnly
        } else {
            Mode::MayChange
        };
        if mode == Mode::MayChange && !self.writes_on(connection) {
            bail!(
                "{}",
                fill(words.writes_are_off, &[("name", &connection.name)])
            );
        }
        if mode == Mode::MayChange
            && chosen == 1
            && let Some(why) = engine.dangerous(&sql)
        {
            bail!("{}", fill(words.dangerous_choose, &[("why", why)]));
        }
        if matches!(&*guard(&self.last), Some(Last::Running { .. })) {
            bail!("{}", words.one_running);
        }
        *guard(&self.last) = Some(Last::Running {
            connection: connection.name.clone(),
            sql: sql.clone(),
        });
        self.manifest_again();
        self.tell_changed(RESULT);
        let running = fill(words.running_on, &[("name", &connection.name)]);
        let plugin = Arc::clone(self);
        let connection = connection.clone();
        std::thread::spawn(move || {
            let started = Instant::now();
            let within = plugin.query_within;
            // Not waited for by UnifyTerm: the whole statement time, after waiting and opening.
            let until = Instant::now()
                + BUSY_WAIT
                + CONNECT_WITHIN
                + SECRET_WITHIN
                + within
                + engines::KILL_AFTER
                + END_MARGIN;
            let ran = plugin.with_link(&connection, until, |link, _| {
                link.run(
                    &sql,
                    mode,
                    Bounds {
                        rows: RESULT_ROWS,
                        value: VALUE_MOST,
                        within,
                    },
                )
            });
            let took = started.elapsed();
            let (last, rows, error) = match ran {
                Ok(answer) => {
                    let rows = answer
                        .affected
                        .or_else(|| u64::try_from(answer.rows.len()).ok());
                    let last = Last::Done {
                        connection: connection.name.clone(),
                        sql: sql.clone(),
                        answer,
                        took,
                    };
                    (last, rows, None)
                }
                Err(error) => {
                    let why = format!("{error:#}");
                    let last = Last::Failed {
                        connection: connection.name.clone(),
                        sql: sql.clone(),
                        why: why.clone(),
                    };
                    (last, None, Some(why))
                }
            };
            let note = match &last {
                Last::Done { answer, took, .. } => {
                    let count = answer
                        .affected
                        .unwrap_or(u64::try_from(answer.rows.len()).unwrap_or(0));
                    let beyond = if answer.more {
                        plugin.words.more_rows
                    } else {
                        ""
                    };
                    (
                        fill(
                            counted_words(
                                count,
                                plugin.words.done_note_one,
                                plugin.words.done_note,
                            ),
                            &[("n", &count.to_string()), ("took", &took_text(*took))],
                        ) + beyond,
                        "fine",
                    )
                }
                Last::Failed { why, .. } => (shortened(&one_line(why), REASON_MOST), "wrong"),
                Last::Running { .. } => (String::new(), "fine"),
            };
            *guard(&plugin.last) = Some(last);
            plugin.record(&Ran {
                at: now_millis(),
                connection: connection.name.clone(),
                sql,
                rows,
                took: u64::try_from(took.as_millis()).unwrap_or(u64::MAX),
                error,
                by: None,
                changing: mode == Mode::MayChange,
            });
            plugin.manifest_again();
            if plugin.watches() {
                plugin.peer.changed(RESULT, None);
                plugin.peer.changed(HISTORY, None);
                plugin.peer.status(&note.0, note.1);
            }
        });
        Ok(json!({"note": running,
                  "open": {"view": RESULT, "item": "r0"}}))
    }

    /// Appends a statement to the history (both runs write it, a line at a time).
    pub fn record(&self, ran: &Ran) {
        if let Some(dir) = &self.folder
            && let Err(error) = kept::append(&dir.join(kept::HISTORY_FILE), ran)
        {
            // Not kept: said where it can be seen (UnifyTerm's log for a run that tells nothing).
            let why = format!("history.jsonl: {error:#}");
            if self.watches() {
                self.peer.status(&why, "wrong");
            } else {
                eprintln!("{why}");
            }
        }
    }

    /// The engine's own client for a tab, with every value after its option; no password.
    fn client_command(&self, connection: &Connection) -> Result<Vec<String>> {
        let words = self.words;
        let engine = Engine::from_name(&connection.engine).context(words.no_client)?;
        for value in [&connection.database, &connection.user] {
            if value.starts_with('-') {
                bail!("{}", words.dash_refused);
            }
        }
        if engine == Engine::Postgres && read_as_conninfo(&connection.database) {
            bail!("{}", words.conninfo_refused);
        }
        let name = match engine {
            Engine::Postgres => "psql",
            Engine::Mysql => "mysql",
            Engine::Sqlite => "sqlite3",
            Engine::Redis => "redis-cli",
        };
        let program = ut_plugin_kit::command::Program::from_setting(None, name, name)
            .map_err(|_| anyhow::anyhow!("{}", fill(words.client_missing, &[("name", name)])))?;
        let mut command = vec![program.program.to_string_lossy().into_owned()];
        let mut option = |flag: &str, value: &str| {
            if !value.is_empty() {
                command.push(flag.to_owned());
                command.push(value.to_owned());
            }
        };
        match engine {
            Engine::Postgres | Engine::Mysql => {
                let (host, port) = self.target_address(connection, engine)?;
                option("-h", &host);
                option(
                    if engine == Engine::Postgres {
                        "-p"
                    } else {
                        "-P"
                    },
                    &port.to_string(),
                );
                option(
                    if engine == Engine::Postgres {
                        "-U"
                    } else {
                        "-u"
                    },
                    &connection.user,
                );
                option(
                    if engine == Engine::Postgres {
                        "-d"
                    } else {
                        "-D"
                    },
                    &connection.database,
                );
                if engine == Engine::Mysql
                    && (connection.password_secret.is_some() || connection.password_env.is_some())
                {
                    // The client asks for the password in the tab.
                    command.push("-p".to_owned());
                }
            }
            Engine::Redis => {
                let (host, port) = self.target_address(connection, engine)?;
                let tls = Tls::from_name(&connection.tls).is_some_and(|tls| tls.used_for(&host));
                option("-h", &host);
                option("-p", &port.to_string());
                option("--user", &connection.user);
                option("-n", connection.database.trim());
                if tls {
                    command.push("--tls".to_owned());
                }
                if connection.password_secret.is_some() || connection.password_env.is_some() {
                    // The client asks for the password in the tab.
                    command.push("--askpass".to_owned());
                }
            }
            Engine::Sqlite => {
                if !self.writes_on(connection) {
                    command.push("-readonly".to_owned());
                }
                command.push(
                    kept_a_path(expanded(&connection.address))
                        .to_string_lossy()
                        .into_owned(),
                );
            }
        }
        Ok(command)
    }

    fn target_address(&self, connection: &Connection, engine: Engine) -> Result<(String, u16)> {
        let default = engine.default_port().unwrap_or_default();
        let (host, port) = engines::host_port(&connection.address, default)?;
        if host.starts_with('-') {
            bail!("{}", self.words.dash_refused);
        }
        Ok((host, port))
    }

    // ---- The connections view ----

    #[allow(clippy::too_many_lines)]
    fn sources_asked(&self, method: &str, params: &Value) -> Result<Value> {
        let words = self.words;
        let asked = Asked::read(params)?;
        if asked.view != CONNECTIONS {
            bail!("no sources view {:?}", asked.view);
        }
        match method {
            "sources/list" => {
                self.read_if_old();
                Ok(sources::listed(&self.entries(), &[]))
            }
            "sources/add" => self.add(&asked),
            "sources/update" => {
                let id = asked.id()?.to_owned();
                if self.named.iter().any(|one| one.name == id) {
                    bail!("{}", words.in_settings);
                }
                self.may_change()?;
                // On the newest file: what another run changed meanwhile stays.
                self.added.change(|added| -> Result<()> {
                    let one = added
                        .iter_mut()
                        .find(|one| one.name == id)
                        .with_context(|| words.gone)?;
                    let mut changed = one.clone();
                    if asked.fields.contains_key("address") {
                        one_line(asked.text("address"))
                            .trim()
                            .clone_into(&mut changed.address);
                    }
                    if asked.fields.contains_key("database") {
                        one_line(asked.text("database"))
                            .trim()
                            .clone_into(&mut changed.database);
                    }
                    if asked.fields.contains_key("user") {
                        one_line(asked.text("user"))
                            .trim()
                            .clone_into(&mut changed.user);
                    }
                    if asked.fields.contains_key("tls") {
                        changed.tls = one_line(asked.text("tls")).trim().to_lowercase();
                    }
                    if asked.fields.contains_key("keys") {
                        one_line(asked.text("keys"))
                            .trim()
                            .clone_into(&mut changed.keys);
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
                    check(&changed, words)?;
                    *one = changed;
                    Ok(())
                })??;
                self.close(&id);
                guard(&self.schemas).remove(&id);
                self.forget_preview(&id);
                self.tell_changed(CONNECTIONS);
                self.tell_changed(TABLES);
                self.read_soon();
                Ok(json!({"note": words.changed}))
            }
            "sources/remove" => {
                let id = asked.id()?.to_owned();
                if self.named.iter().any(|one| one.name == id) {
                    bail!("{}", words.in_settings);
                }
                self.may_change()?;
                self.added.change(|added| -> Result<()> {
                    let at = added
                        .iter()
                        .position(|one| one.name == id)
                        .with_context(|| words.gone)?;
                    added.remove(at);
                    Ok(())
                })??;
                self.close(&id);
                guard(&self.schemas).remove(&id);
                // Writes on for a name removed are not on for a new connection of that name.
                let saved = self.writes.change(|writes| writes.remove(&id)).map(drop);
                self.forget_preview(&id);
                self.manifest_again();
                self.tell_changed(CONNECTIONS);
                self.tell_changed(TABLES);
                // Removed either way; a writes file not saved is said, not hidden.
                let note = match saved {
                    Ok(()) => words.removed.to_owned(),
                    Err(error) => format!("{}; writes.json: {error:#}", words.removed),
                };
                Ok(json!({"note": note}))
            }
            other => bail!("no method {other:?}"),
        }
    }

    fn add(&self, asked: &Asked) -> Result<Value> {
        let words = self.words;
        let name = one_line(asked.text("name")).trim().to_owned();
        self.may_change()?;
        let password_secret = match asked.fields.get("password") {
            Some(FieldValue::Secret(secret)) => Some(secret.clone()),
            _ => None,
        };
        let engine = one_line(asked.text("engine")).trim().to_lowercase();
        let connection = Connection {
            name: name.clone(),
            engine: Engine::from_name(&engine).map_or(engine, |engine| engine.name().to_owned()),
            address: one_line(asked.text("address")).trim().to_owned(),
            database: one_line(asked.text("database")).trim().to_owned(),
            user: one_line(asked.text("user")).trim().to_owned(),
            password_secret,
            password_env: None,
            tls: one_line(asked.text("tls")).trim().to_lowercase(),
            keys: one_line(asked.text("keys")).trim().to_owned(),
            from_settings: false,
        };
        check(&connection, words)?;
        // On the newest file: a name another run took meanwhile is refused.
        self.added.change(|added| {
            let taken = self
                .named
                .iter()
                .chain(added.iter())
                .any(|one| one.name == name);
            if taken {
                bail!("{}", words.taken);
            }
            added.push(connection);
            Ok(())
        })??;
        // A link or writes of one removed under this name are not this one's.
        self.close(&name);
        self.manifest_again();
        self.tell_changed(CONNECTIONS);
        self.tell_changed(TABLES);
        self.read_soon();
        Ok(json!({"id": name, "note": words.added}))
    }

    fn forget_preview(&self, name: &str) {
        let mut preview = guard(&self.preview);
        if preview
            .as_ref()
            .is_some_and(|preview| preview.connection == name)
        {
            *preview = None;
            drop(preview);
            self.manifest_again();
            self.tell_changed(ROWS);
        }
    }

    fn entries(&self) -> Vec<Entry> {
        let schemas = guard(&self.schemas).clone();
        self.connections()
            .into_iter()
            .map(|connection| {
                let (state, tone) = self.state_text(&connection);
                let mut fields = vec![
                    ("name".to_owned(), FieldValue::Text(connection.name.clone())),
                    (
                        "engine".to_owned(),
                        FieldValue::Text(connection.engine.clone()),
                    ),
                    (
                        "address".to_owned(),
                        FieldValue::Text(connection.address.clone()),
                    ),
                    (
                        "database".to_owned(),
                        FieldValue::Text(connection.database.clone()),
                    ),
                    ("user".to_owned(), FieldValue::Text(connection.user.clone())),
                    ("tls".to_owned(), FieldValue::Text(connection.tls.clone())),
                    ("keys".to_owned(), FieldValue::Text(connection.keys.clone())),
                ];
                if let Some(secret) = &connection.password_secret {
                    fields.push(("password".to_owned(), FieldValue::Secret(secret.clone())));
                }
                let read = schemas.get(&connection.name);
                Entry {
                    id: connection.name.clone(),
                    fields,
                    from: if connection.from_settings {
                        sources::From::Settings
                    } else {
                        sources::From::Here
                    },
                    state: Some((state, tone)),
                    read: self.state_of(&connection.name).map(|(_, at)| at),
                    count: read.map(|read| {
                        u64::try_from(
                            read.schemas
                                .iter()
                                .map(|(_, tables)| tables.len())
                                .sum::<usize>(),
                        )
                        .unwrap_or(u64::MAX)
                    }),
                }
            })
            .collect()
    }
}

/// A connection as given: a name, a known engine, an address it can be, a TLS mode.
fn check(connection: &Connection, words: &Words) -> Result<()> {
    if connection.name.is_empty() || connection.name.contains(SEP) {
        bail!("{}", words.name_needed);
    }
    let engine = Engine::from_name(&connection.engine)
        .with_context(|| fill(words.bad_engine, &[("engine", &connection.engine)]))?;
    if Tls::from_name(&connection.tls).is_none() {
        bail!("{}", fill(words.bad_tls, &[("tls", &connection.tls)]));
    }
    match engine {
        Engine::Sqlite => {
            let path = expanded(&connection.address);
            if connection.address.trim().is_empty() || !path.is_file() {
                bail!(
                    "{}",
                    fill(words.no_file, &[("path", &path.to_string_lossy())])
                );
            }
        }
        Engine::Postgres | Engine::Mysql | Engine::Redis => {
            engines::host_port(
                &connection.address,
                engine.default_port().unwrap_or_default(),
            )
            .map_err(|_| anyhow::anyhow!("{}", words.not_an_address))?;
            if engine == Engine::Redis
                && engines::redis::database_number(&connection.database).is_none()
            {
                bail!("{}", words.redis_database);
            }
        }
    }
    Ok(())
}

/// The connections the setting `connections` names, and what in it could not be read.
fn named_connections(setting: Option<&Value>, words: &Words) -> (Vec<Connection>, Vec<String>) {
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
        let engine = text("engine").to_lowercase();
        let connection = Connection {
            name: text("name"),
            engine: Engine::from_name(&engine).map_or(engine, |engine| engine.name().to_owned()),
            address: text("address"),
            database: text("database"),
            user: text("user"),
            password_secret: None,
            password_env: Some(text("password_env")).filter(|name| !name.is_empty()),
            tls: text("tls").to_lowercase(),
            keys: text("keys"),
            from_settings: true,
        };
        if let Err(error) = check(&connection, words) {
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

/// `~` at the start is the home folder.
fn expanded(path: &str) -> PathBuf {
    let path = path.trim();
    if let Some(rest) = path.strip_prefix("~/").or_else(|| path.strip_prefix("~\\"))
        && let Some(home) = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"))
    {
        return PathBuf::from(home).join(rest);
    }
    PathBuf::from(path)
}

fn file_length(path: &Path) -> u64 {
    std::fs::metadata(path).map_or(0, |meta| meta.len())
}

/// Whether psql would read `database`, given to `-d`, as a connection string (`=` in it, or a
/// URI prefix): then it could name another host or other options.
fn read_as_conninfo(database: &str) -> bool {
    let database = database.to_ascii_lowercase();
    database.contains('=')
        || database.starts_with("postgres://")
        || database.starts_with("postgresql://")
}

/// A SQLite file's path as the sqlite3 shell takes it as a path: not an option (`-`), not a URI
/// (the shell opens `file:` URIs).
fn kept_a_path(path: PathBuf) -> PathBuf {
    let shown = path.to_string_lossy().to_ascii_lowercase();
    if shown.starts_with('-') || shown.starts_with("file:") {
        Path::new(".").join(path)
    } else {
        path
    }
}

/// Runs `work`; a panic in it becomes an error ("the driver stopped: …"), and `true` says it
/// panicked.
fn unpanicked<T>(work: impl FnOnce() -> Result<T>) -> (Result<T>, bool) {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(work)) {
        Ok(done) => (done, false),
        Err(panicked) => {
            let why = panicked
                .downcast_ref::<String>()
                .map(String::as_str)
                .or_else(|| panicked.downcast_ref::<&str>().copied())
                .unwrap_or("panic")
                .to_owned();
            (Err(anyhow::anyhow!("the driver stopped: {why}")), true)
        }
    }
}

/// Locks `slot`, waiting at most `within` for another request using it.
fn lock_within(slot: &Slot, within: Duration) -> Option<MutexGuard<'_, Option<Opened>>> {
    let until = Instant::now() + within;
    loop {
        match slot.try_lock() {
            Ok(held) => return Some(held),
            Err(std::sync::TryLockError::Poisoned(poisoned)) => return Some(poisoned.into_inner()),
            Err(std::sync::TryLockError::WouldBlock) if Instant::now() < until => {
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(std::sync::TryLockError::WouldBlock) => return None,
        }
    }
}

fn table_id(connection: &str, schema: &str, table: &str) -> String {
    format!("t{SEP}{connection}{SEP}{schema}{SEP}{table}")
}

/// A table row's connection, schema and table.
fn table_of(id: &str) -> Option<(&str, &str, &str)> {
    let mut parts = id.split(SEP);
    match (
        parts.next(),
        parts.next(),
        parts.next(),
        parts.next(),
        parts.next(),
    ) {
        (Some("t"), Some(name), Some(schema), Some(table), None) => Some((name, schema, table)),
        _ => None,
    }
}

/// The connection a row is of: a row of the connections view is its name; a row of the tables
/// view names it after its kind.
fn connection_of(id: &str) -> &str {
    let mut parts = id.split(SEP);
    match (parts.next(), parts.next()) {
        (Some("c" | "s" | "t"), Some(name)) => name,
        _ => id,
    }
}

fn columns_json(columns: &[(String, String)]) -> Vec<Value> {
    columns
        .iter()
        .enumerate()
        .map(|(n, (name, _))| json!({"id": format!("c{n}"), "title": name, "kind": "text"}))
        .collect()
}

fn cells_json(values: &[Cell]) -> Value {
    let cells: serde_json::Map<String, Value> = values
        .iter()
        .enumerate()
        .map(|(n, cell)| (format!("c{n}"), json!(one_line(&cell.shown(CELL_MOST)))))
        .collect();
    Value::Object(cells)
}

fn row_details(title: &str, columns: &[(String, String)], values: &[Cell]) -> Value {
    let mut text = String::new();
    for ((name, kind), cell) in columns.iter().zip(values) {
        let shown = match cell {
            Cell::Bytes { bytes, hex } => format!("{hex} ({bytes} bytes)"),
            other => other.shown(DETAIL_VALUE_MOST),
        };
        let kind = if kind.is_empty() {
            String::new()
        } else {
            format!(" ({kind})")
        };
        let _ = writeln!(text, "{name}{kind}:\n  {}\n", shown.replace('\n', "\n  "));
    }
    json!({"title": title, "fields": [], "text": text})
}

fn size_text(bytes: i64) -> String {
    const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    #[allow(clippy::cast_precision_loss)]
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

/// A time to live as shown: `1h 5m`, `42s` (seconds left out past an hour).
fn left_text(millis: i64) -> String {
    let seconds = u64::try_from(millis / 1000).unwrap_or(0);
    let seconds = if seconds >= 3600 {
        seconds / 60 * 60
    } else {
        seconds
    };
    humantime::format_duration(Duration::from_secs(seconds)).to_string()
}

fn took_text(took: Duration) -> String {
    let millis = took.as_millis();
    if millis < 1000 {
        format!("{millis} ms")
    } else {
        format!("{:.1} s", took.as_secs_f64())
    }
}

fn when_text(millis: i64) -> String {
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
            "stats/get" if plugin.tree() => Ok(plugin.stats(params)?),
            "action/run" => Ok(plugin.act(params)?),
            "tool/call" => Ok(tools::call(plugin, params)),
            method @ ("sources/list" | "sources/add" | "sources/update" | "sources/remove")
                if plugin.hello.host_at_least(SOURCES_FROM.0, SOURCES_FROM.1) =>
            {
                Ok(plugin.sources_asked(method, params)?)
            }
            other => Err(Refusal::no_method(other)),
        }
    }

    /// For the web page: schemas read when asked, nothing told, the connections and the writes
    /// switched on the newest files.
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
                plugin.read_all();
                if !rpc::rest(&woken, READ_EVERY) {
                    return;
                }
            }
        });
    }

    fn stop(&self) {
        *guard(&self.0.wake) = None;
        let names: Vec<String> = guard(&self.0.open).keys().cloned().collect();
        for name in names {
            self.0.close(&name);
        }
    }
}

fn main() {
    rpc::serve("db", |hello, peer| {
        Shared(Arc::new(Plugin::greeted(hello, peer)))
    });
}

/// A count's words (`one` for 1), for a count the database gives as a `u64`.
fn counted_words<'a>(n: u64, one: &'a str, many: &'a str) -> &'a str {
    by_count(usize::try_from(n).unwrap_or(usize::MAX), one, many)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_for_a_client_stay_values() {
        for database in [
            "shop host=elsewhere.example",
            "postgres://elsewhere.example/shop",
            "PostgreSQL://x",
        ] {
            assert!(read_as_conninfo(database), "{database}");
        }
        for database in ["shop", "my-db", "商店", ""] {
            assert!(!read_as_conninfo(database), "{database}");
        }
        assert_eq!(
            kept_a_path(PathBuf::from("-x.db")),
            Path::new(".").join("-x.db")
        );
        assert_eq!(
            kept_a_path(PathBuf::from("FILE:x.db?mode=rw")),
            Path::new(".").join("FILE:x.db?mode=rw")
        );
        assert_eq!(
            kept_a_path(PathBuf::from("shop.db")),
            PathBuf::from("shop.db")
        );
    }

    #[test]
    fn a_panic_in_the_work_is_an_error() {
        let (done, panicked) = unpanicked(|| -> Result<u8> { panic!("bad packet {}", 7) });
        assert!(panicked);
        assert_eq!(
            done.expect_err("failed").to_string(),
            "the driver stopped: bad packet 7"
        );
        let (done, panicked) = unpanicked(|| -> Result<u8> { panic!("plain") });
        assert!(panicked);
        assert_eq!(
            done.expect_err("failed").to_string(),
            "the driver stopped: plain"
        );
        let (done, panicked) = unpanicked(|| -> Result<u8> { bail!("refused") });
        assert!(!panicked);
        assert_eq!(done.expect_err("failed").to_string(), "refused");
        assert_eq!(unpanicked(|| Ok(3)).0.expect("fine"), 3);
    }

    #[test]
    fn row_ids_are_read_back() {
        let id = table_id("shop", "public", "a\u{1e}b");
        assert_eq!(table_of(&id), Some(("shop", "public", "a\u{1e}b")));
        assert_eq!(table_of("s\u{1f}shop\u{1f}public"), None);
        assert_eq!(connection_of(&id), "shop");
        assert_eq!(connection_of("c\u{1f}shop"), "shop");
        assert_eq!(connection_of("shop"), "shop");
    }

    #[test]
    fn sizes_and_times_are_shown() {
        assert_eq!(size_text(512), "512 B");
        assert_eq!(size_text(1536), "1.5 KiB");
        assert_eq!(size_text(3 * 1024 * 1024 * 1024), "3.0 GiB");
        assert_eq!(took_text(Duration::from_millis(42)), "42 ms");
        assert_eq!(took_text(Duration::from_millis(2500)), "2.5 s");
    }
}
