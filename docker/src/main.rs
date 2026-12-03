//! UnifyTerm's Docker plugin: the containers as a table (state, CPU, memory, ports, when they
//! started) with each one's details beside it, a container's output as a log that keeps coming,
//! a shell in a container in a tab of its own, and restart, stop and start of the containers
//! marked (each asked first). It needs UnifyTerm 0.15 (tables, logs, tabs); with UnifyTerm 0.16
//! the containers' CPU and memory are charts too.
//!
//! It does all its work through the docker command, in its own context. The containers are read
//! every few seconds in the background; their CPU and memory come from `docker stats` left
//! running, so a table read never waits for a sample.

mod charts;
mod engine;
mod tools;
mod words;

use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{Context as _, Result, bail};
use serde_json::{Value, json};
use ut_plugin_kit::command::{Following, Printed, Program, Stopper};
use ut_plugin_kit::rpc::{self, ASKED_WITHIN, Hello, Peer, Refusal};
use ut_plugin_kit::text::one_line;

use crate::charts::Charts;
use crate::engine::{Container, Docker, Usage};
use crate::words::Words;

pub const CONTAINERS: &str = "containers";
pub const LOGS: &str = "logs";
/// How often the containers are read in the background.
const READ_EVERY: Duration = Duration::from_secs(3);
const REFRESH_DEFAULT: u64 = 5;
/// The most lines in one `log/lines` (UnifyTerm drops more).
const LINES_MOST: usize = 1000;
/// How long lines are gathered before they are told.
const GATHER: Duration = Duration::from_millis(100);

/// What was read of Docker.
#[derive(Debug, Default)]
pub struct State {
    pub containers: Vec<Container>,
    /// By short id.
    pub usage: HashMap<String, Usage>,
    pub version: Option<String>,
    pub cores: u32,
    pub failed: Option<String>,
    /// When it was last read (a failure too).
    pub read_at: Option<Instant>,
}

/// A log being followed: what ends it (its lines are read by its own thread).
struct Stream {
    stopper: Stopper,
}

pub struct Plugin {
    pub peer: Peer,
    pub words: &'static Words,
    pub docker: std::result::Result<Docker, String>,
    pub state: Mutex<State>,
    refresh: u64,
    /// The Compose projects seen, as filters (kept in the folder: the manifest is written before
    /// Docker is asked anything).
    projects: Vec<String>,
    projects_at: Option<PathBuf>,
    streams: Mutex<HashMap<String, Stream>>,
    streams_made: AtomicU64,
    action_within: Duration,
    wake: Mutex<Option<Sender<()>>>,
    /// The rounds run (a window's run): what is kept is kept fresh by them.
    watching: AtomicBool,
    /// What ends `docker stats`, left running by the rounds.
    usage_feed: Mutex<Option<Stopper>>,
    /// UnifyTerm draws charts (0.16): they are offered, and their points kept.
    charted: bool,
    /// UnifyTerm draws a chart below a table (0.23): the containers view has the CPU of the
    /// container at the cursor below its rows.
    chart_below: bool,
    charts: Mutex<Charts>,
}

impl Plugin {
    fn greeted(hello: &Hello, peer: Peer) -> Self {
        let docker = Program::from_setting(hello.settings.get("docker"), "docker", "docker")
            .map(|program| Docker { program })
            .map_err(|error| format!("{error:#}"));
        let projects_at = hello.data_dir.as_ref().map(|dir| dir.join("projects.json"));
        let projects: Vec<String> = projects_at
            .as_deref()
            .map(ut_plugin_kit::state::load)
            .unwrap_or_default();
        Self {
            peer,
            words: Words::of(hello.chinese()),
            docker,
            state: Mutex::new(State {
                cores: 1,
                ..State::default()
            }),
            refresh: hello.number("refresh_seconds", REFRESH_DEFAULT, 2, 600),
            projects,
            projects_at,
            streams: Mutex::new(HashMap::new()),
            streams_made: AtomicU64::new(0),
            action_within: hello.action_within(),
            wake: Mutex::new(None),
            watching: AtomicBool::new(false),
            usage_feed: Mutex::new(None),
            charted: hello.host_at_least(0, 16),
            chart_below: hello.host_at_least(0, 23),
            charts: Mutex::new(Charts::default()),
        }
    }

