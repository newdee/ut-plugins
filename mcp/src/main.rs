//! UnifyTerm's MCP servers plugin: the MCP servers this machine's agents are set up with (their own
//! files, only read) and the ones the person adds here, in one table; whether each answers, and
//! what it says it does (its name, its instructions, its tools), for the person and, through two
//! tools that only read, for agents; and a third, `mcp_call`, that calls a tool of a server the
//! person opened to calls. It never decides when a server is used: the agent does.
//!
//! A server is probed only when the person asks (`p`, `P`), in the background of the window's run;
//! what a probe found is kept in the plugin's folder, where the runs for agents read it. A run
//! for agents starts a server only for an agent's call, never to probe. The design:
//! `docs/design-mcp.md`.

mod client;
mod configs;
mod kept;
mod tools;
mod words;

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result, bail};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use ut_plugin_kit::rpc::{self, Hello, Peer, Refusal, StartedFor};
use ut_plugin_kit::sources::{self, Asked, Entry, FieldValue};
use ut_plugin_kit::text::{by_count, one_line, shortened};

use crate::client::{Context, Failure, Probed};
use crate::configs::{Agent, Folders, Found, Reach, Server, Style, Trust, Unread};
use crate::kept::{Calls, Outcome, Probe, Probes};
use crate::words::Words;

/// The table of servers.
pub const SERVERS: &str = "servers";
/// The person's own servers (UnifyTerm 0.21's sources view).
pub const ADDED: &str = "added";
const PROBE_DEFAULT: u64 = 20;
/// Probes run at once by `P`: each may start a command.
const PROBES_AT_ONCE: usize = 4;
/// How long UnifyTerm may take to give or delete a secret.
const SECRET_WITHIN: Duration = Duration::from_secs(5);
/// How much of a reason the table shows; details show it whole.
const REASON_MOST: usize = 300;
/// The lines of a tool's description details show.
const TOOL_LINES: usize = 3;
/// A row's id for a file of an agent's that does not read: never a server's (a name never
/// starts with it after `unique`, which trims).
const UNREAD_PREFIX: &str = "\u{1}file:";

/// How long the plugin waits for the person's answer: UnifyTerm gives up at 2 minutes (and
/// answers no), so this is only for a UnifyTerm that never answers.
const ASK_WITHIN: Duration = Duration::from_secs(130);
/// The first UnifyTerm that reads a tool's `waitSeconds`, passes `person/confirm` on and counts a
/// send that `maybeSent` (0.30.0).
const WAITS_FROM: (u64, u64) = (0, 30);
/// Seconds left between the end of a call's request and UnifyTerm's end of its wait: for ending
/// the server (up to [`ENDING`]) and answering.
const CALL_MARGIN: u64 = 15;
/// The longest ending a server takes once its request is over: its 2 s to end by itself (macOS,
/// Linux), then its process group or tree ended.
const ENDING: u64 = 3;
/// A UnifyTerm that reads no `waitSeconds` waits this long for every tool.
const OLD_HOST_WAIT: u64 = 10;

/// The person's answer to a question from a call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answered {
    Yes,
    No,
    /// Nobody could be asked.
    Cannot,
}

/// A server the person added: its name and the secrets UnifyTerm keeps its address and token in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Added {
    pub name: String,
    pub url_secret: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token_secret: Option<String>,
}

/// What a row shows of a server's state: its words, tag color, whether it needs the person.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct State {
    pub text: String,
    pub color: Option<&'static str>,
    pub attention: bool,
    pub ready: bool,
    /// Never probed, or its configuration changed since.
    pub unprobed: bool,
}

pub struct Plugin {
    peer: Peer,
    pub words: &'static Words,
    hello: Hello,
    folders: Option<Folders>,
    folder: Option<PathBuf>,
    within: Duration,
    probes: Mutex<Probes>,
    probing: Mutex<BTreeSet<String>>,
    added: Mutex<Vec<Added>>,
    /// The servers the person opened to agents' calls.
    calls: Mutex<Calls>,
}

