//! UnifyTerm's Docker plugin: the containers as a table (state, CPU, memory, ports, when they
//! started) with each one's details beside it, a container's output as a log that keeps coming,
//! a shell in a container in a tab of its own, and restart, stop and start of the containers
//! marked (each asked first). It needs UnifyTerm 0.15 (tables, logs, tabs); with UnifyTerm 0.16
//! the containers' CPU and memory are charts too; with UnifyTerm 0.25 each Compose project is a row
//! with its containers under it, under a line of the containers' numbers; with UnifyTerm 0.26 a
//! timeline draws each container's last hour, from the engine's events.
//!
//! It does all its work through the docker command, in its own context. The containers are read
//! every few seconds in the background; their CPU and memory come from `docker stats` left
//! running, so a table read never waits for a sample.

mod charts;
mod engine;
mod timeline;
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
use ut_plugin_kit::rules;
use ut_plugin_kit::text::one_line;

use crate::charts::Charts;
use crate::engine::{Container, Docker, Usage};
use crate::timeline::Timeline;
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
    /// The hello: what UnifyTerm draws is asked of its version.
    hello: Hello,
    charts: Mutex<Charts>,
    /// The containers' states of the last hour (0.26), from the engine's events.
    timeline: Mutex<Timeline>,
    /// What ends `docker events`, left running by the rounds (0.26).
    events_feed: Mutex<Option<Stopper>>,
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
            hello: hello.clone(),
            charts: Mutex::new(Charts::default()),
            timeline: Mutex::new(Timeline::default()),
            events_feed: Mutex::new(None),
        }
    }

    /// UnifyTerm draws charts (0.16): they are offered, and their points kept.
    fn charted(&self) -> bool {
        self.hello.host_at_least(0, 16)
    }

    /// UnifyTerm draws a chart below a table (0.23): the containers view has the CPU of the
    /// container at the cursor below its rows.
    fn chart_below(&self) -> bool {
        self.hello.host_at_least(0, 23)
    }

    /// UnifyTerm draws a tree and a line of numbers (0.25): each Compose project is a row, its
    /// containers under it, and the containers' numbers are above the table.
    fn grouped(&self) -> bool {
        self.hello.host_at_least(0, 25)
    }

    /// UnifyTerm colors numbers by rules, draws a line in a cell and the logs' volume (0.26):
    /// only then, so that an older UnifyTerm is given what it was given before, byte for byte.
    fn ruled(&self) -> bool {
        self.hello.host_at_least(0, 26)
    }

    fn charts(&self) -> MutexGuard<'_, Charts> {
        self.charts.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Taken after [`Self::state`] where both are held.
    fn timeline(&self) -> MutexGuard<'_, Timeline> {
        self.timeline.lock().unwrap_or_else(PoisonError::into_inner)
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
        if self.chart_below() {
            // A table, the row chosen beside it, and a chart below following the row (0.23);
            // `kind: table` stays for an older UnifyTerm. The side column draws the rows only.
            // The containers under their Compose projects, under the containers' numbers (0.25
            // only: an older UnifyTerm would draw the projects' rows as containers, and would not
            // draw the view as its components say).
            let mut components = vec![
                json!({"type": "table"}),
                json!({"type": "detail"}),
                json!({"type": "chart", "follows": "row"}),
            ];
            if self.grouped() {
                components[0]["tree"] = json!(true);
                components.insert(0, json!({"type": "stats"}));
            }
            manifest["views"][0]["components"] = json!(components);
            manifest["views"][0]["chart"] = charts::row_chart(words);
        }
        if self.charted() {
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
        if self.ruled() {
            rule_manifest(&mut manifest, words, self.timeline_view());
        }
        manifest
    }

    /// The timeline's view (0.26): every container first (one that ended is what a timeline is
    /// looked at for), then the running ones, the stopped ones, each Compose project's.
    fn timeline_view(&self) -> Value {
        let words = self.words;
        let mut filters: Vec<String> = [words.filters[1], words.filters[0], words.filters[2]]
            .map(str::to_owned)
            .into();
        filters.extend(self.projects.iter().cloned());
        json!({"id": timeline::VIEW, "kind": "timeline", "title": words.timeline,
               "filters": filters, "refresh": self.refresh,
               "components": [{"type": "timeline", "states": timeline::RULE}]})
    }

    /// `spans/list` (0.26): each container's states of the last hour, of those the filter keeps.
    fn spans(&self, params: &Value) -> Result<Value> {
        let view = rpc::text(params, "view")?;
        if !self.ruled() || view != timeline::VIEW {
            bail!("no timeline {view:?}");
        }
        self.fresh().ok();
        let state = self.state();
        if let (Some(failed), true) = (&state.failed, state.containers.is_empty()) {
            bail!("{}: {failed}", self.words.cannot_reach);
        }
        let words = self.words;
        let filter = params.get("filter").and_then(Value::as_str);
        let keep = |running: bool, project: Option<&str>| match filter {
            None => true,
            Some(name) if name == words.filters[1] => true,
            Some(name) if name == words.filters[0] => running,
            Some(name) if name == words.filters[2] => !running,
            Some(name) => project == Some(name),
        };
        let rows =
            self.timeline()
                .rows(&state.containers, now_millis(), words, keep, project_row_id);
        Ok(json!({ "rows": rows }))
    }

    /// Takes the engine's events into the timeline as they come, and tells the timeline's view
    /// when a row changed: after a quiet moment, or each second while they keep coming.
    fn take_events(&self, following: &Following, ended: &AtomicBool) {
        let mut changed = false;
        let mut told = Instant::now();
        loop {
            let got = following.lines.recv_timeout(GATHER);
            let over = matches!(
                got,
                Ok(Printed::Ended(_)) | Err(RecvTimeoutError::Disconnected)
            );
            let quiet = matches!(got, Err(RecvTimeoutError::Timeout));
            if let Ok(Printed::Out(line)) = &got
                && let Some(event) = timeline::event(line)
            {
                changed |= self.timeline().take(&event);
            }
            if changed && (quiet || over || told.elapsed() >= Duration::from_secs(1)) {
                changed = false;
                told = Instant::now();
                self.peer.changed(timeline::VIEW, None);
            }
            if over {
                ended.store(true, Ordering::Relaxed);
                return;
            }
        }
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
                let renamed = self.charted() && {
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
        let keeps = |container: &Container, filter: Option<&str>| match filter {
            None => container.running(),
            Some(name) if name == words.filters[0] => container.running(),
            Some(name) if name == words.filters[1] => true,
            Some(name) if name == words.filters[2] => !container.running(),
            Some(project) => container.project.as_deref() == Some(project),
        };
        // Its project's name too: a search for the project finds its containers.
        let found = |container: &Container| {
            query.as_ref().is_none_or(|query| {
                container.name.to_lowercase().contains(query)
                    || container.image.to_lowercase().contains(query)
                    || (self.grouped()
                        && container
                            .project
                            .as_ref()
                            .is_some_and(|project| project.to_lowercase().contains(query)))
            })
        };
        let shown = state
            .containers
            .iter()
            .filter(|container| keeps(container, filter) && found(container));
        // How many containers each filter (a Compose project's too) keeps of those the query
        // finds (UnifyTerm 0.32 shows them beside the filters); the projects' rows are not
        // counted.
        let counts: serde_json::Map<String, Value> = words
            .filters
            .iter()
            .copied()
            .chain(self.projects.iter().map(String::as_str))
            .map(|name| {
                let kept = state
                    .containers
                    .iter()
                    .filter(|container| keeps(container, Some(name)) && found(container))
                    .count();
                (name.to_owned(), json!(kept))
            })
            .collect();
        let mut rows = Vec::new();
        let mut projects: Vec<&str> = Vec::new();
        for container in shown {
            let mut row = self.container_row(container, &state);
            if let (true, Some(project)) = (self.grouped(), container.project.as_deref()) {
                // Its project's row before the first of its containers shown (each container
                // found comes with the row above it, as UnifyTerm 0.25 asks of a search).
                if !projects.contains(&project) {
                    projects.push(project);
                    rows.push(self.project_row(project, &state));
                }
                row["parent"] = json!(project_row_id(project));
            }
            rows.push(row);
        }
        Ok(json!({"rows": rows, "counts": counts}))
    }

    /// A container's row.
    fn container_row(&self, container: &Container, state: &State) -> Value {
        let (word, color, tone) = self.state_of(container);
        let mut cells = json!({
            "name": one_line(&container.name),
            "image": one_line(&container.image),
            "state": match color {
                Some(color) => json!({"text": word, "color": color}),
                None => json!(word),
            },
            "ports": one_line(&container.ports.join(", ")),
        });
        if let Some(usage) = usage_of(state, container) {
            cells["cpu"] = json!(share(usage.cpu_percent, cores_of(state)));
            cells["memory"] = json!(usage.memory);
            // Beside its CPU only: a stopped container has none.
            if self.ruled() {
                cells["trend"] = self.charts().trend(container.short_id(), now_millis());
            }
        }
        if container.started > 0 {
            cells["started"] = json!(container.started);
        }
        let mut row = json!({"id": container.id, "cells": cells});
        if let Some(tone) = tone {
            row["tone"] = json!(tone);
        }
        row
    }

    /// A Compose project's row (0.25): how many of its containers run (of all of them, whatever
    /// the filter), red when one is unhealthy or dead, and their CPU and memory added up.
    fn project_row(&self, project: &str, state: &State) -> Value {
        let members = members_of(&state.containers, project);
        let running = members.iter().filter(|member| member.running()).count();
        let troubled = members
            .iter()
            .any(|member| self.state_of(member).1 == Some("red"));
        let color = if troubled {
            Some("red")
        } else if running == members.len() {
            Some("green")
        } else if running > 0 {
            Some("yellow")
        } else {
            None
        };
        let word = format!("{running}/{} {}", members.len(), self.words.running);
        let mut cells = json!({
            "name": one_line(project),
            "state": match color {
                Some(color) => json!({"text": word, "color": color}),
                None => json!(word),
            },
        });
        let usages: Vec<&Usage> = members
            .iter()
            .filter_map(|member| usage_of(state, member))
            .collect();
        if !usages.is_empty() {
            let cpu = usages
                .iter()
                .fold(0.0, |sum, usage| sum + usage.cpu_percent);
            cells["cpu"] = json!(share(cpu, cores_of(state)));
            cells["memory"] = json!(usages.iter().map(|usage| usage.memory).sum::<u64>());
        }
        let mut row = json!({"id": project_row_id(project), "cells": cells});
        if running == 0 {
            row["tone"] = json!("faint");
        }
        row
    }

    /// `stats/get` (0.25): the containers' numbers, of the Compose project filtered on, else of
    /// every container: how many run, how many do not, their CPU and memory added up.
    fn stats(&self, params: &Value) -> Result<Value> {
        let view = rpc::text(params, "view")?;
        if !self.grouped() || view != CONTAINERS {
            bail!("no stats {view:?}");
        }
        self.fresh().ok();
        let state = self.state();
        if let (Some(failed), true) = (&state.failed, state.containers.is_empty()) {
            bail!("{}: {failed}", self.words.cannot_reach);
        }
        let project = params
            .get("filter")
            .and_then(Value::as_str)
            .filter(|filter| !self.words.filters.contains(filter));
        Ok(stats_of(&state, project, self.words, self.ruled()))
    }

    pub fn container(&self, id: &str) -> Result<Container> {
        if let Some(project) = id.strip_prefix(PROJECT_ROW) {
            if self
                .project_members(id)
                .is_some_and(|members| !members.is_empty())
            {
                bail!("{project}: {}", self.words.a_project);
            }
            bail!("{}: {id}", self.words.no_container);
        }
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

    /// The containers of a Compose project's row (0.25), none when it has none now.
    fn project_members(&self, id: &str) -> Option<Vec<Container>> {
        let project = id.strip_prefix(PROJECT_ROW)?;
        self.fresh().ok();
        let state = self.state();
        Some(
            members_of(&state.containers, project)
                .into_iter()
                .cloned()
                .collect(),
        )
    }

    /// A Compose project's details (0.25): how many run, and each of its containers' state.
    fn project_detail(&self, project: &str, members: &[Container]) -> Value {
        let words = self.words;
        let running = members.iter().filter(|member| member.running()).count();
        let lines: Vec<String> = members
            .iter()
            .map(|member| format!("{}  {}", member.name, self.state_of(member).0))
            .collect();
        json!({
            "title": one_line(project),
            "fields": [{"label": words.status,
                        "value": format!("{running}/{} {}", members.len(), words.running)}],
            "text": format!("{}:\n{}", words.containers, lines.join("\n")),
        })
    }

    fn row(&self, params: &Value) -> Result<Value> {
        let words = self.words;
        let id = rpc::text(params, "id")?;
        if let (Some(project), Some(members)) =
            (id.strip_prefix(PROJECT_ROW), self.project_members(id))
            && !members.is_empty()
        {
            return Ok(self.project_detail(project, &members));
        }
        let container = self.container(id)?;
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
                // No rounds to wake in a run that reads when asked (agents, the web page): read now.
                if self.watching.load(Ordering::Relaxed) {
                    self.wake();
                } else {
                    self.read_now(ASKED_WITHIN)?;
                }
                Ok(json!({"note": words.refreshing}))
            }
            // The timeline's (0.26): `l` moves its cursor of time there.
            "logs" | "timeline_logs" => {
                let container = self.container(rpc::text(params, "item")?)?;
                Ok(json!({"open": {"view": LOGS, "item": container.id}}))
            }
            chart @ ("cpu_chart" | "memory_chart") if self.charted() => {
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
        // A Compose project's row: each of its containers; each container once.
        let mut containers: Vec<Container> = Vec::new();
        for id in &ids {
            let found = match self.project_members(id) {
                Some(members) if !members.is_empty() => members,
                _ => vec![self.container(id)?],
            };
            for container in found {
                if !containers.iter().any(|kept| kept.id == container.id) {
                    containers.push(container);
                }
            }
        }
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
        // `docker events` left running (0.26), and whether it has ended.
        let mut events_feed: Option<(Stopper, Arc<AtomicBool>)> = None;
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
                    if self.ruled() {
                        self.keep_events(&mut events_feed);
                    }
                }
                Err(error) => {
                    self.peer
                        .status(&format!("{}: {error:#}", self.words.cannot_reach), "wrong");
                }
            }
            self.peer.changed(CONTAINERS, None);
            if self.charted() {
                self.charts().forget_old(now_millis());
            }
            match woken.recv_timeout(READ_EVERY) {
                Ok(()) | Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
            while woken.try_recv().is_ok() {}
        }
    }

    /// After a read (0.26): the timeline put right by it and let go of what is older than the
    /// hour, and `docker events` started again when it is not running, from the newest event
    /// taken.
    fn keep_events(self: &Arc<Self>, feed: &mut Option<(Stopper, Arc<AtomicBool>)>) {
        let now = now_millis();
        let changed = {
            let state = self.state();
            let mut timeline = self.timeline();
            let changed = timeline.reconcile(&state.containers, now);
            timeline.forget_old(now);
            changed
        };
        if changed {
            self.peer.changed(timeline::VIEW, None);
        }
        let ended = feed
            .as_ref()
            .is_none_or(|(_, ended)| ended.load(Ordering::Relaxed));
        if !ended {
            return;
        }
        if let Some((old, _)) = feed.take() {
            old.stop();
        }
        let since = self.timeline().since();
        let Ok(docker) = self.docker() else { return };
        if let Ok(following) = docker.events(&since) {
            let gone = Arc::new(AtomicBool::new(false));
            *feed = Some((following.stopper(), Arc::clone(&gone)));
            *self
                .events_feed
                .lock()
                .unwrap_or_else(PoisonError::into_inner) = Some(following.stopper());
            let plugin = Arc::clone(self);
            std::thread::spawn(move || plugin.take_events(&following, &gone));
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
                        if self.charted() {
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
    /// The containers of a row, each with its name as the list has it: a Compose project's row
    /// (0.25), each of its own; else the container (its name unknown when not listed).
    fn containers_of_row(&self, item: &str) -> Vec<(String, Option<String>)> {
        let state = self.state();
        if let Some(project) = item.strip_prefix(PROJECT_ROW) {
            return members_of(&state.containers, project)
                .into_iter()
                .map(|member| (member.id.clone(), Some(member.name.clone())))
                .collect();
        }
        let name = state
            .containers
            .iter()
            .find(|container| container.id == item || container.short_id() == item)
            .map(|container| container.name.clone());
        vec![(item.to_owned(), name)]
    }

    /// `series/list`: a chart's series, of every container or of the one named (the containers
    /// view's chart, 0.23: the container at the cursor).
    fn series(&self, params: &Value) -> Result<Value> {
        let view = rpc::text(params, "view")?;
        let below = self.chart_below() && view == CONTAINERS;
        if !below && (!self.charted() || (view != charts::CPU && view != charts::MEMORY)) {
            bail!("no chart {view:?}");
        }
        let item = params
            .get("item")
            .and_then(Value::as_str)
            .filter(|item| !item.is_empty());
        let from = params.get("from").and_then(Value::as_i64);
        let to = params.get("to").and_then(Value::as_i64);
        if below {
            // The row's containers (a Compose project's: each of its own, 0.25), named as the
            // list has them: a container never seen running has no series yet.
            let rows = item.map_or_else(Vec::new, |item| self.containers_of_row(item));

            let rows: Vec<(&str, Option<&str>)> = rows
                .iter()
                .map(|(id, name)| (id.as_str(), name.as_deref()))
                .collect();
            return Ok(self.charts().row_series(view, &rows, from, to));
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

/// The id of a Compose project's row (0.25): no container's id or name has a colon.
const PROJECT_ROW: &str = "compose:";

fn project_row_id(project: &str) -> String {
    format!("{PROJECT_ROW}{project}")
}

/// The containers of a Compose project.
fn members_of<'a>(containers: &'a [Container], project: &str) -> Vec<&'a Container> {
    containers
        .iter()
        .filter(|container| container.project.as_deref() == Some(project))
        .collect()
}

/// A running container's usage, as `docker stats` last said it.
fn usage_of<'a>(state: &'a State, container: &Container) -> Option<&'a Usage> {
    state
        .usage
        .get(container.short_id())
        .filter(|_| container.running())
}

fn cores_of(state: &State) -> f64 {
    f64::from(state.cores.max(1))
}

/// The line of numbers above the containers (0.25), of `project`'s, else of every container.
fn stats_of(state: &State, project: Option<&str>, words: &Words, ruled: bool) -> Value {
    let counted: Vec<&Container> = match project {
        Some(project) => members_of(&state.containers, project),
        None => state.containers.iter().collect(),
    };
    let running = counted
        .iter()
        .filter(|container| container.running())
        .count();
    let usages: Vec<&Usage> = counted
        .iter()
        .filter_map(|container| usage_of(state, container))
        .collect();
    // Not `sum`: added up from nothing, it gives -0.0, which is written so.
    let cpu = usages
        .iter()
        .fold(0.0, |sum, usage| sum + usage.cpu_percent);
    let memory: u64 = usages.iter().map(|usage| usage.memory).sum();
    let mut numbers = json!({"stats": [
        {"label": words.filters[0], "value": running, "kind": "number"},
        {"label": words.filters[2], "value": counted.len() - running, "kind": "number"},
        {"label": words.cpu, "value": share(cpu, cores_of(state)), "kind": "share"},
        {"label": words.memory, "value": memory, "kind": "bytes"},
    ]});
    if ruled {
        // The containers' CPU added up is the machine's share: its rule. UnifyTerm keeps the lines.
        numbers["stats"][2]["rule"] = json!(rules::CPU);
        numbers["stats"][2]["trend"] = json!(true);
        numbers["stats"][3]["trend"] = json!(true);
    }
    numbers
}

/// The manifest for UnifyTerm 0.26: the rules; a container's CPU by the rule of rows, a last
/// minute of it beside, and its CPU charts so, as high as their lines (a full core of 32 was 3 %
/// of a chart up to 1); the logs' volume over them; the timeline of the last hour, where the
/// actions on a container are too (its logs by `v`: `l` moves the cursor of time there).
fn rule_manifest(manifest: &mut Value, words: &Words, timeline_view: Value) {
    manifest["rules"] = rules::of(&[rules::CPU, rules::ROW_CPU]);
    manifest["rules"][timeline::RULE] = timeline::rule(words);
    let columns = &mut manifest["views"][0]["columns"];
    columns[3]["rule"] = json!(rules::ROW_CPU);
    if let Some(columns) = columns.as_array_mut() {
        columns.insert(
            4,
            json!({"id": "trend", "title": words.cpu_trend, "kind": "trend",
                   "rule": rules::ROW_CPU}),
        );
    }
    for view in manifest["views"].as_array_mut().into_iter().flatten() {
        let id = view["id"].as_str().unwrap_or_default();
        if id == LOGS {
            view["components"] = json!([{"type": "log", "volume": true}]);
        } else if [CONTAINERS, charts::CPU].contains(&id) && view.get("chart").is_some() {
            // Each line a container's.
            let y = &mut view["chart"]["y"];
            y["rule"] = json!(rules::ROW_CPU);
            if let Some(y) = y.as_object_mut() {
                y.remove("max");
            }
        }
    }
    if let Some(views) = manifest["views"].as_array_mut() {
        views.push(timeline_view);
    }
    let on_a_container = [
        "exec",
        "restart",
        "stop",
        "start",
        "refresh",
        "cpu_chart",
        "memory_chart",
    ];
    if let Some(actions) = manifest["actions"].as_array_mut() {
        for action in actions.iter_mut() {
            if on_a_container.contains(&action["id"].as_str().unwrap_or_default())
                && let Some(views) = action["views"].as_array_mut()
            {
                views.push(json!(timeline::VIEW));
            }
        }
        actions.push(
            json!({"id": "timeline_logs", "title": words.open_logs, "key": "v",
                            "on": "item", "views": [timeline::VIEW]}),
        );
    }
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
            "stats/get" => Ok(plugin.stats(params)?),
            // UnifyTerm 0.26's: to an older one it is no method, as before.
            "spans/list" if plugin.ruled() => Ok(plugin.spans(params)?),
            "tool/call" => Ok(tools::call(plugin, params)),
            other => Err(Refusal::no_method(other)),
        }
    }

    /// For the web page: nothing followed (`docker stats`, `docker events` and the rounds are the
    /// window's `start`), containers read when asked, `projects.json` written by the window only.
    fn knows_web(&self) -> bool {
        true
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
        if let Some(feed) = self
            .0
            .events_feed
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

    #[test]
    fn the_numbers_of_containers_none_running_are_zero_not_minus_zero() {
        let stopped = Container {
            id: "a".repeat(64),
            state: "exited".into(),
            project: Some("shop".into()),
            ..Container::default()
        };
        let state = State {
            containers: vec![stopped],
            cores: 4,
            ..State::default()
        };
        let words = Words::of(false);
        for project in [None, Some("shop"), Some("gone")] {
            let written = stats_of(&state, project, words, false).to_string();
            assert!(
                written.contains(r#"{"kind":"share","label":"CPU","value":0.0}"#),
                "{project:?}: {written}"
            );
        }
        assert_eq!(
            stats_of(&state, Some("gone"), words, false)["stats"][1]["value"],
            0,
            "a project with none: nothing stopped"
        );
    }
}