    fn charts(&self) -> MutexGuard<'_, Charts> {
        self.charts.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn docker(&self) -> Result<&Docker> {
        self.docker.as_ref().map_err(|why| anyhow::anyhow!("{why}"))
    }

    pub fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn manifest_of(&self) -> Value {
        let words = self.words;
        let mut filters: Vec<String> = words.filters.iter().map(|&word| word.to_owned()).collect();
        filters.extend(self.projects.iter().cloned());
        let mut manifest = json!({
            "protocol": rpc::PROTOCOL,
            "name": "docker",
            "title": words.title,
            "version": env!("CARGO_PKG_VERSION"),
            "icon": "D",
            "accent": "blue",
            "views": [
                {"id": CONTAINERS, "kind": "table", "title": words.containers, "filters": filters,
                 "details": true, "refresh": self.refresh, "place": "side", "keys": ["ctrl-alt-d"],
                 "columns": [
                     {"id": "name", "title": words.name, "kind": "text", "grow": true},
                     {"id": "image", "title": words.image, "kind": "text"},
                     {"id": "state", "title": words.state, "kind": "tag"},
                     {"id": "cpu", "title": words.cpu, "kind": "share"},
                     {"id": "memory", "title": words.memory, "kind": "bytes"},
                     {"id": "ports", "title": words.ports, "kind": "text"},
                     {"id": "started", "title": words.started, "kind": "time"}
                 ]},
                // One container's (UnifyTerm 0.17): opened from its row only, not listed. Older
                // versions list it, and open it with no container: see `open_log`.
                {"id": LOGS, "kind": "log", "title": words.logs, "filters": words.streams,
                 "opened": "from-item"}
            ],
            "actions": [
                {"id": "logs", "title": words.open_logs, "key": "l", "on": "item", "views": [CONTAINERS]},
                {"id": "exec", "title": words.exec, "key": "e", "on": "item", "views": [CONTAINERS]},
                {"id": "restart", "title": words.restart, "key": "r", "on": "item", "views": [CONTAINERS],
                 "many": true, "confirm": words.restart_confirm},
                {"id": "stop", "title": words.stop, "key": "x", "on": "item", "views": [CONTAINERS],
                 "many": true, "confirm": words.stop_confirm},
                {"id": "start", "title": words.start, "key": "u", "on": "item", "views": [CONTAINERS],
                 "many": true, "confirm": words.start_confirm},
                {"id": "refresh", "title": words.refresh, "key": "R", "on": "view", "views": [CONTAINERS]}
            ],
            "tools": tools::offered(),
        });
        if self.chart_below {
            // A table, the row chosen beside it, and a chart below following the row (0.23);
            // `kind: table` stays for an older UnifyTerm. The side column draws the rows only.
            manifest["views"][0]["components"] = json!([{"type": "table"}, {"type": "detail"},
                                                         {"type": "chart", "follows": "row"}]);
            manifest["views"][0]["chart"] = charts::row_chart(words);
        }
        if self.charted {
            if let Some(views) = manifest["views"].as_array_mut() {
                views.extend(charts::views(words));
            }
            if let Some(actions) = manifest["actions"].as_array_mut() {
                actions.extend([
                    json!({"id": "cpu_chart", "title": words.cpu_curve, "key": "c", "on": "item",
                           "views": [CONTAINERS]}),
                    json!({"id": "memory_chart", "title": words.memory_curve, "key": "m",
                           "on": "item", "views": [CONTAINERS]}),
                ]);
            }
        }
        manifest
    }

    /// The state word of a container, its tag color, and its row's tone.
    fn state_of(
        &self,
        container: &Container,
    ) -> (String, Option<&'static str>, Option<&'static str>) {
        let words = self.words;
        match (container.state.as_str(), container.health.as_deref()) {
            ("running", Some("unhealthy")) => (words.unhealthy.into(), Some("red"), Some("red")),
            ("running", Some("starting")) => (words.starting.into(), Some("yellow"), None),
            ("running", _) => (words.running.into(), Some("green"), None),
            ("restarting", _) => (words.restarting.into(), Some("yellow"), Some("yellow")),
            ("paused", _) => (words.paused.into(), None, Some("faint")),
            ("exited", _) => (
                format!("{} ({})", words.exited, container.exit_code),
                None,
                Some("faint"),
            ),
            ("dead", _) => (words.dead.into(), Some("red"), Some("red")),
            ("created", _) => (words.created.into(), None, Some("faint")),
            (other, _) => (other.to_owned(), None, Some("faint")),
        }
    }