impl Plugin {
    fn greeted(hello: &Hello, peer: Peer) -> Self {
        let setting = |key: &str| {
            hello
                .settings
                .get(key)
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|text| !text.is_empty())
                .map(PathBuf::from)
        };
        let folders = match setting("home") {
            Some(home) => Some(Folders {
                home,
                app_data: setting("app_data"),
                os: std::env::consts::OS.to_owned(),
            }),
            None => Folders::own(),
        };
        let folder = hello.data_dir.clone();
        let added = folder
            .as_ref()
            .map(|dir| ut_plugin_kit::state::load(&dir.join("added.json")))
            .unwrap_or_default();
        let probes = folder
            .as_ref()
            .map(|dir| ut_plugin_kit::state::load(&dir.join("probes.json")))
            .unwrap_or_default();
        let calls = folder
            .as_ref()
            .map(|dir| ut_plugin_kit::state::load(&dir.join("calls.json")))
            .unwrap_or_default();
        Self {
            peer,
            words: Words::of(hello.chinese()),
            hello: hello.clone(),
            folders,
            folder,
            within: Duration::from_secs(hello.number("probe_seconds", PROBE_DEFAULT, 5, 50)),
            probes: Mutex::new(probes),
            probing: Mutex::new(BTreeSet::new()),
            added: Mutex::new(added),
            calls: Mutex::new(calls),
        }
    }

    /// UnifyTerm 0.21's sources view: the person's own servers.
    fn sources_view(&self) -> bool {
        self.hello.host_at_least(0, 21)
    }

    /// UnifyTerm 0.25's line of numbers.
    fn numbers(&self) -> bool {
        self.hello.host_at_least(0, 25)
    }

    fn probes(&self) -> MutexGuard<'_, Probes> {
        self.probes.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn probing(&self) -> MutexGuard<'_, BTreeSet<String>> {
        self.probing.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn added(&self) -> MutexGuard<'_, Vec<Added>> {
        self.added.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn calls(&self) -> MutexGuard<'_, Calls> {
        self.calls.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The servers open to calls as kept: in a run for agents, as the window's run last wrote
    /// them (the person opens and closes them there).
    pub fn kept_calls(&self) -> Calls {
        match (&self.folder, self.hello.started_for) {
            (Some(dir), StartedFor::Tools) => ut_plugin_kit::state::load(&dir.join("calls.json")),
            _ => self.calls().clone(),
        }
    }

    fn save_calls(&self, calls: &Calls) -> Result<()> {
        match &self.folder {
            Some(dir) => ut_plugin_kit::state::save(&dir.join("calls.json"), calls),
            None => Ok(()),
        }
    }

    fn manifest_of(&self) -> Value {
        let words = self.words;
        let mut servers = json!({
            "id": SERVERS, "kind": "table", "title": words.servers, "filters": words.filters,
            "details": true,
            "columns": [
                {"id": "name", "title": words.name, "kind": "text", "grow": true},
                {"id": "state", "title": words.state, "kind": "tag"},
                {"id": "transport", "title": words.transport, "kind": "text"},
                {"id": "agents", "title": words.used_by, "kind": "text"},
                {"id": "tools", "title": words.tools, "kind": "number"},
                {"id": "calls", "title": words.calls, "kind": "text"},
                {"id": "probed", "title": words.probed, "kind": "time"}
            ]
        });
        if self.numbers() {
            servers["components"] =
                json!([{"type": "stats"}, {"type": "table"}, {"type": "detail"}]);
        }
        let mut views = vec![servers];
        if self.sources_view() {
            views.push(
                json!({"id": ADDED, "kind": "sources", "title": words.added_view,
                              "components": [sources::component(&self.fields(), &[], false)]}),
            );
        }
        json!({
            "protocol": rpc::PROTOCOL,
            "name": "mcp",
            "title": words.title,
            "version": env!("CARGO_PKG_VERSION"),
            "icon": "MC",
            "accent": "magenta",
            "views": views,
            "actions": [
                {"id": "probe", "title": words.probe, "key": "p", "on": "item", "views": [SERVERS]},
                {"id": "probe_all", "title": words.probe_all, "key": "P", "on": "view", "views": [SERVERS]},
                {"id": "refresh", "title": words.refresh, "key": "R", "on": "view", "views": [SERVERS]},
                {"id": "calls", "title": words.toggle_calls, "key": "c", "on": "item", "views": [SERVERS]}
            ],
            "tools": tools::offered()
        })
    }

    /// A server's fields in the sources view: a name, its address and a token, both kept by
    /// UnifyTerm as secrets (an address often holds a key).
    fn fields(&self) -> Value {
        let words = self.words;
        json!([
            {"id": "name", "label": words.name, "kind": "text", "required": true},
            {"id": "url", "label": words.address, "kind": "secret", "required": true, "hint": words.address_hint},
            {"id": "token", "label": words.token, "kind": "secret", "hint": words.token_hint}
        ])
    }

    /// Every server: the agents' (their files read now) and the person's, each once with an id
    /// of its own; and the agents' files that did not read.
    pub fn servers(&self) -> (Vec<Server>, Vec<Unread>) {
        let mut read = self.folders.as_ref().map(configs::read).unwrap_or_default();
        let added = self.kept_added();
        let file = self
            .folder
            .as_ref()
            .map(|dir| dir.join("added.json"))
            .unwrap_or_default();
        read.finds.extend(added.into_iter().map(|added| Found {
            agent: Agent::You,
            file: file.clone(),
            place: format!("added.{}", added.name),
            name: added.name,
            project: None,
            reach: Reach::Http {
                url: String::new(),
                headers: BTreeMap::new(),
            },
            trust: Trust::Yes,
            style: Style::Literal,
            unused: Vec::new(),
        }));
        (configs::servers(read.finds), read.unread)
    }

    /// The person's list as kept: in a run for agents, as the window's run last wrote it (a run
    /// for agents lives as long as the agent's session; the person adds and removes meanwhile).
    /// What lists the servers and what reaches one read it here alike.
    fn kept_added(&self) -> Vec<Added> {
        match (&self.folder, self.hello.started_for) {
            (Some(dir), StartedFor::Tools) => ut_plugin_kit::state::load(&dir.join("added.json")),
            _ => self.added().clone(),
        }
    }

    /// The probes as kept: in a run for agents, as the window's run last wrote them.
    pub fn kept_probes(&self) -> Probes {
        match (&self.folder, self.hello.started_for) {
            (Some(dir), StartedFor::Tools) => ut_plugin_kit::state::load(&dir.join("probes.json")),
            _ => self.probes().clone(),
        }
    }

    /// A server's state as a row shows it.
    pub fn state(&self, server: &Server, probe: Option<&Probe>, probing: bool) -> State {
        let words = self.words;
        let state = |text: &str, color, attention, ready, unprobed| State {
            text: text.to_owned(),
            color,
            attention,
            ready,
            unprobed,
        };
        if probing {
            return state(words.probing, Some("blue"), false, false, false);
        }
        match server.trust() {
            Trust::Off => return state(words.off, None, false, false, false),
            Trust::NotApproved => {
                return state(words.not_approved, Some("yellow"), true, false, false);
            }
            Trust::Yes => {}
        }
        match server.reach() {
            Reach::Missing => return state(words.incomplete, Some("red"), true, false, false),
            Reach::Sse { .. } | Reach::Other { .. } => {
                return state(words.not_spoken, None, false, false, false);
            }
            Reach::Stdio { .. } | Reach::Http { .. } => {}
        }
        match probe {
            Some(probe) if probe.fingerprint == server.fingerprint() => match &probe.outcome {
                Outcome::Ready => state(words.ready, Some("green"), false, true, false),
                Outcome::Failed { .. } => state(words.failed, Some("red"), true, false, false),
                Outcome::SignIn => state(words.sign_in, Some("yellow"), true, false, false),
            },
            Some(_) => state(words.changed, None, false, false, true),
            None => state(words.not_probed, None, false, false, true),
        }
    }

    /// Why a server cannot be probed: none when it can.
    fn not_probeable(&self, server: &Server) -> Option<String> {
        let words = self.words;
        match server.trust() {
            Trust::Off => return Some(words.why_off.to_owned()),
            Trust::NotApproved => return Some(words.why_not_approved.to_owned()),
            Trust::Yes => {}
        }
        match server.reach() {
            Reach::Sse { .. } => Some(words.why_sse.to_owned()),
            Reach::Missing => Some(words.why_nothing.to_owned()),
            Reach::Other { kind } => Some(format!("{}: {kind}", words.why_not_spoken)),
            Reach::Stdio { .. } | Reach::Http { .. } => None,
        }
    }

    fn rows(&self, params: &Value) -> Result<Value> {
        let words = self.words;
        let view = rpc::text(params, "view")?;
        if view != SERVERS {
            bail!("no table {view:?}");
        }
        let filter = params
            .get("filter")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let filter = words
            .filters
            .iter()
            .position(|name| *name == filter)
            .unwrap_or(0);
        let query = params
            .get("query")
            .and_then(Value::as_str)
            .map(|query| query.trim().to_lowercase())
            .filter(|query| !query.is_empty());
        let (servers, unread) = self.servers();
        let probes = self.kept_probes();
        let calls = self.kept_calls();
        let probing = self.probing().clone();
        let mut rows = Vec::new();
        // How many rows each filter keeps of those the query finds (UnifyTerm 0.32 shows them
        // beside the filters), by the filters' order.
        let mut counts = [0_usize; 4];
        for server in &servers {
            let probe = kept::of(&probes, server);
            let state = self.state(server, probe, probing.contains(&server.id));
            let agents = self.agents_of(server);
            let found = query.as_ref().is_none_or(|query| {
                [&server.name, &agents, &server.reach().shown()]
                    .into_iter()
                    .any(|text| text.to_lowercase().contains(query))
            });
            if !found {
                continue;
            }
            let kept_by = [true, state.ready, state.attention, state.unprobed];
            for (count, kept) in counts.iter_mut().zip(kept_by) {
                *count += usize::from(kept);
            }
            if !kept_by[filter] {
                continue;
            }
            let mut tag = json!({"text": state.text});
            if let Some(color) = state.color {
                tag["color"] = json!(color);
            }
            let mut row = json!({
                "id": server.id,
                "cells": {
                    "name": server.name,
                    "state": tag,
                    "transport": server.reach().transport(),
                    "agents": agents
                }
            });
            if let Some(good) = probe.and_then(|probe| probe.good.as_ref()) {
                row["cells"]["tools"] = json!(good.tools.len());
            }
            if let Some(probe) = probe {
                row["cells"]["probed"] = json!(probe.at);
            }
            if kept::open(&calls, server) {
                row["cells"]["calls"] = json!(words.calls_on);
            }
            if matches!(server.trust(), Trust::Off) {
                row["tone"] = json!("faint");
            }
            rows.push(row);
        }
        // A file that cannot be read is in All and Needs you.
        let unread = self.unread_rows(&unread, query.as_deref());
        counts[0] += unread.len();
        counts[2] += unread.len();
        if matches!(filter, 0 | 2) {
            rows.extend(unread);
        }
        let counts: serde_json::Map<String, Value> = words
            .filters
            .iter()
            .zip(counts)
            .map(|(name, count)| ((*name).to_owned(), json!(count)))
            .collect();
        Ok(json!({"rows": rows, "counts": counts}))
    }

    /// The rows of the agents' files that could not be read that the query (lowercased) finds,
    /// each by its place among all of them.
    fn unread_rows(&self, unread: &[Unread], query: Option<&str>) -> Vec<Value> {
        let words = self.words;
        let mut rows = Vec::new();
        for (n, file) in unread.iter().enumerate() {
            let name = file
                .file
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default();
            let agent = file.agent.name(words.you);
            let found = query.is_none_or(|query| {
                [&name, agent]
                    .iter()
                    .any(|text| text.to_lowercase().contains(query))
            });
            if found {
                rows.push(json!({
                    "id": format!("{UNREAD_PREFIX}{n}"),
                    "cells": {"name": name, "state": {"text": words.unreadable, "color": "red"},
                              "transport": "", "agents": agent}
                }));
            }
        }
        rows
    }

    /// The agents a server is set up in, by name.
    pub fn agents_of(&self, server: &Server) -> String {
        server
            .agents()
            .iter()
            .map(|agent| agent.name(self.words.you))
            .collect::<Vec<_>>()
            .join(", ")
    }

    /// A row's details: its fields in order, then the server's own words.
    #[allow(clippy::too_many_lines)]
    fn row(&self, params: &Value) -> Result<Value> {
        let words = self.words;
        let view = rpc::text(params, "view")?;
        if view != SERVERS {
            bail!("no table {view:?}");
        }
        let id = rpc::text(params, "id")?;
        let (servers, unread) = self.servers();
        if let Some(n) = id.strip_prefix(UNREAD_PREFIX) {
            let file = n
                .parse::<usize>()
                .ok()
                .and_then(|n| unread.get(n))
                .with_context(|| format!("{}: {id}", words.no_server))?;
            return Ok(json!({
                "title": file.file.display().to_string(),
                "fields": [
                    {"label": words.state, "value": words.unreadable},
                    {"label": words.used_by, "value": file.agent.name(words.you)},
                    {"label": words.file, "value": file.file.display().to_string()}
                ],
                "text": file.why
            }));
        }
        let server = servers
            .iter()
            .find(|server| server.id == id)
            .with_context(|| format!("{}: {id}", words.no_server))?;
        let probes = self.kept_probes();
        let probe = kept::of(&probes, server);
        let state = self.state(server, probe, self.probing().contains(&server.id));
        let when = |at: i64| {
            chrono::DateTime::from_timestamp_millis(at)
                .map(|at| {
                    at.with_timezone(&chrono::Local)
                        .format("%Y-%m-%d %H:%M:%S")
                        .to_string()
                })
                .unwrap_or_default()
        };
        let mut state_text = state.text.clone();
        if let Some(Probe {
            outcome: Outcome::Failed { reason },
            ..
        }) = probe.filter(|probe| probe.fingerprint == server.fingerprint())
        {
            state_text = format!("{state_text}: {reason}");
        } else if let Some(why) = self.not_probeable(server) {
            state_text = format!("{state_text}: {why}");
        }
        let mut fields = vec![
            (words.state, state_text),
            (words.transport, server.reach().transport().to_owned()),
            (words.reached_by, server.reach().shown()),
            (words.used_by, self.agents_of(server)),
            (
                words.calls,
                if kept::open(&self.kept_calls(), server) {
                    words.calls_on
                } else {
                    words.calls_off
                }
                .to_owned(),
            ),
        ];
        for found in &server.finds {
            let mut place = format!("{} — {}", found.file.display(), found.place);
            if found.agent == Agent::You {
                words.added_here.clone_into(&mut place);
            }
            if found.trust != Trust::Yes {
                let trust = if found.trust == Trust::Off {
                    words.off
                } else {
                    words.not_approved
                };
                place = format!("{place} ({trust})");
            }
            for unused in &found.unused {
                place = format!("{place} ({}: {unused})", words.not_used);
            }
            fields.push((
                words.source,
                format!("{}: {place}", found.agent.name(words.you)),
            ));
        }
        if let Reach::Stdio { env, .. } = server.reach()
            && !env.is_empty()
        {
            // The names, never the values.
            fields.push((
                words.environment,
                env.keys().cloned().collect::<Vec<_>>().join(", "),
            ));
        }
        if let Reach::Http { headers, .. } = server.reach()
            && !headers.is_empty()
        {
            fields.push((
                words.headers,
                headers.keys().cloned().collect::<Vec<_>>().join(", "),
            ));
        }
        let good = probe.and_then(|probe| probe.good.as_ref().map(|good| (good, probe.good_at)));
        if let Some((good, _)) = good {
            fields.push((words.server_name, good.name.clone()));
            fields.push((words.server_title, good.title.clone()));
            fields.push((words.version, good.version.clone()));
            fields.push((words.era, good.era.clone()));
        }
        if let Some(probe) = probe {
            fields.push((words.probed, when(probe.at)));
        }
        let mut text = String::new();
        match good {
            // Probed and never answered is not never probed.
            None if probe.is_some() => text.push_str(words.never_answered),
            None => text.push_str(words.never_described),
            Some((good, good_at)) => {
                let current = probe.is_some_and(|probe| {
                    probe.fingerprint == server.fingerprint() && probe.outcome == Outcome::Ready
                });
                if !current {
                    text.push_str(
                        &words
                            .old_description
                            .replace("{at}", &when(good_at.unwrap_or_default())),
                    );
                    text.push_str("\n\n");
                }
                text.push_str(&describe(good, words));
            }
        }
        Ok(json!({
            "title": server.name,
            "fields": fields
                .into_iter()
                .filter(|(_, value)| !value.is_empty())
                .map(|(label, value)| json!({"label": label, "value": value}))
                .collect::<Vec<_>>(),
            "text": text
        }))
    }

    fn stats(&self, params: &Value) -> Result<Value> {
        let words = self.words;
        let view = rpc::text(params, "view")?;
        if view != SERVERS {
            bail!("no numbers for {view:?}");
        }
        let (servers, unread) = self.servers();
        let probes = self.kept_probes();
        let probing = self.probing().clone();
        let states: Vec<State> = servers
            .iter()
            .map(|server| {
                self.state(
                    server,
                    kept::of(&probes, server),
                    probing.contains(&server.id),
                )
            })
            .collect();
        let ready = states.iter().filter(|state| state.ready).count();
        let attention = states.iter().filter(|state| state.attention).count() + unread.len();
        let tools: usize = servers
            .iter()
            .zip(&states)
            .filter(|(_, state)| state.ready)
            .filter_map(|(server, _)| kept::of(&probes, server)?.good.as_ref())
            .map(|good| good.tools.len())
            .sum();
        let mut attention_stat =
            json!({"label": words.attention_count, "value": attention, "kind": "number"});
        if attention > 0 {
            attention_stat["tone"] = json!("red");
        }
        let mut ready_stat = json!({"label": words.ready_count, "value": ready, "kind": "number"});
        if ready > 0 {
            ready_stat["tone"] = json!("green");
        }
        Ok(json!({"stats": [
            {"label": words.servers_count, "value": servers.len(), "kind": "number"},
            ready_stat,
            attention_stat,
            {"label": words.tools_count, "value": tools, "kind": "number"}
        ]}))
    }

    fn act(self: &Arc<Self>, params: &Value) -> Result<Value> {
        let words = self.words;
        let action = rpc::text(params, "action")?;
        match action {
            "refresh" => {
                self.peer.changed(SERVERS, None);
                Ok(json!({"note": words.reread}))
            }
            "probe" => {
                let id = rpc::text(params, "item")?;
                if id.starts_with(UNREAD_PREFIX) {
                    bail!("{}", words.why_unreadable);
                }
                let (servers, _) = self.servers();
                let server = servers
                    .into_iter()
                    .find(|server| server.id == id)
                    .with_context(|| format!("{}: {id}", words.no_server))?;
                if let Some(why) = self.not_probeable(&server) {
                    bail!("{why}");
                }
                if !self.probing().insert(server.id.clone()) {
                    return Ok(json!({"note": words.already_probing}));
                }
                self.peer.changed(SERVERS, None);
                let plugin = Arc::clone(self);
                std::thread::spawn(move || plugin.probe_and_keep(&server));
                Ok(json!({"note": words.probing_one}))
            }
            "calls" => {
                let id = rpc::text(params, "item")?;
                if id.starts_with(UNREAD_PREFIX) {
                    bail!("{}", words.why_unreadable);
                }
                let (servers, _) = self.servers();
                let ids: BTreeSet<String> =
                    servers.iter().map(|server| server.id.clone()).collect();
                let server = servers
                    .into_iter()
                    .find(|server| server.id == id)
                    .with_context(|| format!("{}: {id}", words.no_server))?;
                // What cannot be probed cannot be called.
                if let Some(why) = self.not_probeable(&server) {
                    bail!("{why}");
                }
                let now = chrono::Utc::now().timestamp_millis();
                let open = {
                    let mut calls = self.calls();
                    let mut changed = calls.clone();
                    // Servers gone from every file leave the file (housekeeping). Until then one
                    // that comes back unchanged, at the same place, is the one the person opened:
                    // still open. Not on every reading: a file read while the person edits it
                    // would close its servers.
                    changed.retain(|id, _| ids.contains(id));
                    let open = kept::toggle(&mut changed, &server, now);
                    self.save_calls(&changed)?;
                    *calls = changed;
                    open
                };
                self.peer.changed(SERVERS, None);
                let note = if open {
                    words.calls_turned_on
                } else {
                    words.calls_turned_off
                };
                Ok(json!({"note": note.replace("{server}", &server.name)}))
            }
            "probe_all" => {
                let (servers, _) = self.servers();
                let queue: VecDeque<Server> = {
                    let mut probing = self.probing();
                    servers
                        .into_iter()
                        .filter(|server| self.not_probeable(server).is_none())
                        .filter(|server| probing.insert(server.id.clone()))
                        .collect()
                };
                if queue.is_empty() {
                    return Ok(json!({"note": words.nothing_to_probe}));
                }
                let count = queue.len();
                self.peer.changed(SERVERS, None);
                let queue = Arc::new(Mutex::new(queue));
                for _ in 0..PROBES_AT_ONCE.min(count) {
                    let plugin = Arc::clone(self);
                    let queue = Arc::clone(&queue);
                    std::thread::spawn(move || {
                        loop {
                            let next = queue
                                .lock()
                                .unwrap_or_else(PoisonError::into_inner)
                                .pop_front();
                            let Some(server) = next else { return };
                            plugin.probe_and_keep(&server);
                        }
                    });
                }
                Ok(
                    json!({"note": by_count(count, words.probing_many_one, words.probing_many).replace("{n}", &count.to_string())}),
                )
            }
            other => bail!("no action {other:?}"),
        }
    }

    /// Probes `server` (already marked as probing), keeps what was found, and tells UnifyTerm.
    fn probe_and_keep(&self, server: &Server) {
        let words = self.words;
        let found = server.found();
        let reach = match self.reach_of(found, 2 * SECRET_WITHIN) {
            Ok(reach) => Ok(reach),
            Err(error) => Err(format!("{error:#}")),
        };
        let (outcome, description) = match reach {
            Err(why) => (Outcome::Failed { reason: why }, None),
            Ok(reach) => self.with_context(found, self.within, |context| {
                let secrets = client::secrets_of(&reach, context);
                match client::probe(&reach, context) {
                    Probed::Ready(description) => (Outcome::Ready, Some(description)),
                    Probed::SignIn => (Outcome::SignIn, None),
                    Probed::Failed(failure) => (
                        Outcome::Failed {
                            reason: hidden(&self.reason(&failure, self.within), &secrets),
                        },
                        None,
                    ),
                }
            }),
        };
        let tone = if outcome == Outcome::Ready {
            "fine"
        } else {
            "wrong"
        };
        let note = match &outcome {
            Outcome::Ready => format!(
                "{}: {} ({} {})",
                server.name,
                words.ready,
                description.as_ref().map_or(0, |good| good.tools.len()),
                words.tools
            ),
            Outcome::Failed { reason } => format!("{}: {}: {reason}", server.name, words.failed),
            Outcome::SignIn => format!("{}: {}", server.name, words.sign_in),
        };
        let now = chrono::Utc::now().timestamp_millis();
        let saved = {
            let mut probes = self.probes();
            // A server of the person's removed while it was probed: nothing of it is kept. Asked
            // with the probes held: a removal takes it from the list before it takes its probe,
            // so it is either seen gone here or its probe is taken after this one is kept.
            if found.agent == Agent::You
                && !self.added().iter().any(|added| added.name == found.name)
            {
                drop(probes);
                self.probing().remove(&server.id);
                self.peer.changed(SERVERS, None);
                return;
            }
            kept::keep(&mut probes, server, now, outcome, description);
            match &self.folder {
                Some(dir) => ut_plugin_kit::state::save(&dir.join("probes.json"), &*probes),
                None => Ok(()),
            }
        };
        self.probing().remove(&server.id);
        self.peer.changed(SERVERS, None);
        if self.sources_view() && found.agent == Agent::You {
            self.peer.changed(ADDED, None);
        }
        match saved {
            Ok(()) => self
                .peer
                .status(&shortened(&one_line(&note), REASON_MOST), tone),
            Err(error) => self
                .peer
                .status(&format!("{}: {error:#}", words.not_kept), "wrong"),
        }
    }

    /// How a source is reached: the person's own with its address and token from UnifyTerm's
    /// secrets, read within `most` in all; an agent's as its file says.
    fn reach_of(&self, found: &Found, most: Duration) -> Result<Reach> {
        if found.agent != Agent::You {
            return Ok(found.reach.clone());
        }
        // Each secret within UnifyTerm's time for one, and all of them within `most`.
        let until = Instant::now() + most;
        let wait = || SECRET_WITHIN.min(until.saturating_duration_since(Instant::now()));
        let added = self
            .kept_added()
            .into_iter()
            .find(|added| added.name == found.name)
            .with_context(|| format!("{}: {}", self.words.no_server, found.name))?;
        let url = self
            .peer
            .secret(&added.url_secret, wait())?
            .with_context(|| self.words.secret_gone)?;
        let mut headers = BTreeMap::new();
        if let Some(token_secret) = &added.token_secret
            && let Some(token) = self.peer.secret(token_secret, wait())?
        {
            let token = token.trim();
            if !token.is_empty() {
                headers.insert("Authorization".to_owned(), format!("Bearer {token}"));
            }
        }
        Ok(Reach::Http {
            url: url.trim().to_owned(),
            headers,
        })
    }

    /// What a probe or a call of `found`'s server needs besides the configuration, taking at
    /// most `within`: given to `work`.
    fn with_context<R>(
        &self,
        found: &Found,
        within: Duration,
        work: impl FnOnce(&Context<'_>) -> R,
    ) -> R {
        let env = |name: &str| std::env::var(name).ok();
        let home = self
            .folders
            .as_ref()
            .map(|folders| folders.home.clone())
            .unwrap_or_default();
        work(&Context {
            style: found.style,
            home: &home,
            env: &env,
            within,
            client_version: env!("CARGO_PKG_VERSION"),
            proxy: self.hello.proxy.as_deref(),
        })
    }

    /// Calls `tool` of `server` with `arguments` in `era`, taking at most `within` (reading the
    /// person's secrets for it included): what came back, and the values no answer may show (the
    /// configuration's keys).
    pub fn call_server(
        &self,
        server: &Server,
        era: &str,
        tool: &client::Tool,
        arguments: &Value,
        within: Duration,
    ) -> (client::Called, Vec<String>) {
        let found = server.found();
        let started = Instant::now();
        match self.reach_of(found, within) {
            Err(error) => (
                client::Called::Failed(Failure::NotStarted(format!("{error:#}"))),
                Vec::new(),
            ),
            Ok(reach) => {
                self.with_context(found, within.saturating_sub(started.elapsed()), |context| {
                    let secrets = client::secrets_of(&reach, context);
                    (client::call(&reach, context, era, tool, arguments), secrets)
                })
            }
        }
    }

    /// Asks the person, in the agent's window (UnifyTerm passes the question on as MCP
    /// elicitation): yes, no, or cannot (no way to ask: the agent shows no questions, or this
    /// UnifyTerm asks nothing: before 0.30 it answers -32601, an error like any).
    pub fn ask_person(&self, message: &str) -> Answered {
        match self
            .peer
            .ask("person/confirm", &json!({"message": message}), ASK_WITHIN)
        {
            Ok(answer) => match answer.get("answer").and_then(Value::as_str) {
                Some("yes") => Answered::Yes,
                Some("no") => Answered::No,
                _ => Answered::Cannot,
            },
            Err(_) => Answered::Cannot,
        }
    }

    /// How long a call's request may take: UnifyTerm's wait for `mcp_call` less the time to end
    /// the server and answer, so the plugin's answer arrives while UnifyTerm still waits (0.30
    /// drops a late answer, and the run's next call waits behind it; before 0.30 a late answer
    /// restarts the plugin); with a UnifyTerm that reads no `waitSeconds`, within its 10 s (6 s).
    pub fn call_within(&self) -> Duration {
        Duration::from_secs(if self.hello.host_at_least(WAITS_FROM.0, WAITS_FROM.1) {
            tools::CALL_WAIT - CALL_MARGIN
        } else {
            OLD_HOST_WAIT - ENDING - 1
        })
    }

    /// A probe's or a call's failure in the plugin's words (a library's reason quoted);
    /// `within`: the time it had.
    fn reason(&self, failure: &Failure, within: Duration) -> String {
        let words = self.words;
        let with = |lead: &str, said: &str| {
            let said = one_line(said);
            if said.is_empty() {
                lead.to_owned()
            } else {
                format!("{lead}: {}", shortened(&said, REASON_MOST))
            }
        };
        match failure {
            Failure::NotStarted(why) => with(words.did_not_start, why),
            Failure::NoAnswer => words
                .no_answer_in
                .replace("{n}", &within.as_secs().to_string()),
            Failure::Ended(said) => with(words.ended, said),
            Failure::Refused(message) => with(words.refused, message),
            Failure::Status(status, body) => with(&format!("{} {status}", words.http_said), body),
            Failure::Network(why) => with(words.unreachable, why),
            Failure::NotMcp(method) => format!("{} ({method})", words.not_mcp),
            Failure::NotSpoken(kind) => format!("{}: {kind}", words.why_not_spoken),
            Failure::Missing(names) => format!("{}: {}", words.not_set, names.join(", ")),
            Failure::NotCallable(why) => with(words.not_callable, why),
            Failure::WantsInput => words.wants_input.to_owned(),
        }
    }

    /// `sources/*` of the person's servers (UnifyTerm 0.21).
    fn sources_asked(self: &Arc<Self>, method: &str, params: &Value) -> Result<Value> {
        let words = self.words;
        let asked = Asked::read(params)?;
        if asked.view != ADDED {
            bail!("no sources view {:?}", asked.view);
        }
        match method {
            "sources/list" => Ok(sources::listed(&self.entries(), &[])),
            "sources/add" => self.add(&asked),
            "sources/remove" => {
                let id = asked.id()?;
                // Its row's id, before it goes: its probe goes with it (one added again later
                // with the same name is another server).
                let row = self.servers().0.into_iter().find(|server| {
                    server
                        .finds
                        .iter()
                        .any(|found| found.agent == Agent::You && found.name == id)
                });
                let (at, gone) = {
                    let mut added = self.added();
                    let at = added
                        .iter()
                        .position(|added| added.name == id)
                        .with_context(|| words.gone)?;
                    (at, added.remove(at))
                };
                if let Err(error) = self.save_added() {
                    self.added().insert(at, gone);
                    return Err(error);
                }
                // Its secrets are UnifyTerm's to delete (the names in the last list).
                if let Some(row) = &row {
                    let mut calls = self.calls();
                    if calls.remove(&row.id).is_some() {
                        self.save_calls(&calls)?;
                    }
                }
                if let Some(row) = row {
                    let mut probes = self.probes();
                    if let (Some(_), Some(dir)) = (probes.remove(&row.id), &self.folder) {
                        ut_plugin_kit::state::save(&dir.join("probes.json"), &*probes)?;
                    }
                }
                self.peer.changed(SERVERS, None);
                self.peer.changed(ADDED, None);
                Ok(json!({"note": words.removed}))
            }
            "sources/update" => bail!("{}", words.not_changeable),
            other => bail!("no method {other:?}"),
        }
    }

    /// `sources/add`: a name not taken, an address that is a web address (UnifyTerm keeps it, and
    /// the token, as secrets already). Probed at once in the background.
    fn add(self: &Arc<Self>, asked: &Asked) -> Result<Value> {
        let words = self.words;
        let name = one_line(asked.text("name"));
        if name.is_empty() {
            bail!("{}", words.name_needed);
        }
        if self.added().iter().any(|added| added.name == name) {
            bail!("{}", words.taken);
        }
        let Some(FieldValue::Secret(url_secret)) = asked.fields.get("url") else {
            bail!("the address is not a secret: UnifyTerm keeps it");
        };
        let url = self
            .peer
            .secret(url_secret, SECRET_WITHIN)?
            .unwrap_or_default();
        let lower = url.trim().to_ascii_lowercase();
        if !(lower.starts_with("https://") || lower.starts_with("http://")) {
            bail!("{}", words.not_a_web_address);
        }
        let token_secret = match asked.fields.get("token") {
            Some(FieldValue::Secret(secret)) => Some(secret.clone()),
            _ => None,
        };
        self.added().push(Added {
            name: name.clone(),
            url_secret: url_secret.clone(),
            token_secret,
        });
        if let Err(error) = self.save_added() {
            self.added().retain(|added| added.name != name);
            return Err(error);
        }
        self.peer.changed(SERVERS, None);
        self.peer.changed(ADDED, None);
        let (servers, _) = self.servers();
        if let Some(server) = servers.into_iter().find(|server| {
            server
                .finds
                .iter()
                .any(|found| found.agent == Agent::You && found.name == name)
        }) && self.probing().insert(server.id.clone())
        {
            let plugin = Arc::clone(self);
            std::thread::spawn(move || plugin.probe_and_keep(&server));
        }
        Ok(json!({"id": name, "note": words.added_probing}))
    }

    /// The person's servers as the sources view shows them.
    fn entries(&self) -> Vec<Entry> {
        let (servers, _) = self.servers();
        let probes = self.kept_probes();
        let probing = self.probing().clone();
        self.added()
            .iter()
            .map(|added| {
                let server = servers.iter().find(|server| {
                    server
                        .finds
                        .iter()
                        .any(|found| found.agent == Agent::You && found.name == added.name)
                });
                let probe = server.and_then(|server| kept::of(&probes, server));
                let state = server.map(|server| {
                    let state = self.state(server, probe, probing.contains(&server.id));
                    let tone = if state.ready {
                        "fine"
                    } else if state.attention {
                        "wrong"
                    } else {
                        "waiting"
                    };
                    let text = match probe.map(|probe| &probe.outcome) {
                        Some(Outcome::Failed { reason }) if state.attention => {
                            shortened(&format!("{}: {reason}", state.text), REASON_MOST)
                        }
                        _ => state.text,
                    };
                    (text, tone)
                });
                let mut fields = vec![
                    ("name".to_owned(), FieldValue::Text(added.name.clone())),
                    (
                        "url".to_owned(),
                        FieldValue::Secret(added.url_secret.clone()),
                    ),
                ];
                if let Some(token) = &added.token_secret {
                    fields.push(("token".to_owned(), FieldValue::Secret(token.clone())));
                }
                Entry {
                    id: added.name.clone(),
                    fields,
                    from: sources::From::Here,
                    state,
                    read: probe.map(|probe| probe.at),
                    count: probe
                        .and_then(|probe| probe.good.as_ref())
                        .map(|good| u64::try_from(good.tools.len()).unwrap_or(u64::MAX)),
                }
            })
            .collect()
    }

    fn save_added(&self) -> Result<()> {
        let Some(dir) = &self.folder else {
            return Ok(());
        };
        ut_plugin_kit::state::save(&dir.join("added.json"), &*self.added())
    }
}

