//! UnifyTerm's Temporal plugin: the workflows of a namespace (running, failed, timed out), why one
//! is stuck (its pending activity and last failure), its history as a timeline, the task queues
//! and their workers, and signal, cancel and terminate when the person says so. Everything goes
//! through the `temporal` CLI, so addresses, keys, certificates and codec servers stay in its
//! configuration (`docs/design-temporal.md`).
//!
//! In a window's run the workflows are read in the background every `refresh_seconds` (running
//! ones each time, ended ones every minute), answered from the last read, and UnifyTerm is told
//! when they changed. Details, a timeline and a search are read when asked. A run for agents
//! (`ut mcp`) reads only when a tool is called, and writes nothing to the plugin's folder.

mod cli;
mod history;
mod kept;
mod model;
mod tools;
mod words;

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result, bail};
use serde_json::{Value, json};
use ut_plugin_kit::command::Program;
use ut_plugin_kit::kept::Kept as KeptFile;
use ut_plugin_kit::rpc::{self, ASKED_WITHIN, Hello, Peer, Refusal, StartedFor};
use ut_plugin_kit::sources::{self, Asked, Entry, FieldValue};
use ut_plugin_kit::text::{one_line, shortened};

use crate::cli::Cli;
use crate::kept::{Connection, Writes};
use crate::model::{Counted, Pending, Queue, Status, Workflow};
use crate::words::Words;

pub const WORKFLOWS: &str = "workflows";
pub const TIMELINE: &str = "timeline";
pub const QUEUES: &str = "queues";
pub const CONNECTIONS: &str = "connections";
/// The rule naming the timeline's states.
const LANES_RULE: &str = "lanes";
const REFRESH_DEFAULT: u64 = 10;
/// Ended workflows are read again this often (they change only when one more ends).
const ENDED_EVERY: Duration = Duration::from_secs(60);
/// How far back ended workflows are listed.
pub const ENDED_DAYS: i64 = 7;
/// The most running, and ended, workflows listed for a connection.
pub const LISTED_MOST: usize = 1000;
/// One read of a list in the background, and one read the person waits for (UnifyTerm waits
/// about 10 s for an answer).
const READ_WITHIN: Duration = Duration::from_secs(20);
const ASKED_READ_WITHIN: Duration = ut_plugin_kit::rpc::ASKED_WITHIN;
/// A write the person asked for.
const WRITE_WITHIN: Duration = Duration::from_secs(20);
/// Task queues described for each connection, and how long a read of them stands.
pub const QUEUES_MOST: usize = 20;
const QUEUES_FRESH: Duration = Duration::from_secs(30);
/// How often UnifyTerm reads a shown timeline, and the queues, again.
const TIMELINE_REFRESH: u64 = 10;
const QUEUES_REFRESH: u64 = 30;
/// Bytes of a result or input shown in details.
const SHOWN_MOST: usize = 16 * 1024;
/// UnifyTerm versions: sources views, numbers above a table, timelines.
const SOURCES_FROM: (u64, u64) = (0, 21);
const NUMBERS_FROM: (u64, u64) = (0, 25);
const TIMELINES_FROM: (u64, u64) = (0, 26);

/// Each queue read: its description, or why it could not be described.
type Described = BTreeMap<(String, String), std::result::Result<Queue, String>>;

fn guard<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

pub fn now_millis() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

/// The filters of the workflows view, in the order of `Words::filters`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Filter {
    Running,
    Failed,
    TimedOut,
    All,
}

impl Filter {
    pub const ALL: [Self; 4] = [Self::Running, Self::Failed, Self::TimedOut, Self::All];

    fn named(name: Option<&str>, words: &Words) -> Self {
        name.and_then(|name| {
            words
                .filters
                .iter()
                .position(|each| *each == name)
                .map(|at| Self::ALL[at])
        })
        .unwrap_or(Self::Running)
    }

    fn holds(self, workflow: &Workflow) -> bool {
        match self {
            Self::Running => workflow.status == Status::Running,
            Self::Failed => workflow.status == Status::Failed,
            Self::TimedOut => workflow.status == Status::TimedOut,
            Self::All => true,
        }
    }

    /// Its visibility query, ended workflows since `since` (RFC 3339).
    pub fn query(self, since: &str) -> String {
        match self {
            Self::Running => "ExecutionStatus = 'Running'".to_owned(),
            Self::Failed => format!("ExecutionStatus = 'Failed' AND CloseTime > '{since}'"),
            Self::TimedOut => format!("ExecutionStatus = 'TimedOut' AND CloseTime > '{since}'"),
            Self::All => format!("ExecutionStatus = 'Running' OR CloseTime > '{since}'"),
        }
    }
}

/// When ended workflows are listed from: [`ENDED_DAYS`] ago, to the second.
pub fn since_text() -> String {
    (chrono::Utc::now() - chrono::Duration::days(ENDED_DAYS))
        .format("%Y-%m-%dT%H:%M:%SZ")
        .to_string()
}

/// Text a search can send in a visibility query: no quote, backslash or control character (never
/// escaped: refused, and the rows read are filtered here instead).
pub fn searchable(query: &str) -> bool {
    !query.is_empty()
        && !query
            .chars()
            .any(|c| c == '\'' || c == '"' || c == '\\' || c == '`' || c.is_control())
}

/// One connection's last read.
#[derive(Debug, Clone, Default, PartialEq)]
struct Read {
    /// When it was made, in milliseconds.
    at: i64,
    running: Vec<Workflow>,
    ended: Vec<Workflow>,
    /// The counts, when a list was cut; none: the lists are whole.
    running_count: Option<u64>,
    ended_counted: Option<Counted>,
    error: Option<String>,
}

impl Read {
    fn count(&self, filter: Filter) -> u64 {
        let listed = |filter: Filter| -> u64 {
            let from = if filter == Filter::Running {
                &self.running
            } else {
                &self.ended
            };
            from.iter().filter(|one| filter.holds(one)).count() as u64
        };
        let running = self
            .running_count
            .unwrap_or_else(|| listed(Filter::Running));
        let ended_of = |status: Status, filter: Filter| {
            self.ended_counted
                .as_ref()
                .map_or_else(|| listed(filter), |counted| counted.of(status))
        };
        match filter {
            Filter::Running => running,
            Filter::Failed => ended_of(Status::Failed, Filter::Failed),
            Filter::TimedOut => ended_of(Status::TimedOut, Filter::TimedOut),
            Filter::All => {
                running
                    + self
                        .ended_counted
                        .as_ref()
                        .map_or(self.ended.len() as u64, |counted| counted.all)
            }
        }
    }
}