    /// What is kept, read now when nothing is, or when it is older than a round and no round
    /// comes by itself (a run for tools has none: what it read once would stay as it was).
    pub fn fresh(&self) -> Result<()> {
        let read_at = self.state().read_at;
        let fresh = read_at
            .is_some_and(|at| self.watching.load(Ordering::Relaxed) || at.elapsed() < READ_EVERY);
        if fresh {
            return Ok(());
        }
        self.read_now(ASKED_WITHIN)
    }

    /// Reads the containers (and, the first time, the daemon) into what is kept.
    fn read_now(&self, within: Duration) -> Result<()> {
        let docker = self.docker()?.clone();
        let until = Instant::now() + within;
        let about = if self.state().version.is_none() {
            Some(docker.about(within))
        } else {
            None
        };
        let left = until.saturating_duration_since(Instant::now());
        let read = match about {
            Some(Err(error)) => Err(error),
            Some(Ok(about)) => docker.containers(left).map(|found| (Some(about), found)),
            None => docker.containers(left).map(|found| (None, found)),
        };
        let mut state = self.state();
        match read {
            Ok((about, found)) => {
                if let Some((version, cores)) = about {
                    state.version = Some(version);
                    state.cores = cores;
                }
                let renamed = self.charted && {
                    let mut charts = self.charts();
                    charts.notice(&state.containers, &found, now_millis(), self.words);
                    charts.name(&found)
                };
                keep_usage_of(&mut state.usage, &found);
                state.containers = found;
                state.failed = None;
                state.read_at = Some(Instant::now());
                drop(state);
                if renamed {
                    self.peer.changed(charts::CPU, None);
                    self.peer.changed(charts::MEMORY, None);
                    // The containers view (its chart below the rows too, 0.23) is told by the
                    // round or the refresh that read them.
                }
                Ok(())
            }
            Err(error) => {
                state.failed = Some(format!("{error:#}"));
                state.read_at = Some(Instant::now());
                Err(error)
            }
        }
    }

    fn rows(&self, params: &Value) -> Result<Value> {
        self.fresh().ok();
        let filter = params.get("filter").and_then(Value::as_str);
        let query = params
            .get("query")
            .and_then(Value::as_str)
            .map(|query| query.trim().to_lowercase())
            .filter(|query| !query.is_empty());
        let state = self.state();
        if let (Some(failed), true) = (&state.failed, state.containers.is_empty()) {
            bail!("{}: {failed}", self.words.cannot_reach);
        }
        let words = self.words;
        let cores = f64::from(state.cores.max(1));
        let rows: Vec<Value> = state
            .containers
            .iter()
            .filter(|container| match filter {
                None => container.running(),
                Some(name) if name == words.filters[0] => container.running(),
                Some(name) if name == words.filters[1] => true,
                Some(name) if name == words.filters[2] => !container.running(),
                Some(project) => container.project.as_deref() == Some(project),
            })
            .filter(|container| {
                query.as_ref().is_none_or(|query| {
                    container.name.to_lowercase().contains(query)
                        || container.image.to_lowercase().contains(query)
                })
            })
            .map(|container| {
                let (word, color, tone) = self.state_of(container);
                let usage = state
                    .usage
                    .get(container.short_id())
                    .filter(|_| container.running());
                let mut cells = json!({
                    "name": one_line(&container.name),
                    "image": one_line(&container.image),
                    "state": match color {
                        Some(color) => json!({"text": word, "color": color}),
                        None => json!(word),
                    },
                    "ports": one_line(&container.ports.join(", ")),
                });
                if let Some(usage) = usage {
                    cells["cpu"] = json!(share(usage.cpu_percent, cores));
                    cells["memory"] = json!(usage.memory);
                }
                if container.started > 0 {
                    cells["started"] = json!(container.started);
                }
                let mut row = json!({"id": container.id, "cells": cells});
                if let Some(tone) = tone {
                    row["tone"] = json!(tone);
                }
                row
            })
            .collect();
        Ok(json!({"rows": rows}))
    }