/// A reason with every secret value of the configuration put out of sight.
fn hidden(reason: &str, secrets: &[String]) -> String {
    let mut reason = reason.to_owned();
    for secret in secrets {
        reason = reason.replace(secret.as_str(), "…");
    }
    reason
}

/// A description as details show it: the server's own words, then each tool.
fn describe(good: &client::Description, words: &Words) -> String {
    let mut text = String::new();
    if !good.description.trim().is_empty() {
        text.push_str(good.description.trim());
        text.push_str("\n\n");
    }
    text.push_str(words.instructions);
    text.push('\n');
    if good.instructions.trim().is_empty() {
        text.push_str(words.no_instructions);
    } else {
        text.push_str(good.instructions.trim());
    }
    text.push_str("\n\n");
    text.push_str(
        &words
            .tools_heading
            .replace("{n}", &good.tools.len().to_string()),
    );
    if good.cut {
        text.push_str(" (");
        text.push_str(words.more_left_out);
        text.push(')');
    }
    for tool in &good.tools {
        text.push_str("\n\n");
        text.push_str(&tool.name);
        if !tool.title.is_empty() && tool.title != tool.name {
            text.push_str(" — ");
            text.push_str(&tool.title);
        }
        let mut hints = Vec::new();
        if tool.read_only == Some(true) {
            hints.push(words.read_only);
        }
        if tool.destructive == Some(true) && tool.read_only != Some(true) {
            hints.push(words.destructive);
        }
        if !hints.is_empty() {
            text.push_str(" [");
            text.push_str(&hints.join(", "));
            text.push(']');
        }
        for line in tool
            .description
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .take(TOOL_LINES)
        {
            text.push_str("\n  ");
            text.push_str(&shortened(line, REASON_MOST));
        }
    }
    text
}