#[derive(Debug, Default)]
struct Kept {
    reads: BTreeMap<String, Read>,
    /// When ended workflows were last read, by connection.
    ended_at: BTreeMap<String, Instant>,
    /// Task queues as described, by connection and name; when.
    queues: Described,
    queues_at: Option<Instant>,
    /// The first read of every connection is done.
    first: bool,
    said: Option<(String, &'static str)>,
}

pub struct Plugin {
    peer: Peer,
    pub words: &'static Words,
    hello: Hello,
    cli: std::result::Result<Cli, String>,
    /// Connections from the settings.
    named: Vec<Connection>,
    problems: Vec<String>,
    /// The connections added here, and the connections writes are on for: kept in the folder
    /// and shared with the other runs.
    added: KeptFile<Vec<Connection>>,
    writes: KeptFile<Writes>,
    refresh: Duration,
    kept: Mutex<Kept>,
    read: Condvar,
    reading: Mutex<()>,
    wake: Mutex<Option<Sender<()>>>,
    /// The next read lists ended workflows too, whatever their age.
    ended_again: AtomicBool,
    queues_reading: AtomicBool,
}

impl Plugin {
    fn greeted(hello: &Hello, peer: Peer) -> Self {
        let words = Words::of(hello.chinese());
        let cli = Program::from_setting(hello.settings.get("temporal"), "temporal", "temporal")
            .map(Cli::new)
            .map_err(|error| format!("{error:#}"));
        let (named, problems) = named_connections(hello.settings.get("connections"), words);
        let folder = hello.data_dir.clone();
        let file = |name: &str| folder.as_ref().map(|dir| dir.join(name));
        let (added, writes) = (
            KeptFile::new(file(kept::ADDED_FILE)),
            KeptFile::new(file(kept::WRITES_FILE)),
        );
        Self {
            peer,
            words,
            hello: hello.clone(),
            cli,
            named,
            problems,
            added,
            writes,
            refresh: Duration::from_secs(hello.number("refresh_seconds", REFRESH_DEFAULT, 5, 3600)),
            kept: Mutex::new(Kept::default()),
            read: Condvar::new(),
            reading: Mutex::new(()),
            wake: Mutex::new(None),
            ended_again: AtomicBool::new(false),
            queues_reading: AtomicBool::new(false),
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

    fn at_least(&self, (major, minor): (u64, u64)) -> bool {
        self.hello.host_at_least(major, minor)
    }

    pub fn cli(&self) -> Result<&Cli> {
        self.cli.as_ref().map_err(|why| anyhow::anyhow!("{why}"))
    }

    /// Every connection: the settings', then those added here; none: the CLI's defaults.
    pub fn connections(&self) -> Vec<Connection> {
        let mut all = self.named.clone();
        // The newest file's (another run's too); one changed by hand that cannot be used is not.
        for one in self.added.get() {
            if kept::refusal(&one).is_none() && !all.iter().any(|named| named.name == one.name) {
                all.push(one);
            }
        }
        if all.is_empty() {
            all.push(Connection::standing_in());
        }
        all
    }

    pub fn connection(&self, name: &str) -> Result<Connection> {
        self.connections()
            .into_iter()
            .find(|one| one.name == name)
            .with_context(|| format!("{}: {name}", self.words.no_connection))
    }

    /// Whether writes are on for `connection`, as the newest file says: another run may have
    /// turned them off a moment ago (while the person was being asked).
    pub fn writes_on(&self, connection: &Connection) -> bool {
        self.writes
            .read(|writes| kept::writes_on(writes, connection))
    }

    pub fn ask(&self, method: &str, params: &Value, within: Duration) -> Result<Value> {
        self.peer.ask(method, params, within)
    }

    /// A run for agents changes nothing.
    fn may_change(&self) -> Result<()> {
        if !self.hello.person_acts() {
            bail!("{}", self.words.agents_only_read);
        }
        Ok(())
    }

    // ---- The manifest ----

    fn manifest_of(&self) -> Value {
        let words = self.words;
        let many = self.connections().len() > 1;
        let mut columns = vec![
            json!({"id": "status", "title": words.status, "kind": "tag"}),
            json!({"id": "workflow", "title": words.workflow, "kind": "text", "grow": true}),
            json!({"id": "type", "title": words.kind, "kind": "text"}),
            json!({"id": "started", "title": words.started, "kind": "time"}),
            json!({"id": "took", "title": words.took, "kind": "text"}),
            json!({"id": "queue", "title": words.queue, "kind": "text"}),
        ];
        let mut queue_columns = vec![
            json!({"id": "queue", "title": words.queue, "kind": "text", "grow": true}),
            json!({"id": "state", "title": words.state, "kind": "tag"}),
            json!({"id": "workflow_workers", "title": words.workflow_workers, "kind": "number"}),
            json!({"id": "activity_workers", "title": words.activity_workers, "kind": "number"}),
            json!({"id": "backlog", "title": words.backlog, "kind": "number"}),
            json!({"id": "age", "title": words.backlog_age, "kind": "text"}),
            json!({"id": "running", "title": words.running_count, "kind": "number"}),
        ];
        if many {
            columns.push(json!({"id": "connection", "title": words.connection, "kind": "text"}));
            queue_columns
                .push(json!({"id": "connection", "title": words.connection, "kind": "text"}));
        }
        let mut workflows = json!({"id": WORKFLOWS, "kind": "table", "title": words.workflows,
                                   "filters": words.filters, "details": true, "columns": columns});
        if self.at_least(NUMBERS_FROM) {
            workflows["components"] =
                json!([{"type": "stats"}, {"type": "table"}, {"type": "detail"}]);
        }
        let queues = json!({"id": QUEUES, "kind": "table", "title": words.queues, "details": true,
                            "refresh": QUEUES_REFRESH, "columns": queue_columns});
        let mut views = vec![workflows];
        let mut actions = vec![
            json!({"id": "signal", "title": words.signal, "key": "i", "on": "item", "views": [WORKFLOWS],
            "sends": true, "confirm": words.signal_confirm,
            "input": {"form": {"title": words.signal_title, "submit": words.signal, "fields": [
                {"id": "name", "label": words.signal_name, "kind": "text", "required": true},
                {"id": "input", "label": words.signal_input, "kind": "multiline", "hint": words.signal_input_hint}
            ]}}}),
            json!({"id": "cancel", "title": words.cancel, "key": "c", "on": "item", "views": [WORKFLOWS],
                   "sends": true, "confirm": words.cancel_confirm}),
            json!({"id": "terminate", "title": words.terminate, "key": "X", "on": "item", "views": [WORKFLOWS],
            "sends": true, "confirm": words.terminate_confirm,
            "input": {"form": {"title": words.terminate_title, "submit": words.terminate, "fields": [
                {"id": "reason", "label": words.reason, "kind": "text", "hint": words.reason_hint}
            ]}}}),
            json!({"id": "web", "title": words.web, "key": "w", "on": "item", "views": [WORKFLOWS]}),
        ];
        let mut manifest = json!({
            "protocol": rpc::PROTOCOL,
            "name": "temporal",
            "title": words.title,
            "version": env!("CARGO_PKG_VERSION"),
            "icon": "TP",
            "accent": "blue",
        });
        if self.at_least(TIMELINES_FROM) {
            views.push(
                json!({"id": TIMELINE, "kind": "timeline", "title": words.timeline,
                              "opened": "from-item", "refresh": TIMELINE_REFRESH,
                              "components": [{"type": "timeline", "states": LANES_RULE}]}),
            );
            actions.push(
                json!({"id": "timeline", "title": words.timeline, "key": "t", "on": "item",
                                "views": [WORKFLOWS]}),
            );
            let states: Vec<Value> = history::State::ALL
                .iter()
                .map(|state| json!({"state": words.lane_state(*state), "color": state.color()}))
                .collect();
            manifest["rules"] = json!({LANES_RULE: {"states": states}});
        }
        views.push(queues);
        let mut refreshed = vec![WORKFLOWS, QUEUES];
        if self.at_least(SOURCES_FROM) {
            views.push(json!({"id": CONNECTIONS, "kind": "sources", "title": words.connections,
                "components": [sources::component(&self.fields(), &["profile", "namespace", "address", "web"], false)]}));
            actions.push(
                json!({"id": "writes", "title": words.writes_switch, "key": "W", "on": "item",
                                "views": [CONNECTIONS], "confirm": words.writes_confirm}),
            );
            refreshed.push(CONNECTIONS);
        }
        actions.push(
            json!({"id": "refresh", "title": words.refresh, "key": "R", "on": "view",
                            "views": refreshed}),
        );
        manifest["views"] = json!(views);
        manifest["actions"] = json!(actions);
        manifest["tools"] = tools::offered();
        manifest
    }

    fn fields(&self) -> Value {
        let words = self.words;
        json!([
            {"id": "name", "label": words.name, "kind": "text", "required": true, "hint": words.name_hint},
            {"id": "profile", "label": words.profile, "kind": "text", "hint": words.profile_hint},
            {"id": "namespace", "label": words.namespace, "kind": "text", "hint": words.namespace_hint},
            {"id": "address", "label": words.address, "kind": "text", "hint": words.address_hint},
            {"id": "web", "label": words.web_ui, "kind": "text", "hint": words.web_hint}
        ])
    }

    fn manifest_again(&self) {
        if self.watches() {
            self.peer.manifest_changed(&self.manifest_of());
        }
    }

    // ---- Reading ----

    /// Reads one connection's workflows: running ones each time, ended ones when older than
    /// [`ENDED_EVERY`] (or asked), counting a list only when it was cut.
    fn read_one(&self, connection: &Connection, ended_too: bool, before: Option<&Read>) -> Read {
        let since = since_text();
        let mut read = Read {
            at: now_millis(),
            ..Read::default()
        };
        let listed = self.list(connection, &Filter::Running.query(&since), READ_WITHIN);
        match listed {
            Ok(running) => read.running = running,
            Err(error) => {
                read.error = Some(format!("{error:#}"));
                if let Some(before) = before {
                    read.ended.clone_from(&before.ended);
                }
                return read;
            }
        }
        if read.running.len() > LISTED_MOST {
            read.running.truncate(LISTED_MOST);
            read.running_count = self
                .count(connection, &Filter::Running.query(&since))
                .ok()
                .map(|c| c.all);
        }
        let ended_query = format!("ExecutionStatus != 'Running' AND CloseTime > '{since}'");
        match before {
            Some(before) if !ended_too && before.error.is_none() => {
                read.ended.clone_from(&before.ended);
                read.ended_counted.clone_from(&before.ended_counted);
            }
            _ => match self.list(connection, &ended_query, READ_WITHIN) {
                Ok(mut ended) => {
                    if ended.len() > LISTED_MOST {
                        ended.truncate(LISTED_MOST);
                        read.ended_counted = self.ended_count(connection, &ended_query);
                    }
                    read.ended = ended;
                }
                Err(error) => read.error = Some(format!("{error:#}")),
            },
        }
        read
    }

    /// Workflows a query gives, one more than [`LISTED_MOST`] (so a cut list is known).
    pub fn list(
        &self,
        connection: &Connection,
        query: &str,
        within: Duration,
    ) -> Result<Vec<Workflow>> {
        let answer = self.cli()?.json(
            &connection.target(),
            &[
                "workflow".to_owned(),
                "list".to_owned(),
                format!("--query={query}"),
                format!("--limit={}", LISTED_MOST + 1),
            ],
            within,
        )?;
        Ok(model::workflows(&answer))
    }

    fn count(&self, connection: &Connection, query: &str) -> Result<Counted> {
        let answer = self.cli()?.json(
            &connection.target(),
            &[
                "workflow".to_owned(),
                "count".to_owned(),
                format!("--query={query}"),
            ],
            READ_WITHIN,
        )?;
        Ok(model::counted(&answer))
    }

    /// Ended workflows counted by status: one `GROUP BY`, or (visibility without it) one count a
    /// status shown.
    fn ended_count(&self, connection: &Connection, ended_query: &str) -> Option<Counted> {
        if let Ok(counted) = self.count(
            connection,
            &format!("{ended_query} GROUP BY ExecutionStatus"),
        ) && !counted.by_status.is_empty()
        {
            return Some(counted);
        }
        let all = self.count(connection, ended_query).ok()?.all;
        let mut by_status = Vec::new();
        for status in [Status::Failed, Status::TimedOut] {
            let query = format!(
                "{ended_query} AND ExecutionStatus = '{}'",
                status.query_name()
            );
            by_status.push((status, self.count(connection, &query).ok()?.all));
        }
        Some(Counted { all, by_status })
    }

    /// Reads every connection, keeps what was read, and tells UnifyTerm what changed.
    fn read_all(&self) {
        let _one = guard(&self.reading);
        let ended_again = self.ended_again.swap(false, Ordering::Relaxed);
        let connections = self.connections();
        let mut changed = false;
        for connection in &connections {
            let (before, ended_at) = {
                let kept = guard(&self.kept);
                (
                    kept.reads.get(&connection.name).cloned(),
                    kept.ended_at.get(&connection.name).copied(),
                )
            };
            let ended_too = ended_again || ended_at.is_none_or(|at| at.elapsed() >= ENDED_EVERY);
            let read = self.read_one(connection, ended_too, before.as_ref());
            let mut kept = guard(&self.kept);
            if ended_too && read.error.is_none() {
                kept.ended_at
                    .insert(connection.name.clone(), Instant::now());
            }
            let shown = |read: &Read| {
                (
                    read.running.clone(),
                    read.ended.clone(),
                    read.error.clone(),
                    read.running_count,
                    read.ended_counted.clone(),
                )
            };
            if before.as_ref().map(shown) != Some(shown(&read)) {
                changed = true;
            }
            kept.reads.insert(connection.name.clone(), read);
        }
        let line = {
            let mut kept = guard(&self.kept);
            kept.reads
                .retain(|name, _| connections.iter().any(|one| &one.name == name));
            kept.first = true;
            let failing: Vec<String> = kept
                .reads
                .iter()
                .filter_map(|(name, read)| read.error.as_ref().map(|why| format!("{name}: {why}")))
                .collect();
            let line = if let Some(first) = failing.first() {
                (format!("{}: {first}", self.words.unreadable), "wrong")
            } else {
                let running: usize = kept.reads.values().map(|read| read.running.len()).sum();
                let read = self.words.read_ok(running, connections.len());
                // A connection the settings name wrong stays said: it is in no view.
                match self.problems.first() {
                    Some(problem) => (format!("{problem} · {read}"), "wrong"),
                    None => (read, "fine"),
                }
            };
            (kept.said.as_ref() != Some(&line)).then(|| {
                kept.said = Some(line.clone());
                line
            })
        };
        self.read.notify_all();
        if !self.watches() {
            return;
        }
        if changed {
            self.peer.changed(WORKFLOWS, None);
            if self.at_least(SOURCES_FROM) {
                self.peer.changed(CONNECTIONS, None);
            }
        }
        if let Some((text, tone)) = line {
            self.peer.status(&text, tone);
        }
    }

    /// The reads as known now, of the connections there are now (one removed is left out before
    /// the next read): the first waited for up to `within`.
    fn reads(&self, within: Duration) -> Result<BTreeMap<String, Read>> {
        if !self.watches() {
            self.read_if_old();
        }
        let mut reads = {
            let kept = guard(&self.kept);
            let (kept, _) = self
                .read
                .wait_timeout_while(kept, within, |kept| !kept.first)
                .unwrap_or_else(PoisonError::into_inner);
            if !kept.first {
                bail!("{}", self.words.reading);
            }
            kept.reads.clone()
        };
        let names: Vec<String> = self.connections().into_iter().map(|one| one.name).collect();
        reads.retain(|name, _| names.contains(name));
        Ok(reads)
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

    /// Where nothing reads in rounds: reads now when a connection was never read, or its read
    /// is older than `refresh_seconds`.
    fn read_if_old(&self) {
        let every = i64::try_from(self.refresh.as_millis()).unwrap_or(i64::MAX);
        let now = now_millis();
        let connections = self.connections();
        let old = {
            let kept = guard(&self.kept);
            !kept.first
                || connections.iter().any(|one| {
                    kept.reads
                        .get(&one.name)
                        .is_none_or(|read| now - read.at >= every)
                })
        };
        if old {
            self.read_all();
        }
    }

    fn watch(&self, woken: &Receiver<()>) {
        loop {
            self.read_all();
            if !rpc::rest(woken, self.refresh) {
                return;
            }
        }
    }

    // ---- The workflows view ----

    fn rows(self: &Arc<Self>, params: &Value) -> Result<Value> {
        let view = rpc::text(params, "view")?;
        match view {
            WORKFLOWS => self.workflow_rows(params),
            QUEUES => self.queue_rows(),
            other => bail!("no table {other:?}"),
        }
    }

    fn workflow_rows(&self, params: &Value) -> Result<Value> {
        let words = self.words;
        let filter = Filter::named(params.get("filter").and_then(Value::as_str), words);
        let query = params
            .get("query")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|query| !query.is_empty());
        let connections = self.connections();
        let many = connections.len() > 1;
        let now = now_millis();
        // One deadline for the whole answer: UnifyTerm ends a plugin that takes over 10 s.
        let until = Instant::now() + ASKED_WITHIN;
        let reads = self.reads(ASKED_WITHIN)?;
        let mut found: Vec<(String, Workflow)> = Vec::new();
        // The rows read, the search's words anywhere in a Workflow ID or type, any case.
        let needle = query.map(str::to_lowercase);
        for connection in &connections {
            let Some(read) = reads.get(&connection.name) else {
                continue;
            };
            let from = read.running.iter().chain(read.ended.iter());
            for one in from.filter(|one| filter.holds(one)) {
                let hit = needle.as_ref().is_none_or(|needle| {
                    one.id.to_lowercase().contains(needle)
                        || one.kind.to_lowercase().contains(needle)
                });
                if hit {
                    found.push((connection.name.clone(), one.clone()));
                }
            }
        }
        // And what Temporal finds by a Workflow ID's or type's start (it holds more than was
        // read: its own case, every run); text it cannot be sent is not.
        if let Some(query) = query.filter(|query| searchable(query)) {
            self.searched(&connections, filter, query, until, &mut found)?;
        }
        // Running first, newest first; ended ones by when they ended, newest first.
        found.sort_by(|(_, a), (_, b)| {
            (a.status != Status::Running)
                .cmp(&(b.status != Status::Running))
                .then_with(|| b.closed.cmp(&a.closed))
                .then_with(|| b.started.cmp(&a.started))
        });
        let rows: Vec<Value> = found
            .iter()
            .map(|(name, one)| workflow_row(name, one, many, now, words))
            .collect();
        let mut counts = serde_json::Map::new();
        for filter in Filter::ALL {
            let count: u64 = reads
                .values()
                .filter(|read| read.error.is_none())
                .map(|read| read.count(filter))
                .sum();
            counts.insert(words.filters[filter as usize].to_owned(), json!(count));
        }
        Ok(json!({"rows": rows, "counts": counts}))
    }

    /// Adds the workflows Temporal finds by `query`'s start to `found` (once each), every
    /// connection by `until`; refused only when every connection failed and nothing was found.
    fn searched(
        &self,
        connections: &[Connection],
        filter: Filter,
        query: &str,
        until: Instant,
        found: &mut Vec<(String, Workflow)>,
    ) -> Result<()> {
        let since = since_text();
        let asked = format!(
            "({}) AND (WorkflowId STARTS_WITH '{query}' OR WorkflowType STARTS_WITH '{query}')",
            filter.query(&since)
        );
        let mut failed: Vec<String> = Vec::new();
        for connection in connections {
            let left = until.saturating_duration_since(Instant::now());
            if left < Duration::from_secs(1) {
                failed.push(format!("{}: {}", connection.name, self.words.no_time_left));
                continue;
            }
            match self.list(connection, &asked, left.min(ASKED_READ_WITHIN)) {
                Ok(list) => {
                    for one in list.into_iter().take(LISTED_MOST) {
                        let seen = found
                            .iter()
                            .any(|(name, other)| *name == connection.name && other.run == one.run);
                        if !seen {
                            found.push((connection.name.clone(), one));
                        }
                    }
                }
                Err(error) => failed.push(format!("{}: {error:#}", connection.name)),
            }
        }
        if found.is_empty() && !failed.is_empty() {
            bail!("{}", failed.join("; "));
        }
        Ok(())
    }

    /// A workflow a row names, as last read (or as a search found it: read again).
    fn workflow_of(&self, item: &str) -> Result<(Connection, String, String)> {
        let (name, run, id) = row_parts(item).with_context(|| format!("no workflow {item:?}"))?;
        Ok((self.connection(name)?, id.to_owned(), run.to_owned()))
    }

    pub fn describe(
        &self,
        connection: &Connection,
        id: &str,
        run: &str,
        within: Duration,
    ) -> Result<Value> {
        let mut args = vec![
            "workflow".to_owned(),
            "describe".to_owned(),
            format!("--workflow-id={id}"),
        ];
        if !run.is_empty() {
            args.push(format!("--run-id={run}"));
        }
        self.cli()?.json(&connection.target(), &args, within)
    }

    fn row(&self, params: &Value) -> Result<Value> {
        let view = rpc::text(params, "view")?;
        let id = rpc::text(params, "id")?;
        match view {
            WORKFLOWS => {
                let (connection, workflow_id, run) = self.workflow_of(id)?;
                let described =
                    self.describe(&connection, &workflow_id, &run, ASKED_READ_WITHIN)?;
                Ok(details(
                    &connection,
                    &described,
                    self.connections().len() > 1,
                    now_millis(),
                    self.words,
                ))
            }
            QUEUES => self.queue_details(id),
            other => bail!("no table {other:?}"),
        }
    }

    fn stats(&self, params: &Value) -> Result<Value> {
        let words = self.words;
        let view = rpc::text(params, "view")?;
        if view != WORKFLOWS {
            bail!("no numbers for {view:?}");
        }
        let reads = self.reads(ASKED_WITHIN)?;
        let good = || reads.values().filter(|read| read.error.is_none());
        let sum = |filter: Filter| -> u64 { good().map(|read| read.count(filter)).sum() };
        // A cut list holds the newest 1,000 (Temporal lists them newest first): its oldest is
        // not the oldest, so none is said.
        let oldest = if good().any(|read| read.running_count.is_some()) {
            None
        } else {
            good()
                .flat_map(|read| read.running.iter().filter_map(|one| one.started))
                .min()
        };
        let mut stats = vec![
            json!({"label": words.filters[0], "value": sum(Filter::Running), "kind": "number"}),
            json!({"label": words.failed_week, "value": sum(Filter::Failed), "kind": "number",
                   "tone": if sum(Filter::Failed) > 0 { Some("red") } else { None }}),
            json!({"label": words.timed_out_week, "value": sum(Filter::TimedOut), "kind": "number",
                   "tone": if sum(Filter::TimedOut) > 0 { Some("red") } else { None }}),
        ];
        let (queues, at, _) = self.queues_of(&reads);
        if at.is_some() {
            let idle = queues
                .iter()
                .filter(|((name, queue), described)| {
                    described.as_ref().is_ok_and(|one| {
                        queue_state(one, running_on(&reads, name, queue)) == QueueState::NoWorker
                    })
                })
                .count();
            stats.push(
                json!({"label": words.no_worker_queues, "value": idle, "kind": "number",
                              "tone": if idle > 0 { Some("red") } else { None }}),
            );
        }
        if let Some(oldest) = oldest {
            stats.push(json!({"label": words.oldest_running, "value": oldest, "kind": "time"}));
        }
        Ok(json!({"stats": stats}))
    }

    // ---- The timeline ----

    fn spans(&self, params: &Value) -> Result<Value> {
        let words = self.words;
        let view = rpc::text(params, "view")?;
        if view != TIMELINE {
            bail!("no timeline {view:?}");
        }
        let item = params
            .get("item")
            .and_then(Value::as_str)
            .context(words.timeline_from_row)?;
        let (connection, id, run) = self.workflow_of(item)?;
        let until = Instant::now() + ASKED_READ_WITHIN;
        let shown = self.cli()?.json(
            &connection.target(),
            &[
                "workflow".to_owned(),
                "show".to_owned(),
                format!("--workflow-id={id}"),
                format!("--run-id={run}"),
            ],
            ASKED_READ_WITHIN.saturating_sub(Duration::from_secs(2)),
        )?;
        let events = history::events(&shown);
        let closed = events.last().is_some_and(|event| {
            let kind = model::text(event, "/eventType");
            kind.starts_with("EVENT_TYPE_WORKFLOW_EXECUTION_")
                && [
                    "COMPLETED",
                    "FAILED",
                    "TIMED_OUT",
                    "CANCELED",
                    "TERMINATED",
                    "CONTINUED_AS_NEW",
                ]
                .iter()
                .any(|end| kind.ends_with(end))
        });
        let room = until.saturating_duration_since(Instant::now());
        let (kind, pending) = if !closed && room >= Duration::from_secs(1) {
            match self.describe(&connection, &id, &run, room) {
                Ok(described) => (
                    model::text(&described, "/workflowExecutionInfo/type/name"),
                    model::list(&described, "/pendingActivities")
                        .iter()
                        .map(Pending::read)
                        .collect(),
                ),
                Err(_) => (String::new(), Vec::new()),
            }
        } else {
            (String::new(), Vec::new())
        };
        let kind = if kind.is_empty() {
            events
                .first()
                .map(|first| {
                    model::text(
                        first,
                        "/workflowExecutionStartedEventAttributes/workflowType/name",
                    )
                })
                .unwrap_or_default()
        } else {
            kind
        };
        let lanes = history::lanes(&events, &pending, &kind, &id, words);
        let rows: Vec<Value> = lanes
            .iter()
            .map(|lane| {
                let segments: Vec<Value> = lane
                    .pieces
                    .iter()
                    .map(|(start, end, state)| match end {
                        Some(end) => json!({"start": start, "end": (*end).max(*start), "state": words.lane_state(*state)}),
                        None => json!({"start": start, "state": words.lane_state(*state)}),
                    })
                    .collect();
                let mut row = json!({"id": lane.id, "label": lane.label, "segments": segments});
                if let Some(parent) = &lane.parent {
                    row["parent"] = json!(parent);
                }
                row
            })
            .collect();
        Ok(json!({"rows": rows}))
    }

    // ---- The queues ----

    /// The task queues the listed workflows name, by connection: running ones' first, each at
    /// most [`QUEUES_MOST`].
    fn queue_names(reads: &BTreeMap<String, Read>) -> Vec<(String, String)> {
        let mut names = Vec::new();
        for (connection, read) in reads {
            let mut of_this: Vec<String> = Vec::new();
            for one in read.running.iter().chain(read.ended.iter()) {
                if !one.queue.is_empty()
                    && !of_this.contains(&one.queue)
                    && of_this.len() < QUEUES_MOST
                {
                    of_this.push(one.queue.clone());
                }
            }
            names.extend(of_this.into_iter().map(|queue| (connection.clone(), queue)));
        }
        names
    }

    pub fn describe_queue(
        &self,
        connection: &Connection,
        queue: &str,
        within: Duration,
    ) -> Result<Queue> {
        let answer = self.cli()?.json(
            &connection.target(),
            &[
                "task-queue".to_owned(),
                "describe".to_owned(),
                format!("--task-queue={queue}"),
            ],
            within,
        )?;
        Ok(model::queue(&answer))
    }

    /// The queues described of those `reads` holds now (a connection or queue no longer read is
    /// left out), when, and whether each of them is described (one is not until the queues are
    /// read after a connection or a queue came).
    fn queues_of(&self, reads: &BTreeMap<String, Read>) -> (Described, Option<Instant>, bool) {
        let names = Self::queue_names(reads);
        let (mut queues, at) = {
            let kept = guard(&self.kept);
            (kept.queues.clone(), kept.queues_at)
        };
        queues.retain(|key, _| names.contains(key));
        let whole = names.iter().all(|key| queues.contains_key(key));
        (queues, at, whole)
    }

    /// Describes every queue, in the background, and tells the view.
    fn read_queues(self: &Arc<Self>) {
        if self.queues_reading.swap(true, Ordering::Relaxed) {
            return;
        }
        let plugin = Arc::clone(self);
        std::thread::spawn(move || {
            let reads = guard(&plugin.kept).reads.clone();
            let mut described = BTreeMap::new();
            for (name, queue) in Self::queue_names(&reads) {
                let Ok(connection) = plugin.connection(&name) else {
                    continue;
                };
                let one = plugin
                    .describe_queue(&connection, &queue, READ_WITHIN)
                    .map_err(|error| format!("{error:#}"));
                described.insert((name, queue), one);
            }
            {
                let mut kept = guard(&plugin.kept);
                kept.queues = described;
                kept.queues_at = Some(Instant::now());
            }
            plugin.queues_reading.store(false, Ordering::Relaxed);
            plugin.tell_changed(QUEUES);
        });
    }

    fn queue_rows(self: &Arc<Self>) -> Result<Value> {
        let words = self.words;
        let reads = self.reads(ASKED_WITHIN)?;
        let (queues, at, whole) = self.queues_of(&reads);
        if !whole || at.is_none_or(|at| at.elapsed() >= QUEUES_FRESH) {
            self.read_queues();
        }
        if at.is_none() {
            if Self::queue_names(&reads).is_empty() {
                return Ok(json!({"rows": []}));
            }
            bail!("{}", words.queues_reading);
        }
        let many = self.connections().len() > 1;
        let rows: Vec<Value> = queues
            .iter()
            .map(|((name, queue), described)| {
                queue_row(
                    name,
                    queue,
                    described,
                    running_on(&reads, name, queue),
                    many,
                    words,
                )
            })
            .collect();
        Ok(json!({"rows": rows}))
    }

    fn queue_details(&self, id: &str) -> Result<Value> {
        let words = self.words;
        let (name, queue) = id
            .split_once('/')
            .with_context(|| format!("no queue {id:?}"))?;
        let reads = self.reads(ASKED_WITHIN)?;
        let described = self
            .queues_of(&reads)
            .0
            .remove(&(name.to_owned(), queue.to_owned()))
            .with_context(|| format!("no queue {id:?}"))?;
        let described = described.map_err(|why| anyhow::anyhow!("{why}"))?;
        let mut text = String::new();
        for (title, workers) in [
            (words.workflow_workers, &described.workflow_workers),
            (words.activity_workers, &described.activity_workers),
        ] {
            let _ = writeln!(text, "{title} ({})", workers.len());
            for worker in workers {
                let last = worker.last.map(when_text).unwrap_or_default();
                let _ = writeln!(
                    text,
                    "  {} · {} {last}",
                    one_line(&worker.identity),
                    words.last_poll
                );
            }
            text.push('\n');
        }
        Ok(json!({
            "title": format!("{} · {}", one_line(queue), name),
            "fields": [
                {"label": words.queue, "value": one_line(queue)},
                {"label": words.connection, "value": name},
                {"label": words.backlog, "value": described.backlog.to_string()},
                {"label": words.backlog_age, "value": described.backlog_age.map(span_text).unwrap_or_default()}
            ],
            "text": text.trim_end()
        }))
    }

    // ---- Actions ----

    fn act(&self, params: &Value) -> Result<Value> {
        let words = self.words;
        let action = rpc::text(params, "action")?;
        match action {
            "refresh" => {
                self.ended_again.store(true, Ordering::Relaxed);
                guard(&self.kept).queues_at = None;
                self.read_soon();
                self.tell_changed(QUEUES);
                if self.at_least(TIMELINES_FROM) {
                    self.tell_changed(TIMELINE);
                }
                Ok(json!({"note": words.refreshing}))
            }
            "writes" => self.switch_writes(rpc::text(params, "item")?),
            "timeline" => {
                let item = rpc::text(params, "item")?;
                row_parts(item).with_context(|| format!("no workflow {item:?}"))?;
                Ok(json!({"open": {"view": TIMELINE, "item": item}}))
            }
            "web" => {
                let (connection, id, run) = self.workflow_of(rpc::text(params, "item")?)?;
                if connection.web.is_empty() {
                    bail!("{}", words.no_web);
                }
                self.peer
                    .open(&web_page(&connection, &id, &run), ASKED_WITHIN)?;
                Ok(json!({"note": words.opened}))
            }
            "signal" | "cancel" | "terminate" => {
                let (connection, id, run) = self.workflow_of(rpc::text(params, "item")?)?;
                let form = params.get("form").cloned().unwrap_or(Value::Null);
                let write = match action {
                    "signal" => Write::signal(
                        model::text(&form, "/name").trim(),
                        model::text(&form, "/input").trim(),
                        words,
                    )?,
                    "cancel" => Write::Cancel,
                    _ => Write::Terminate(model::text(&form, "/reason").trim().to_owned()),
                };
                let note = self.write(&connection, &id, &run, &write, WRITE_WITHIN)?;
                self.ended_again.store(true, Ordering::Relaxed);
                self.wake();
                Ok(json!({"note": note}))
            }
            other => bail!("no action {other:?}"),
        }
    }

    /// A write to a running workflow: refused unless writes are on for its connection and it still
    /// runs; the note said once done.
    pub fn write(
        &self,
        connection: &Connection,
        id: &str,
        run: &str,
        write: &Write,
        within: Duration,
    ) -> Result<String> {
        let words = self.words;
        if !self.writes_on(connection) {
            bail!(
                "{}",
                ut_plugin_kit::text::fill(words.writes_off, &[("connection", &connection.name)])
            );
        }
        let until = Instant::now() + within;
        let described = self.describe(connection, id, run, ASKED_READ_WITHIN.min(within))?;
        let status = Status::of(&model::text(&described, "/workflowExecutionInfo/status"));
        if status != Status::Running {
            bail!("{} ({})", words.not_running, words.status_word(status));
        }
        let room = until
            .saturating_duration_since(Instant::now())
            .max(Duration::from_secs(2));
        self.send(connection, id, run, write, room)
    }

    /// Sends a write to one run, unchecked (the caller checked); the note said once done.
    pub fn send(
        &self,
        connection: &Connection,
        id: &str,
        run: &str,
        write: &Write,
        within: Duration,
    ) -> Result<String> {
        let words = self.words;
        let mut args = vec!["workflow".to_owned()];
        let note = match write {
            Write::Signal { name, input } => {
                args.extend(["signal".to_owned(), format!("--name={name}")]);
                if let Some(input) = input {
                    args.push(format!("--input={input}"));
                }
                words.signaled
            }
            Write::Cancel => {
                args.push("cancel".to_owned());
                words.cancel_asked
            }
            Write::Terminate(reason) => {
                let reason = if reason.is_empty() {
                    words.reason_default
                } else {
                    reason.as_str()
                };
                args.extend(["terminate".to_owned(), format!("--reason={reason}")]);
                words.terminated
            }
        };
        args.extend([format!("--workflow-id={id}"), format!("--run-id={run}")]);
        self.cli()?.text(
            &connection.target(),
            &args,
            within.max(Duration::from_secs(2)),
        )?;
        Ok(format!("{note}: {}", one_line(id)))
    }

    fn switch_writes(&self, name: &str) -> Result<Value> {
        let words = self.words;
        let connection = self.connection(name)?;
        self.may_change()?;
        // On the newest file: switched from what it says now.
        let on = self.writes.change(|writes| {
            if kept::writes_on(writes, &connection) {
                writes.remove(&connection.name);
                false
            } else {
                writes.insert(connection.name.clone(), connection.identity());
                true
            }
        })?;
        self.tell_changed(CONNECTIONS);
        let note = if on {
            words.writes_now_on
        } else {
            words.writes_now_off
        };
        Ok(json!({"note": format!("{note}: {name}")}))
    }

    // ---- The connections view ----

    fn entries(&self) -> Vec<Entry> {
        let words = self.words;
        let reads = guard(&self.kept).reads.clone();
        self.connections()
            .into_iter()
            .map(|one| {
                let read = reads.get(&one.name);
                let mut state = match read {
                    None => (words.not_read.to_owned(), "waiting"),
                    Some(read) => match &read.error {
                        Some(why) => (why.clone(), "wrong"),
                        None => (words.running_n(read.count(Filter::Running)), "fine"),
                    },
                };
                if one.implicit {
                    state.0 = format!("{} · {}", words.standing_in, state.0);
                }
                if self.writes_on(&one) {
                    state.0 = format!("{} · {}", state.0, words.writes_on);
                }
                let fields = [
                    ("name", &one.name),
                    ("profile", &one.profile),
                    ("namespace", &one.namespace),
                    ("address", &one.address),
                    ("web", &one.web),
                ]
                .into_iter()
                .map(|(field, value)| (field.to_owned(), FieldValue::Text(value.clone())))
                .collect();
                Entry {
                    id: one.name.clone(),
                    fields,
                    from: if one.from_settings || one.implicit {
                        sources::From::Settings
                    } else {
                        sources::From::Here
                    },
                    state: Some(state),
                    read: read.map(|read| read.at),
                    count: read
                        .filter(|read| read.error.is_none())
                        .map(|read| read.count(Filter::Running)),
                }
            })
            .collect()
    }

    fn sources_asked(&self, method: &str, params: &Value) -> Result<Value> {
        let words = self.words;
        let asked = Asked::read(params)?;
        if asked.view != CONNECTIONS {
            bail!("no sources view {:?}", asked.view);
        }
        let field = |name: &str| one_line(asked.text(name)).trim().to_owned();
        match method {
            "sources/list" => Ok(sources::listed(&self.entries(), &[])),
            "sources/add" => {
                let one = Connection {
                    name: field("name"),
                    profile: field("profile"),
                    namespace: field("namespace"),
                    address: field("address"),
                    web: field("web"),
                    ..Connection::default()
                };
                self.check(&one)?;
                self.may_change()?;
                let id = one.name.clone();
                // On the newest file: a name another run took meanwhile is refused.
                self.added.change(|added| {
                    if self
                        .named
                        .iter()
                        .chain(added.iter())
                        .any(|other| other.name == one.name)
                    {
                        bail!("{}: {}", words.name_taken, one.name);
                    }
                    added.push(one);
                    Ok(())
                })??;
                self.saved_added();
                Ok(json!({"id": id, "note": words.added}))
            }
            "sources/update" => {
                let id = asked.id()?.to_owned();
                if self.named.iter().any(|one| one.name == id)
                    || self.connection(&id).is_ok_and(|one| one.implicit)
                {
                    bail!("{}", words.in_settings);
                }
                let mut changed = self.connection(&id)?;
                for (name, value) in [
                    ("profile", &mut changed.profile),
                    ("namespace", &mut changed.namespace),
                    ("address", &mut changed.address),
                    ("web", &mut changed.web),
                ] {
                    if asked.fields.contains_key(name) {
                        *value = field(name);
                    }
                }
                self.check(&changed)?;
                self.may_change()?;
                self.added.change(|added| {
                    if let Some(one) = added.iter_mut().find(|one| one.name == id) {
                        *one = changed;
                    }
                })?;
                self.saved_added();
                Ok(json!({"note": words.changed}))
            }
            "sources/remove" => {
                let id = asked.id()?.to_owned();
                if self.named.iter().any(|one| one.name == id)
                    || self.connection(&id).is_ok_and(|one| one.implicit)
                {
                    bail!("{}", words.in_settings);
                }
                self.may_change()?;
                self.added
                    .change(|added| added.retain(|one| one.name != id))?;
                // Writes on for a name removed are not on for a new connection of that name.
                self.writes.change(|writes| writes.remove(&id))?;
                self.saved_added();
                Ok(json!({"note": words.removed}))
            }
            other => bail!("no method {other:?}"),
        }
    }

    fn check(&self, one: &Connection) -> Result<()> {
        if let Some(field) = kept::refusal(one) {
            bail!("{}: {field}", self.words.field_refused);
        }
        Ok(())
    }

    /// After the added connections changed: the manifest again (the window's), and a read.
    fn saved_added(&self) {
        {
            let mut kept = guard(&self.kept);
            kept.queues_at = None;
        }
        self.ended_again.store(true, Ordering::Relaxed);
        self.manifest_again();
        self.tell_changed(CONNECTIONS);
        self.read_soon();
    }
}

/// What a write does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Write {
    Signal { name: String, input: Option<String> },
    Cancel,
    Terminate(String),
}

impl Write {
    /// A signal: a name, and JSON (checked before anything is sent, sent compact) or nothing.
    pub fn signal(name: &str, input: &str, words: &Words) -> Result<Self> {
        if name.is_empty() || name.chars().any(char::is_control) {
            bail!("{}", words.signal_name_needed);
        }
        let input = if input.is_empty() {
            None
        } else {
            let value: Value = serde_json::from_str(input)
                .map_err(|error| anyhow::anyhow!("{}: {error}", words.not_json))?;
            Some(value.to_string())
        };
        Ok(Self::Signal {
            name: name.to_owned(),
            input,
        })
    }
}

/// A row's id: `connection/run/workflow id` (a connection's name has no `/`, a Run ID none).
pub fn row_id(connection: &str, workflow: &Workflow) -> String {
    format!("{connection}/{}/{}", workflow.run, workflow.id)
}

pub fn row_parts(item: &str) -> Option<(&str, &str, &str)> {
    let (connection, rest) = item.split_once('/')?;
    let (run, id) = rest.split_once('/')?;
    (!connection.is_empty() && !run.is_empty() && !id.is_empty()).then_some((connection, run, id))
}

fn workflow_row(connection: &str, one: &Workflow, many: bool, now: i64, words: &Words) -> Value {
    let took = one
        .started
        .map(|start| {
            span_text(u64::try_from(one.closed.unwrap_or(now) - start).unwrap_or_default())
        })
        .unwrap_or_default();
    let mut cells = json!({
        "status": {"text": words.status_word(one.status), "color": one.status.color()},
        "workflow": one_line(&one.id),
        "type": one_line(&one.kind),
        "took": took,
        "queue": one_line(&one.queue),
    });
    if let Some(started) = one.started {
        cells["started"] = json!(started);
    }
    if many {
        cells["connection"] = json!(connection);
    }
    let mut row = json!({"id": row_id(connection, one), "cells": cells});
    match one.status {
        Status::Failed | Status::TimedOut => row["tone"] = json!("red"),
        Status::Running => {}
        _ => row["tone"] = json!("faint"),
    }
    row
}

/// A workflow's details, from `describe`.
fn details(
    connection: &Connection,
    described: &Value,
    many: bool,
    now: i64,
    words: &Words,
) -> Value {
    let info = described
        .get("workflowExecutionInfo")
        .unwrap_or(&Value::Null);
    let Some(workflow) = Workflow::read(info) else {
        return json!({"title": words.workflow, "fields": [], "text": words.not_described});
    };
    let mut fields = vec![
        json!({"label": words.status, "value": words.status_word(workflow.status)}),
        json!({"label": words.workflow_id, "value": one_line(&workflow.id)}),
        json!({"label": words.run_id, "value": workflow.run}),
        json!({"label": words.kind, "value": one_line(&workflow.kind)}),
        json!({"label": words.queue, "value": one_line(&workflow.queue)}),
    ];
    if let Some(started) = workflow.started {
        fields.push(json!({"label": words.started, "value": when_text(started)}));
        match workflow.closed {
            Some(closed) => {
                fields.push(json!({"label": words.ended, "value": when_text(closed)}));
                fields.push(json!({"label": words.took, "value": span_text(u64::try_from(closed - started).unwrap_or_default())}));
            }
            None => fields.push(json!({"label": words.running_for, "value": span_text(u64::try_from(now - started).unwrap_or_default())})),
        }
    }
    if let Some(events) = workflow.events {
        fields.push(json!({"label": words.events, "value": events.to_string()}));
    }
    if let Some((parent, _)) = &workflow.parent {
        fields.push(json!({"label": words.parent, "value": one_line(parent)}));
    }
    if many || connection.implicit {
        fields.push(json!({"label": words.connection, "value": connection.name}));
    }
    let mut text = pending_text(described, words);
    if let Some(close) = described.get("closeEvent") {
        let attrs = history::attributes(close);
        let failure = model::failure_text(attrs.get("failure").unwrap_or(&Value::Null));
        if !failure.is_empty() {
            let _ = writeln!(text, "{}\n{}\n", words.failure, one_line(&failure));
        }
        let reason = model::text(attrs, "/reason");
        if !reason.is_empty() {
            let _ = writeln!(text, "{}\n{}\n", words.reason, one_line(&reason));
        }
    }
    if let Some(result) = described.get("result").filter(|result| !result.is_null()) {
        let shown = serde_json::to_string_pretty(&history::readable(result)).unwrap_or_default();
        let _ = writeln!(
            text,
            "{}\n{}\n",
            words.result,
            cut_bytes(&shown, SHOWN_MOST)
        );
    }
    let children = model::list(described, "/pendingChildren");
    if !children.is_empty() {
        let _ = writeln!(text, "{} ({})", words.pending_children, children.len());
        for child in children {
            let _ = writeln!(
                text,
                "- {} · {}",
                one_line(&model::text(child, "/workflowTypeName")),
                one_line(&model::text(child, "/workflowId"))
            );
        }
    }
    json!({
        "title": format!("{} · {}", one_line(&workflow.kind), one_line(&workflow.id)),
        "fields": fields,
        "text": text.trim_end(),
    })
}

/// A workflow's pending activities as its details say them: each one's attempt, last failure
/// and next try.
fn pending_text(described: &Value, words: &Words) -> String {
    let mut text = String::new();
    let pending: Vec<Pending> = model::list(described, "/pendingActivities")
        .iter()
        .map(Pending::read)
        .collect();
    if !pending.is_empty() {
        let _ = writeln!(text, "{} ({})", words.pending_activities, pending.len());
        for one in &pending {
            let most = one
                .most
                .map_or_else(|| words.no_limit.to_owned(), |most| most.to_string());
            let _ = writeln!(
                text,
                "- {} · {} {}/{most} · {}",
                one_line(&one.kind),
                words.attempt,
                one.attempt,
                one.state
            );
            if !one.failure.is_empty() {
                let _ = writeln!(text, "  {}: {}", words.last_failure, one_line(&one.failure));
            }
            if let Some(next) = one.next_try {
                let every = one
                    .interval
                    .map(|every| format!(" ({} {})", words.every, span_text(every)))
                    .unwrap_or_default();
                let _ = writeln!(text, "  {}: {}{every}", words.next_try, when_text(next));
            }
        }
        text.push('\n');
    }
    text
}

fn cut_bytes(text: &str, most: usize) -> String {
    if text.len() <= most {
        return text.to_owned();
    }
    let mut end = most;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}…", &text[..end])
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QueueState {
    Polled,
    NoWorker,
    Idle,
}

/// A queue with work waiting (running workflows, or a backlog) and no worker polling it is why
/// they wait.
pub fn queue_state(queue: &Queue, running: u64) -> QueueState {
    let polled = !queue.workflow_workers.is_empty() || !queue.activity_workers.is_empty();
    if polled {
        QueueState::Polled
    } else if running > 0 || queue.backlog > 0 {
        QueueState::NoWorker
    } else {
        QueueState::Idle
    }
}

fn running_on(reads: &BTreeMap<String, Read>, connection: &str, queue: &str) -> u64 {
    reads.get(connection).map_or(0, |read| {
        read.running.iter().filter(|one| one.queue == queue).count() as u64
    })
}

fn queue_row(
    connection: &str,
    queue: &str,
    described: &std::result::Result<Queue, String>,
    running: u64,
    many: bool,
    words: &Words,
) -> Value {
    let mut cells = json!({"queue": one_line(queue), "running": running});
    if many {
        cells["connection"] = json!(connection);
    }
    let mut row = json!({"id": format!("{connection}/{queue}")});
    match described {
        Ok(one) => {
            let state = queue_state(one, running);
            let (text, color) = match state {
                QueueState::Polled => (words.polled, "green"),
                QueueState::NoWorker => (words.no_worker, "red"),
                QueueState::Idle => (words.idle, "faint"),
            };
            cells["state"] = json!({"text": text, "color": color});
            cells["workflow_workers"] = json!(one.workflow_workers.len());
            cells["activity_workers"] = json!(one.activity_workers.len());
            cells["backlog"] = json!(one.backlog);
            cells["age"] = json!(one.backlog_age.map(span_text).unwrap_or_default());
            if state == QueueState::NoWorker {
                row["tone"] = json!("red");
            }
        }
        Err(why) => {
            cells["state"] = json!({"text": shortened(&one_line(why), 80), "color": "red"});
        }
    }
    row["cells"] = cells;
    row
}

/// A workflow's page in the Web UI.
fn web_page(connection: &Connection, id: &str, run: &str) -> String {
    format!(
        "{}/namespaces/{}/workflows/{}/{}/history",
        connection.web.trim_end_matches('/'),
        escaped(connection.namespace_shown()),
        escaped(id),
        escaped(run)
    )
}

/// A URL path segment: unreserved characters as they are, every other byte `%XX`.
fn escaped(text: &str) -> String {
    let mut out = String::new();
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
            out.push(char::from(byte));
        } else {
            let _ = write!(out, "%{byte:02X}");
        }
    }
    out
}