    pub fn container(&self, id: &str) -> Result<Container> {
        self.fresh().ok();
        self.state()
            .containers
            .iter()
            // By its id, its short id (12 or more of its first characters, as the tools give
            // it), or its name.
            .find(|container| {
                container.id == id
                    || container.name == id
                    || (id.len() >= 12 && container.id.starts_with(id))
            })
            .cloned()
            .with_context(|| format!("{}: {id}", self.words.no_container))
    }

    fn row(&self, params: &Value) -> Result<Value> {
        let words = self.words;
        let container = self.container(rpc::text(params, "id")?)?;
        let usage = self.state().usage.get(container.short_id()).copied();
        let (word, _, _) = self.state_of(&container);
        let mut fields = vec![
            (words.id, container.short_id().to_owned()),
            (words.image, container.image.clone()),
            (words.command, container.command.clone()),
            (words.status, word),
            (words.ports, container.ports.join(", ")),
            (words.mounts, container.mounts.join(", ")),
            (words.networks, container.networks.join(", ")),
            (words.restart_policy, container.restart.clone()),
        ];
        if let Some(health) = &container.health {
            fields.push((words.health, health.clone()));
        }
        if let (Some(usage), true) = (usage, container.running()) {
            fields.push((words.cpu_cores, format!("{:.1}%", usage.cpu_percent)));
        }
        Ok(json!({
            "title": container.name,
            "fields": fields.into_iter()
                .filter(|(_, value)| !value.is_empty())
                .map(|(label, value)| json!({"label": label, "value": one_line(&value)}))
                .collect::<Vec<_>>(),
            // Only the names: the values are often passwords and keys, and the details show in
            // screenshots.
            "text": format!("{}:\n{}", words.env_names, container.env_names.join(", ")),
        }))
    }

    fn action(&self, params: &Value) -> Result<Value> {
        let words = self.words;
        match rpc::text(params, "action")? {
            "refresh" => {
                self.wake();
                Ok(json!({"note": words.refreshing}))
            }
            "logs" => {
                let container = self.container(rpc::text(params, "item")?)?;
                Ok(json!({"open": {"view": LOGS, "item": container.id}}))
            }
            chart @ ("cpu_chart" | "memory_chart") if self.charted => {
                let container = self.container(rpc::text(params, "item")?)?;
                let view = if chart == "cpu_chart" {
                    charts::CPU
                } else {
                    charts::MEMORY
                };
                Ok(json!({"open": {"view": view, "item": container.id}}))
            }
            "exec" => {
                let container = self.container(rpc::text(params, "item")?)?;
                if !container.running() {
                    bail!("{}: {}", container.name, words.not_running);
                }
                Ok(json!({"tab": {"title": container.name,
                                  "command": self.docker()?.shell_command(&container.id)}}))
            }
            verb @ ("restart" | "stop" | "start") => self.act(verb, params),
            other => bail!("no action {other:?}"),
        }
    }