/// The plugin as the protocol's loop holds it: shared with the probes' threads.
struct Shared(Arc<Plugin>);

impl rpc::Plugin for Shared {
    fn manifest(&self) -> Value {
        self.0.manifest_of()
    }

    fn answer(&self, method: &str, params: &Value) -> std::result::Result<Value, Refusal> {
        let plugin = &self.0;
        // A run for agents probes nothing, acts on nothing and never writes the plugin's files
        // (the window's run does all three); it starts a server only for `mcp_call`. Held here,
        // not left to what UnifyTerm asks of it.
        if plugin.hello.started_for == StartedFor::Tools
            && (method == "action/run" || method.starts_with("sources/"))
        {
            return Err(anyhow::anyhow!("{}", plugin.words.agents_only_read).into());
        }
        match method {
            "rows/list" => Ok(plugin.rows(params)?),
            "row/get" => Ok(plugin.row(params)?),
            "stats/get" if plugin.numbers() => Ok(plugin.stats(params)?),
            "action/run" => Ok(plugin.act(params)?),
            "tool/call" => Ok(tools::call(plugin, params)),
            method @ ("sources/list" | "sources/add" | "sources/update" | "sources/remove")
                if plugin.sources_view() =>
            {
                Ok(plugin.sources_asked(method, params)?)
            }
            other => Err(Refusal::no_method(other)),
        }
    }