/// A span of milliseconds as people say it: `3d 4h`, `2h 5m`, `4m 12s`, `9s`, `0.3s`.
pub fn span_text(millis: u64) -> String {
    let seconds = millis / 1000;
    let (days, hours, minutes) = (seconds / 86_400, seconds / 3600 % 24, seconds / 60 % 60);
    if days > 0 {
        format!("{days}d {hours}h")
    } else if hours > 0 {
        format!("{hours}h {minutes}m")
    } else if minutes > 0 {
        format!("{minutes}m {}s", seconds % 60)
    } else if seconds > 0 {
        format!("{seconds}s")
    } else {
        format!("0.{}s", millis / 100)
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

/// The settings' `connections`: those that can be used, and why the others cannot.
fn named_connections(setting: Option<&Value>, words: &Words) -> (Vec<Connection>, Vec<String>) {
    let mut named: Vec<Connection> = Vec::new();
    let mut problems = Vec::new();
    for entry in setting
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice)
    {
        let one = Connection {
            name: model::text(entry, "/name").trim().to_owned(),
            profile: model::text(entry, "/profile").trim().to_owned(),
            namespace: model::text(entry, "/namespace").trim().to_owned(),
            address: model::text(entry, "/address").trim().to_owned(),
            web: model::text(entry, "/web").trim().to_owned(),
            from_settings: true,
            implicit: false,
        };
        if let Some(field) = kept::refusal(&one) {
            problems.push(format!(
                "{} ({}): {field}",
                words.setting_refused,
                one_line(&one.name)
            ));
        } else if named.iter().any(|other| other.name == one.name) {
            problems.push(format!("{}: {}", words.name_taken, one.name));
        } else {
            named.push(one);
        }
    }
    (named, problems)
}

/// The plugin as the protocol's loop holds it: shared with the threads it starts.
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
            "stats/get" if plugin.at_least(NUMBERS_FROM) => Ok(plugin.stats(params)?),
            "spans/list" if plugin.at_least(TIMELINES_FROM) => Ok(plugin.spans(params)?),
            "action/run" => Ok(plugin.act(params)?),
            "tool/call" => Ok(tools::call(plugin, params)),
            method @ ("sources/list" | "sources/add" | "sources/update" | "sources/remove")
                if plugin.at_least(SOURCES_FROM) =>
            {
                Ok(plugin.sources_asked(method, params)?)
            }
            other => Err(Refusal::no_method(other)),
        }
    }

    /// For the web page: read when asked, nothing told, the connections and the writes switched
    /// on the newest files.
    fn knows_web(&self) -> bool {
        true
    }

    fn start(self: Arc<Self>) {
        let plugin = Arc::clone(&self.0);
        if plugin.hello.started_for != StartedFor::Window {
            return;
        }

        for problem in &plugin.problems {
            plugin.peer.status(problem, "wrong");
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
    rpc::serve("unifyterm-temporal", |hello, peer| {
        Shared(Arc::new(Plugin::greeted(hello, peer)))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn row_ids_carry_the_connection_the_run_and_any_workflow_id() {
        let workflow = Workflow {
            id: "orders/2026/o-1".into(),
            run: "r-1".into(),
            kind: "Order".into(),
            status: Status::Running,
            started: None,
            closed: None,
            queue: String::new(),
            events: None,
            parent: None,
        };
        let id = row_id("prod", &workflow);
        assert_eq!(row_parts(&id), Some(("prod", "r-1", "orders/2026/o-1")));
        assert_eq!(row_parts("prod/r-1"), None);
        assert_eq!(row_parts("/r/x"), None);
    }

    #[test]
    fn search_text_with_quotes_is_not_sent() {
        assert!(searchable("order-"));
        assert!(searchable("订单"));
        for odd in ["a'b", "a\"b", "a\\b", "a\nb", "a`b", ""] {
            assert!(!searchable(odd), "{odd:?}");
        }
    }

    #[test]
    fn spans_as_people_say_them() {
        assert_eq!(span_text(300), "0.3s");
        assert_eq!(span_text(9_000), "9s");
        assert_eq!(span_text(252_000), "4m 12s");
        assert_eq!(span_text(7_500_000), "2h 5m");
        assert_eq!(span_text(273_600_000), "3d 4h");
    }

    #[test]
    fn a_web_page_escapes_every_part() {
        let connection = Connection {
            name: "prod".into(),
            namespace: "orders".into(),
            web: "https://ui.example.com/".into(),
            ..Connection::default()
        };
        assert_eq!(
            web_page(&connection, "a b/c?d", "r-1"),
            "https://ui.example.com/namespaces/orders/workflows/a%20b%2Fc%3Fd/r-1/history"
        );
        assert_eq!(
            web_page(&Connection::standing_in(), "x", "r"),
            "http://localhost:8233/namespaces/default/workflows/x/r/history"
        );
    }

    #[test]
    fn a_queue_with_work_and_no_worker_is_why_it_waits() {
        let empty = Queue::default();
        assert_eq!(queue_state(&empty, 2), QueueState::NoWorker);
        assert_eq!(queue_state(&empty, 0), QueueState::Idle);
        let backlog = Queue {
            backlog: 3,
            ..Queue::default()
        };
        assert_eq!(queue_state(&backlog, 0), QueueState::NoWorker);
        let polled = Queue {
            activity_workers: vec![model::Poller {
                identity: "w".into(),
                last: None,
                build: String::new(),
            }],
            ..Queue::default()
        };
        assert_eq!(queue_state(&polled, 5), QueueState::Polled);
    }

    #[test]
    fn counts_come_from_the_lists_unless_cut() {
        let one = |status: Status| Workflow {
            id: "w".into(),
            run: "r".into(),
            kind: String::new(),
            status,
            started: None,
            closed: None,
            queue: String::new(),
            events: None,
            parent: None,
        };
        let mut read = Read {
            running: vec![one(Status::Running)],
            ended: vec![
                one(Status::Failed),
                one(Status::Completed),
                one(Status::TimedOut),
            ],
            ..Read::default()
        };
        assert_eq!(Filter::ALL.map(|filter| read.count(filter)), [1, 1, 1, 4]);
        read.running_count = Some(5000);
        read.ended_counted = Some(Counted {
            all: 3000,
            by_status: vec![(Status::Failed, 40), (Status::TimedOut, 2)],
        });
        assert_eq!(
            Filter::ALL.map(|filter| read.count(filter)),
            [5000, 40, 2, 8000]
        );
    }

    #[test]
    fn a_signal_s_input_is_json_or_nothing() {
        let words = Words::of(false);
        assert_eq!(
            Write::signal("approve", "", words).expect("a signal"),
            Write::Signal {
                name: "approve".into(),
                input: None
            }
        );
        assert_eq!(
            Write::signal("approve", "{ \"by\": \"lin\" }", words).expect("a signal"),
            Write::Signal {
                name: "approve".into(),
                input: Some(r#"{"by":"lin"}"#.into())
            }
        );
        assert!(Write::signal("approve", "{half", words).is_err());
        assert!(Write::signal("", "1", words).is_err());
    }

    #[test]
    fn queries_of_the_filters() {
        assert_eq!(Filter::Running.query("T"), "ExecutionStatus = 'Running'");
        assert_eq!(
            Filter::All.query("T"),
            "ExecutionStatus = 'Running' OR CloseTime > 'T'"
        );
        assert!(since_text().ends_with('Z'));
    }
}