    /// Restarts, stops or starts every container marked (or the one at the cursor), each at once.
    fn act(&self, verb: &str, params: &Value) -> Result<Value> {
        let mut ids: Vec<String> = params
            .get("items")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect();
        if ids.is_empty() {
            ids.push(rpc::text(params, "item")?.to_owned());
        }
        let containers: Vec<Container> = ids
            .iter()
            .map(|id| self.container(id))
            .collect::<Result<_>>()?;
        let docker = self.docker()?.clone();
        let within = self.action_within;
        let jobs: Vec<_> = containers
            .into_iter()
            .map(|container| {
                let docker = docker.clone();
                let verb = verb.to_owned();
                std::thread::spawn(move || {
                    let done = docker.act(&verb, &container.id, within);
                    (container.name, done)
                })
            })
            .collect();
        let mut failed = Vec::new();
        let mut count = 0;
        for job in jobs {
            count += 1;
            if let Ok((name, Err(error))) = job.join() {
                failed.push(format!("{name}: {error:#}"));
            }
        }
        self.wake();
        self.peer.changed(CONTAINERS, None);
        if failed.is_empty() {
            Ok(json!({"note": format!("{} ({count})", self.words.done)}))
        } else {
            bail!(
                "{} {}: {}",
                failed.len(),
                self.words.failed_some,
                failed.join("; ")
            )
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

    /// `log/open`: follows a container's output; its lines are told as `log/lines`, its end as
    /// `log/ended`. None named, the newest started running one: UnifyTerm 0.16 and earlier list the
    /// view and open it so (0.17 opens it only from a container's row).
    fn open_log(self: &Arc<Self>, params: &Value) -> Result<Value> {
        let words = self.words;
        let container = if let Some(id) = params
            .get("item")
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty())
        {
            self.container(id)?
        } else {
            self.fresh().ok();
            self.state()
                .containers
                .iter()
                .filter(|container| container.running())
                .max_by_key(|container| container.started)
                .cloned()
                .context(words.nothing_running)?
        };
        let only = match params.get("filter").and_then(Value::as_str) {
            Some(name) if name == words.streams[1] => Some(false),
            Some(name) if name == words.streams[2] => Some(true),
            _ => None,
        };
        let since = params.get("since").and_then(Value::as_i64);
        let following = self.docker()?.follow_logs(&container.id, since)?;
        let stream = format!("log-{}", self.streams_made.fetch_add(1, Ordering::Relaxed));
        self.streams
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(
                stream.clone(),
                Stream {
                    stopper: following.stopper(),
                },
            );
        let plugin = Arc::clone(self);
        let name = container.name.clone();
        let told = stream.clone();
        std::thread::spawn(move || plugin.tell_lines(&told, &following, &name, only, since));
        Ok(json!({"stream": stream, "title": container.name, "sources": []}))
    }

    /// Tells a followed log's lines as they come, gathered a moment at a time, then its end.
    fn tell_lines(
        &self,
        stream: &str,
        following: &Following,
        source: &str,
        only: Option<bool>,
        since: Option<i64>,
    ) {
        let mut gathered: Vec<Value> = Vec::new();
        let mut last = 0_i64;
        loop {
            let got = following.lines.recv_timeout(GATHER);
            let quiet = matches!(got, Err(RecvTimeoutError::Timeout));
            let ended = match got {
                Ok(Printed::Out(line)) => {
                    Self::gather(&mut gathered, &mut last, &line, false, only, since, source);
                    None
                }
                Ok(Printed::Err(line)) => {
                    Self::gather(&mut gathered, &mut last, &line, true, only, since, source);
                    None
                }
                Ok(Printed::Ended(code)) => Some(code),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => Some(None),
            };
            if !gathered.is_empty() && (ended.is_some() || gathered.len() >= LINES_MOST || quiet) {
                // Output and errors come on two pipes, each read on its own: a batch is put back
                // in the order docker stamped its lines (the same time keeps the order read).
                gathered.sort_by_key(|line| line["time"].as_i64().unwrap_or(0));
                for chunk in gathered.chunks(LINES_MOST) {
                    self.peer
                        .notify("log/lines", &json!({"stream": stream, "lines": chunk}));
                }
                gathered.clear();
            }
            if let Some(code) = ended {
                // Closed by UnifyTerm: it asked for the end, and is told nothing more.
                let open = self
                    .streams
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .remove(stream)
                    .is_some();
                if open {
                    let why = match code {
                        Some(code) => format!("{} ({code})", self.words.log_ended),
                        None => self.words.log_ended.to_owned(),
                    };
                    self.peer
                        .notify("log/ended", &json!({"stream": stream, "why": why}));
                }
                return;
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn gather(
        gathered: &mut Vec<Value>,
        last: &mut i64,
        line: &str,
        error_stream: bool,
        only: Option<bool>,
        since: Option<i64>,
        source: &str,
    ) {
        if only.is_some_and(|errors| errors != error_stream) {
            return;
        }
        let (time, text) = engine::log_line(line);
        // docker's `--since` takes the moment itself too: the line already shown is not again.
        if let (Some(time), Some(since)) = (time, since)
            && time <= since
        {
            return;
        }
        let time = time.unwrap_or(*last);
        *last = time;
        let mut told = json!({"time": time, "text": text, "source": source});
        if let Some(level) = engine::level_of(text) {
            told["level"] = json!(level);
        }
        gathered.push(told);
    }

    /// `log/close`: the log is no longer looked at.
    fn close_log(&self, params: &Value) -> Result<Value> {
        let stream = rpc::text(params, "stream")?;
        let closed = self
            .streams
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(stream);
        if let Some(closed) = closed {
            closed.stopper.stop();
        }
        Ok(json!({}))
    }

    /// Reads Docker every [`READ_EVERY`] (or when woken), and keeps `docker stats` running.
    fn watch(self: &Arc<Self>, woken: &Receiver<()>) {
        if self.docker.is_err() {
            if let Err(why) = &self.docker {
                self.peer.status(why, "wrong");
            }
            return;
        }
        self.peer.status(self.words.reading, "waiting");
        // `docker stats` left running, and whether it has ended (to start it again).
        let mut usage_feed: Option<(Stopper, Arc<AtomicBool>)> = None;
        loop {
            let read = self.read_now(Duration::from_secs(20));
            match &read {
                Ok(()) => {
                    self.keep_projects();
                    let state = self.state();
                    let running = state.containers.iter().filter(|c| c.running()).count();
                    let text = format!(
                        "Docker {} · {} {} · {} {}",
                        state.version.as_deref().unwrap_or("?"),
                        state.containers.len(),
                        self.words.containers_count,
                        running,
                        self.words.running_count
                    );
                    drop(state);
                    self.peer.status(&text, "fine");
                    let ended = usage_feed
                        .as_ref()
                        .is_none_or(|(_, ended)| ended.load(Ordering::Relaxed));
                    if ended && let Ok(docker) = self.docker() {
                        if let Some((old, _)) = usage_feed.take() {
                            old.stop();
                        }
                        if let Ok(following) = docker.stats() {
                            let gone = Arc::new(AtomicBool::new(false));
                            usage_feed = Some((following.stopper(), Arc::clone(&gone)));
                            *self
                                .usage_feed
                                .lock()
                                .unwrap_or_else(PoisonError::into_inner) =
                                Some(following.stopper());
                            let plugin = Arc::clone(self);
                            std::thread::spawn(move || plugin.take_usage(&following, &gone));
                        }
                    }
                }
                Err(error) => {
                    self.peer
                        .status(&format!("{}: {error:#}", self.words.cannot_reach), "wrong");
                }
            }
            self.peer.changed(CONTAINERS, None);
            if self.charted {
                self.charts().forget_old(now_millis());
            }
            match woken.recv_timeout(READ_EVERY) {
                Ok(()) | Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
            while woken.try_recv().is_ok() {}
        }
    }

    /// Keeps each running container's CPU and memory as `docker stats` says them.
    fn take_usage(&self, following: &Following, ended: &AtomicBool) {
        loop {
            match following.lines.recv() {
                Ok(Printed::Out(line)) => {
                    if let Some((id, usage)) = engine::usage_line(&line) {
                        // Its container as last read, to name a new series at once.
                        let (cores, known) = {
                            let mut state = self.state();
                            state.usage.insert(id.clone(), usage);
                            let known: Vec<Container> = state
                                .containers
                                .iter()
                                .filter(|container| container.short_id() == id)
                                .cloned()
                                .collect();
                            (f64::from(state.cores.max(1)), known)
                        };
                        if self.charted {
                            // Recorded and told at once: a chart read between the two would be
                            // told again what its read gave.
                            let (new, told) = {
                                let mut charts = self.charts();
                                let new = charts.record(
                                    &id,
                                    now_millis(),
                                    share(usage.cpu_percent, cores),
                                    usage.memory,
                                );
                                if new {
                                    charts.name(&known);
                                }
                                (new, charts.take_pending())
                            };
                            for points in told {
                                self.peer.notify("chart/points", &points);
                            }
                            if new {
                                self.peer.changed(charts::CPU, None);
                                self.peer.changed(charts::MEMORY, None);
                            }
                        }
                    }
                }
                Ok(Printed::Err(_)) => {}
                Ok(Printed::Ended(_)) | Err(_) => {
                    ended.store(true, Ordering::Relaxed);
                    return;
                }
            }
        }
    }

    /// The Compose projects seen, kept for the next manifest.
    fn keep_projects(&self) {
        let seen: BTreeSet<String> = self
            .state()
            .containers
            .iter()
            .filter_map(|container| container.project.clone())
            .map(|project| one_line(&project))
            .collect();
        let seen: Vec<String> = seen.into_iter().collect();
        if let Some(path) = &self.projects_at
            && seen != self.projects
            && let Err(error) = ut_plugin_kit::state::save(path, &seen)
        {
            eprintln!("docker: keeping the projects: {error:#}");
        }
    }
}

impl Plugin {
    /// `series/list`: a chart's series, of every container or of the one named (the containers
    /// view's chart, 0.23: the container at the cursor).
    fn series(&self, params: &Value) -> Result<Value> {
        let view = rpc::text(params, "view")?;
        let below = self.chart_below && view == CONTAINERS;
        if !below && (!self.charted || (view != charts::CPU && view != charts::MEMORY)) {
            bail!("no chart {view:?}");
        }
        let item = params
            .get("item")
            .and_then(Value::as_str)
            .filter(|item| !item.is_empty());
        let from = params.get("from").and_then(Value::as_i64);
        let to = params.get("to").and_then(Value::as_i64);
        if below {
            // Its name as the list has it: a container never seen running has no series yet.
            let name = item.and_then(|item| {
                self.state()
                    .containers
                    .iter()
                    .find(|container| container.id == item || container.short_id() == item)
                    .map(|container| container.name.clone())
            });
            return Ok(self
                .charts()
                .row_series(view, item, name.as_deref(), from, to));
        }
        Ok(self.charts().series(view, item, from, to))
    }
}

/// Milliseconds since 1970, as charts give time.
fn now_millis() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| {
            i64::try_from(since.as_millis()).unwrap_or(i64::MAX)
        })
}

/// A container's CPU as a share of the engine's: `docker stats` gives a percentage of one core.
fn share(cpu_percent: f64, cores: f64) -> f64 {
    (cpu_percent / 100.0 / cores).clamp(0.0, 1.0)
}

/// Lets go of the usage of containers no longer there (a machine that makes and removes
/// containers all day would keep them all).
fn keep_usage_of(usage: &mut HashMap<String, Usage>, present: &[Container]) {
    let ids: std::collections::HashSet<&str> = present.iter().map(Container::short_id).collect();
    usage.retain(|id, _| ids.contains(id.as_str()));
}
/// The plugin as the protocol's loop holds it: what it answers needs the plugin shared (a log's
/// thread outlives the request that opened it).
struct Shared(Arc<Plugin>);

impl rpc::Plugin for Shared {
    fn manifest(&self) -> Value {
        self.0.manifest_of()
    }

    fn answer(&self, method: &str, params: &Value) -> std::result::Result<Value, Refusal> {
        let plugin = &self.0;
        match method {
            "rows/list" => Ok(plugin.rows(params)?),
            "row/get" => Ok(plugin.row(params)?),
            "action/run" => Ok(plugin.action(params)?),
            "log/open" => Ok(plugin.open_log(params)?),
            "log/close" => Ok(plugin.close_log(params)?),
            "series/list" => Ok(plugin.series(params)?),
            "tool/call" => Ok(tools::call(plugin, params)),
            other => Err(Refusal::no_method(other)),
        }
    }

    fn start(self: Arc<Self>) {
        let (wake, woken) = std::sync::mpsc::channel();
        *self.0.wake.lock().unwrap_or_else(PoisonError::into_inner) = Some(wake);
        self.0.watching.store(true, Ordering::Relaxed);
        let plugin = Arc::clone(&self.0);
        std::thread::spawn(move || plugin.watch(&woken));
    }

    /// `docker stats` and every log followed are ended: a process's end does not end them, and
    /// `docker stats` with no container running writes nothing, so it would never learn.
    fn stop(&self) {
        if let Some(feed) = self
            .0
            .usage_feed
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
        {
            feed.stop();
        }
        for (_, stream) in self
            .0
            .streams
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .drain()
        {
            stream.stopper.stop();
        }
    }
}

fn main() {
    rpc::serve("docker", |hello, peer| {
        Shared(Arc::new(Plugin::greeted(hello, peer)))
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_usage_of_containers_gone_is_let_go() {
        let container = |id: &str| Container {
            id: id.to_owned(),
            ..Container::default()
        };
        let mut usage = HashMap::new();
        usage.insert("aaaaaaaaaaaa".to_owned(), Usage::default());
        usage.insert("bbbbbbbbbbbb".to_owned(), Usage::default());
        keep_usage_of(&mut usage, &[container(&"a".repeat(64))]);
        let left: Vec<&String> = usage.keys().collect();
        assert_eq!(left, ["aaaaaaaaaaaa"]);
    }
}