    /// A probe cut short by the end leaves no command behind.
    fn stop(&self) {
        client::end_all();
    }
}

fn main() {
    rpc::serve("unifyterm-mcp", |hello, peer| {
        Shared(Arc::new(Plugin::greeted(hello, peer)))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reason_never_shows_a_secret() {
        let secrets = vec!["https://x/mcp?key=abcdef".to_owned(), "abcdef".to_owned()];
        assert_eq!(
            hidden("cannot reach https://x/mcp?key=abcdef (abcdef)", &secrets),
            "cannot reach … (…)"
        );
    }

    #[test]
    fn a_description_lists_the_tools_with_their_hints() {
        let good = client::Description {
            era: "2025-11-25".into(),
            name: "docs".into(),
            instructions: "Search first.".into(),
            tools: vec![
                client::Tool {
                    name: "search".into(),
                    title: "Search".into(),
                    description: "Finds pages.\n\nSecond line.\nThird.\nFourth.".into(),
                    read_only: Some(true),
                    ..client::Tool::default()
                },
                client::Tool {
                    name: "drop".into(),
                    destructive: Some(true),
                    ..client::Tool::default()
                },
            ],
            ..client::Description::default()
        };
        let text = describe(&good, Words::of(false));
        assert!(text.contains("Search first."), "{text}");
        assert!(
            text.contains("search — Search [read only]\n  Finds pages.\n  Second line.\n  Third."),
            "{text}"
        );
        assert!(!text.contains("Fourth"), "at most {TOOL_LINES} lines");
        assert!(text.contains("drop [destructive]"), "{text}");
    }
}
