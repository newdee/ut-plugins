//! UnifyTerm's process plugin: the machine's processes as a table (CPU, memory, user, when they
//! started), the busiest first, each one's details beside it, and ending the processes marked
//! (asked first). The table can stand in the side column, where the busiest show. It needs
//! UnifyTerm 0.15 (tables) and nothing else: sysinfo reads Windows, macOS and Linux. With
//! UnifyTerm 0.16 the machine's CPU, memory, network and disks are charts too, and a process's
//! CPU and memory beside the machine's. The status line says the machine's whole.
//!
//! The CPU column is a share of the whole machine (as Windows's Task Manager shows it); the
//! details give it of one core too (as `top`).

mod charts;
mod kinfo;
mod net;
mod sample;
mod tools;
mod words;

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{Context as _, Result, bail};
use chrono::{Local, TimeZone as _};
use serde_json::{Value, json};
use ut_plugin_kit::rpc::{self, Hello, Peer, Refusal};
use ut_plugin_kit::rules;
use ut_plugin_kit::text::one_line;

use crate::charts::Charts;
use crate::net::{Net, Socket};
use crate::sample::{End, Proc, Sample, Sampler};
use crate::words::Words;
use netstat2::TcpState;

pub const VIEW: &str = "processes";
/// The TCP connections, and the processes holding them.
pub const CONNECTIONS: &str = "connections";
/// The sockets listening (TCP) or bound (UDP), and the processes holding them.
pub const LISTENING: &str = "listening";
const REFRESH_DEFAULT: u64 = 2;
/// A process using this share of the whole machine's CPU is busy (its row red, tagged, its CPU
/// red by the rule of rows, 0.26).
const HIGH_CPU: f64 = rules::ROW_CPU_RED;
/// A process using this much memory is busy too (tagged).
const BIG_MEMORY: u64 = 1024 * 1024 * 1024;

pub struct Plugin {
    pub peer: Peer,
    pub words: &'static Words,
    refresh: u64,
    /// The sampler, or why the system cannot be read.
    pub sampler: std::result::Result<Mutex<Sampler>, String>,
    /// The newest sample, and when it was taken.
    pub last: Mutex<Option<(Instant, Sample)>>,
    wake: Mutex<Option<Sender<()>>>,
    /// Samples are taken by themselves (a window's run): the newest is always fresh enough.
    watching: AtomicBool,
    /// UnifyTerm's hello: what it draws goes by its version.
    hello: Hello,
    charts: Mutex<Charts>,
}

impl Plugin {
    fn greeted(hello: &Hello, peer: Peer) -> Self {
        Self {
            peer,
            words: Words::of(hello.chinese()),
            refresh: hello.number("refresh_seconds", REFRESH_DEFAULT, 2, 600),
            sampler: Sampler::new()
                .map(Mutex::new)
                .map_err(|why| format!("{}: {why}", Words::of(hello.chinese()).cannot_read_system)),
            last: Mutex::new(None),
            wake: Mutex::new(None),
            watching: AtomicBool::new(false),
            hello: hello.clone(),

            charts: Mutex::new(Charts::new(Words::of(hello.chinese()))),
        }
    }

    /// UnifyTerm draws charts (0.16): they are offered, and their points kept.
    fn charted(&self) -> bool {
        self.hello.host_at_least(0, 16)
    }

    /// UnifyTerm makes agents' tools of the views (0.22): the connections and the listening are
    /// read by its `procs_read` (never the processes: their details hold command lines).
    fn made_tools(&self) -> bool {
        self.hello.host_at_least(0, 22)
    }

    /// UnifyTerm draws a chart below a table (0.23): the processes view has the machine's CPU,
    /// and the process at the cursor's, below its rows.
    fn chart_below(&self) -> bool {
        self.hello.host_at_least(0, 23)
    }

    /// UnifyTerm draws a line of numbers over a view (0.25): the processes view has the machine's.
    fn stats_drawn(&self) -> bool {
        self.hello.host_at_least(0, 25)
    }

    /// UnifyTerm colors numbers by rules and draws a line in a cell (0.26): the CPU and memory
    /// shares take their rules, the processes a last minute of CPU, the numbers above them their
    /// own lines. Only then: an older UnifyTerm is given what it was given before, byte for byte.
    fn ruled(&self) -> bool {
        self.hello.host_at_least(0, 26)
    }

    fn charts(&self) -> MutexGuard<'_, Charts> {
        self.charts.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn sampler(&self) -> Result<MutexGuard<'_, Sampler>> {
        let sampler = self
            .sampler
            .as_ref()
            .map_err(|why| anyhow::anyhow!("{why}"))?;
        Ok(sampler.lock().unwrap_or_else(PoisonError::into_inner))
    }

    /// The newest sample; one taken now when none is kept.
    /// Where no samples are taken by themselves (a run for tools), one older than `refresh` is
    /// taken again: what was read once would stay as it was.
    pub fn sample(&self) -> Result<Sample> {
        let every = Duration::from_secs(self.refresh);
        let kept = self
            .last
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        if let Some((at, sample)) = &kept
            && (self.watching.load(Ordering::Relaxed) || at.elapsed() < every)
        {
            return Ok(sample.clone());
        }
        // The run's first sample looks twice (the sampler sees to it, for the watch too).
        let sample = self.sampler()?.sample();
        *self.last.lock().unwrap_or_else(PoisonError::into_inner) =
            Some((Instant::now(), sample.clone()));
        Ok(sample)
    }

    fn manifest_of(&self) -> Value {
        let words = self.words;
        let mut manifest = json!({
            "protocol": rpc::PROTOCOL,
            "name": "procs",
            "title": words.title,
            "version": env!("CARGO_PKG_VERSION"),
            "icon": "P",
            "accent": "green",
            "views": [
                {"id": VIEW, "kind": "table", "title": words.view, "filters": words.filters,
                 "details": true, "refresh": self.refresh, "place": "side", "keys": ["ctrl-alt-p"],
                 "columns": [
                     {"id": "name", "title": words.name, "kind": "text", "grow": true},
                     {"id": "pid", "title": words.pid, "kind": "number"},
                     {"id": "cpu", "title": words.cpu, "kind": "share"},
                     {"id": "memory", "title": words.memory, "kind": "bytes"},
                     {"id": "user", "title": words.user, "kind": "text"},
                     {"id": "started", "title": words.started, "kind": "time"},
                     {"id": "load", "title": words.load, "kind": "tag"}
                 ]},
                {"id": CONNECTIONS, "kind": "table", "title": words.connections_view,
                 "filters": words.connection_filters, "details": true, "refresh": self.refresh,
                 "columns": [
                     {"id": "process", "title": words.process, "kind": "text", "grow": true},
                     {"id": "pid", "title": words.pid, "kind": "number"},
                     {"id": "local", "title": words.local, "kind": "text"},
                     {"id": "remote", "title": words.remote, "kind": "text"},
                     {"id": "state", "title": words.state, "kind": "tag"},
                     {"id": "user", "title": words.user, "kind": "text"}
                 ]},
                {"id": LISTENING, "kind": "table", "title": words.listening_view,
                 "filters": words.listening_filters, "details": true, "refresh": self.refresh,
                 "columns": [
                     {"id": "process", "title": words.process, "kind": "text", "grow": true},
                     {"id": "pid", "title": words.pid, "kind": "number"},
                     {"id": "protocol", "title": words.protocol, "kind": "text"},
                     {"id": "address", "title": words.address, "kind": "text"},
                     {"id": "port", "title": words.port, "kind": "number"},
                     {"id": "user", "title": words.user, "kind": "text"},
                     {"id": "reach", "title": words.reach, "kind": "tag"}
                 ]}
            ],
            // `k` is the table's own (up): `x` ends, as Docker's stops. On a socket, its
            // processes are ended.
            "actions": [
                {"id": "end", "title": words.end, "key": "x", "on": "item", "many": true,
                 "views": [VIEW, CONNECTIONS, LISTENING], "confirm": words.end_confirm},
                {"id": "force", "title": words.force, "key": "X", "on": "item", "many": true,
                 "views": [VIEW, CONNECTIONS, LISTENING], "confirm": words.force_confirm}
            ],
            "tools": tools::offered(),
        });
        if self.chart_below() {
            // A table, the row chosen beside it, and a chart below following the row (0.23);
            // `kind: table` stays for an older UnifyTerm. The side column draws the rows only.
            // The processes are a tree opened flat, the busiest first (0.25; an older UnifyTerm
            // does not read `tree`), under the machine's numbers (0.25 only: an older one would
            // not draw the view as its components say).
            let mut processes = vec![
                json!({"type": "table", "tree": "flat"}),
                json!({"type": "detail"}),
                json!({"type": "chart", "follows": "row"}),
            ];
            if self.stats_drawn() {
                processes.insert(0, json!({"type": "stats"}));
            }
            manifest["views"][0]["components"] = json!(processes);
            manifest["views"][0]["chart"] = charts::row_chart(words);
            // The connections: the CPU of the process holding the one at the cursor.
            manifest["views"][1]["components"] = json!([{"type": "table"}, {"type": "detail"},
                                                         {"type": "chart", "follows": "row"}]);
            manifest["views"][1]["chart"] = charts::row_chart(words);
        }
        if self.made_tools() {
            manifest["views"][1]["agents"] = json!("read");
            manifest["views"][2]["agents"] = json!("read");
        }
        if self.charted() {
            if let Some(views) = manifest["views"].as_array_mut() {
                views.extend(charts::views(words));
            }
            if let Some(actions) = manifest["actions"].as_array_mut() {
                actions.extend([
                    json!({"id": "cpu_chart", "title": words.cpu_curve, "key": "c", "on": "item",
                           "views": [VIEW]}),
                    json!({"id": "memory_chart", "title": words.memory_curve, "key": "m",
                           "on": "item", "views": [VIEW]}),
                ]);
            }
        }
        if self.ruled() {
            rule_manifest(&mut manifest, words);
        }
        manifest
    }

    /// A process's share of the whole machine's CPU.
    pub fn share(proc: &Proc, cores: usize) -> f64 {
        share_of(proc.cpu_percent, cores)
    }

    /// `series/list`: the machine's series, and the process named beside it (the processes
    /// view's chart, 0.23: the process at the cursor).
    fn series(&self, params: &Value) -> Result<Value> {
        let view = rpc::text(params, "view")?;
        let below = self.chart_below() && (view == VIEW || view == CONNECTIONS);
        if !below && (!self.charted() || !charts::ALL.contains(&view)) {
            bail!("no chart {view:?}");
        }
        let mut item = params
            .get("item")
            .and_then(Value::as_str)
            .filter(|item| !item.is_empty())
            .map(str::to_owned);
        let from = params.get("from").and_then(Value::as_i64);
        let to = params.get("to").and_then(Value::as_i64);
        if below {
            let last = self
                .last
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .as_ref()
                .map(|(_, sample)| sample.clone());
            if view == CONNECTIONS {
                // A connection's chart is its first process's (none: the machine's only; for
                // UnifyTerm 0.26, nothing).
                item = item.and_then(|id| {
                    last.as_ref()?
                        .net
                        .sockets()
                        .iter()
                        .find(|socket| socket.id == id)?
                        .owners
                        .first()
                        .map(|owner| owner.id.clone())
                });
            }
            // As the table names it: a process the table sampled before the charts did has no
            // series yet, and is given one with no point.
            let title = item.as_deref().and_then(|item| {
                last.as_ref()?
                    .procs
                    .iter()
                    .find(|proc| proc.id() == item)
                    .map(charts::title_of)
            });
            let item = item.as_deref();
            return Ok(self.charts().row_series(
                view,
                item,
                title.as_deref(),
                from,
                to,
                self.ruled(),
            ));
        }
        Ok(self.charts().series(view, item.as_deref(), from, to))
    }

    /// `stats/get` (0.25): the processes view's line, the machine's.
    fn stats(&self, params: &Value) -> Result<Value> {
        let view = rpc::text(params, "view")?;
        if !self.stats_drawn() || view != VIEW {
            bail!("no stats {view:?}");
        }
        Ok(stats_of(&self.sample()?, self.words, self.ruled()))
    }

    fn rows(&self, params: &Value) -> Result<Value> {
        let sample = self.sample()?;
        let filter = params.get("filter").and_then(Value::as_str);
        let query = params
            .get("query")
            .and_then(Value::as_str)
            .map(|query| query.trim().to_lowercase())
            .filter(|query| !query.is_empty());
        match params.get("view").and_then(Value::as_str) {
            Some(CONNECTIONS) => self.socket_rows(&sample, false, filter, query.as_deref()),
            Some(LISTENING) => self.socket_rows(&sample, true, filter, query.as_deref()),
            _ => Ok(self.process_rows(&sample, filter, query.as_ref())),
        }
    }

    /// The sockets view's rows: the connections, or the listening.
    fn socket_rows(
        &self,
        sample: &Sample,
        listening: bool,
        filter: Option<&str>,
        query: Option<&str>,
    ) -> Result<Value> {
        let words = self.words;
        let sockets = match &sample.net {
            Net::Failed(why) => bail!("{}: {why}", words.cannot_read_sockets),
            net => net.sockets(),
        };
        let found: Vec<&Socket> = sockets
            .iter()
            .filter(|socket| socket.listening == listening)
            .filter(|socket| query.is_none_or(|query| socket_matches(socket, query)))
            .collect();
        let rows: Vec<Value> = found
            .iter()
            .filter(|socket| socket_kept(socket, words, filter, sample.me.as_deref()))
            .map(|socket| socket_row(socket, words))
            .collect();
        let filters: &[&str] = if listening {
            &words.listening_filters
        } else {
            &words.connection_filters
        };
        // How many rows each filter keeps of those the query finds (UnifyTerm 0.32 shows them
        // beside the filters).
        let counts: serde_json::Map<String, Value> = filters
            .iter()
            .map(|name| {
                let kept = found
                    .iter()
                    .filter(|socket| socket_kept(socket, words, Some(name), sample.me.as_deref()))
                    .count();
                ((*name).to_owned(), json!(kept))
            })
            .collect();
        Ok(json!({"rows": rows, "counts": counts}))
    }

    /// The processes the filter keeps, each under its parent (UnifyTerm 0.25's tree). With a
    /// query, the ones found and the processes above them (among the kept), so that each found
    /// one has its line of parents to hang under.
    fn process_rows(&self, sample: &Sample, filter: Option<&str>, query: Option<&String>) -> Value {
        let words = self.words;
        let keeps = |proc: &Proc, filter: Option<&str>| {
            let share = Self::share(proc, sample.cores);
            match filter {
                Some(name) if name == words.filters[1] => {
                    sample.me.as_ref().is_some_and(|me| *me == proc.user)
                }
                Some(name) if name == words.filters[2] => {
                    share >= HIGH_CPU || proc.memory >= BIG_MEMORY
                }
                _ => true,
            }
        };
        let found = |proc: &Proc| {
            query.is_none_or(|query| {
                proc.name.to_lowercase().contains(query) || proc.pid.to_string() == *query
            })
        };
        let kept: Vec<&Proc> = sample
            .procs
            .iter()
            .filter(|proc| keeps(proc, filter))
            .collect();
        let shown = match query {
            None => kept,
            Some(_) => with_ancestors(&kept, found),
        };
        // How many processes each filter keeps of those the query finds (UnifyTerm 0.32 shows
        // them beside the filters); the processes above a found one, shown for its place in the
        // tree, are not counted.
        let counts: serde_json::Map<String, Value> = words
            .filters
            .iter()
            .map(|name| {
                let kept = sample
                    .procs
                    .iter()
                    .filter(|proc| keeps(proc, Some(name)) && found(proc))
                    .count();
                ((*name).to_owned(), json!(kept))
            })
            .collect();
        let charts = self.ruled().then(|| self.charts());
        let now = now_millis();
        let rows: Vec<Value> = shown
            .into_iter()
            .map(|proc| {
                let share = Self::share(proc, sample.cores);
                let mut cells = json!({
                    "name": one_line(&proc.name),
                    "pid": proc.pid,
                    "cpu": share,
                    "memory": proc.memory,
                    "user": one_line(&proc.user),
                });
                if let Some(charts) = &charts {
                    cells["trend"] = charts.trend(&proc.id(), now);
                }
                if proc.start > 0 {
                    cells["started"] = json!(proc.start.saturating_mul(1000));
                }
                if share >= HIGH_CPU {
                    cells["load"] = json!({"text": words.high_cpu, "color": "red"});
                } else if proc.memory >= BIG_MEMORY {
                    cells["load"] = json!({"text": words.big_memory, "color": "yellow"});
                }
                let mut row = json!({"id": proc.id(), "cells": cells});
                // Sent to every UnifyTerm: one before 0.25 does not read it.
                if let Some(parent) = &proc.parent_id {
                    row["parent"] = json!(parent);
                }
                if share >= HIGH_CPU {
                    row["tone"] = json!("red");
                } else if proc.idle {
                    row["tone"] = json!("faint");
                }
                row
            })
            .collect();
        json!({"rows": rows, "counts": counts})
    }

    fn find(&self, id: &str) -> Result<(Proc, usize)> {
        let sample = self.sample()?;
        let found = sample
            .procs
            .iter()
            .find(|proc| proc.id() == id)
            .cloned()
            .with_context(|| self.words.gone.to_owned())?;
        Ok((found, sample.cores))
    }

    fn row(&self, params: &Value) -> Result<Value> {
        let id = rpc::text(params, "id")?;
        match params.get("view").and_then(Value::as_str) {
            Some(CONNECTIONS | LISTENING) => self.socket_row_detail(id),
            _ => self.process_detail(id),
        }
    }

    /// The socket of this id, as the newest sample has it.
    fn find_socket(&self, sample: &Sample, id: &str) -> Result<Socket> {
        if let Net::Failed(why) = &sample.net {
            bail!("{}: {why}", self.words.cannot_read_sockets);
        }
        sample
            .net
            .sockets()
            .iter()
            .find(|socket| socket.id == id)
            .cloned()
            .with_context(|| self.words.socket_gone.to_owned())
    }

    /// A socket's details: its ends, its state, its processes (never their command lines: agents
    /// read these).
    fn socket_row_detail(&self, id: &str) -> Result<Value> {
        let words = self.words;
        let sample = self.sample()?;
        let socket = self.find_socket(&sample, id)?;
        let processes = if socket.owners.is_empty() {
            words.no_owner.to_owned()
        } else {
            socket
                .owners
                .iter()
                .map(|owner| format!("{} ({})", owner.name, owner.pid))
                .collect::<Vec<_>>()
                .join(", ")
        };
        let path = socket
            .owners
            .first()
            .and_then(|owner| sample.procs.iter().find(|proc| proc.id() == owner.id))
            .map(|proc| proc.exe.clone())
            .unwrap_or_default();
        let reach = if !socket.listening {
            String::new()
        } else if socket.open() {
            words.open.to_owned()
        } else {
            words.this_machine_only.to_owned()
        };
        let fields = [
            (words.protocol, socket.proto.name().to_owned()),
            (words.local, socket.local.to_string()),
            (
                words.remote,
                socket
                    .remote
                    .map(|remote| remote.to_string())
                    .unwrap_or_default(),
            ),
            (
                words.state,
                socket
                    .state
                    .map(|state| state.to_string())
                    .unwrap_or_default(),
            ),
            (words.reach, reach),
            (words.process, processes),
            (words.user, socket.user.clone()),
            (words.path, path),
        ];
        Ok(json!({
            "title": socket_title(&socket),
            "fields": fields.iter()
                .filter(|(_, value)| !value.is_empty())
                .map(|(label, value)| json!({"label": label, "value": one_line(value)}))
                .collect::<Vec<_>>(),
        }))
    }

    fn process_detail(&self, id: &str) -> Result<Value> {
        let words = self.words;
        let sample = self.sample()?;
        let proc = sample
            .procs
            .iter()
            .find(|proc| proc.id() == id)
            .cloned()
            .with_context(|| words.gone.to_owned())?;
        let held: Vec<&Socket> = sample
            .net
            .sockets()
            .iter()
            .filter(|socket| socket.owners.iter().any(|owner| owner.id == id))
            .collect();
        let sockets = if held.is_empty() {
            String::new()
        } else {
            let listening = held.iter().filter(|socket| socket.listening).count();
            format!("{} ({} {})", held.len(), listening, words.listening_word)
        };
        let started = Local
            .timestamp_opt(i64::try_from(proc.start).unwrap_or(0), 0)
            .single()
            .map(|time| time.format("%Y-%m-%d %H:%M:%S").to_string())
            .unwrap_or_default();
        let fields = [
            (words.path, proc.exe.clone()),
            (
                words.parent,
                proc.parent
                    .as_ref()
                    .map(|(pid, name)| format!("{name} ({pid})"))
                    .unwrap_or_default(),
            ),
            (words.status, proc.status.clone()),
            (words.cpu_cores, format!("{:.1}%", proc.cpu_percent)),
            (
                words.disk,
                format!("{} / {}", size(proc.read), size(proc.written)),
            ),
            (words.started, started),
            (words.sockets, sockets),
        ];
        Ok(json!({
            "title": format!("{} ({})", proc.name, proc.pid),
            "fields": fields.iter()
                .filter(|(_, value)| !value.is_empty())
                .map(|(label, value)| json!({"label": label, "value": one_line(value)}))
                .collect::<Vec<_>>(),
            "text": format!("{}:\n{}", words.command_line, proc.command),
        }))
    }

    /// Ends every process marked (or the one at the cursor), but never UnifyTerm or one above it.
    fn end(&self, params: &Value, force: bool) -> Result<Value> {
        let words = self.words;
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
        let sample = self.sample()?;
        let ours = &sample.ours;
        let mut failed = Vec::new();
        let view = params.get("view").and_then(Value::as_str).unwrap_or(VIEW);
        if matches!(view, CONNECTIONS | LISTENING) {
            // A socket's processes, each once: two sockets of one process end it once.
            let mut processes = Vec::new();
            for id in &ids {
                match self.find_socket(&sample, id) {
                    Ok(socket) if socket.owners.is_empty() => {
                        failed.push(format!("{id}: {}", words.no_process));
                    }
                    Ok(socket) => processes.extend(socket.owners.into_iter().map(|owner| owner.id)),
                    Err(error) => failed.push(format!("{id}: {error:#}")),
                }
            }
            let mut seen = HashSet::new();
            processes.retain(|id| seen.insert(id.clone()));
            ids = processes;
        }
        let mut count = 0;
        for id in &ids {
            let pid: Option<u32> = id.split(':').next().and_then(|pid| pid.parse().ok());
            if pid.is_some_and(|pid| ours.contains(&pid) || pid <= 1) {
                failed.push(format!("{id}: {}", words.not_ours));
                continue;
            }
            match self.sampler()?.end(id, force) {
                Ok(()) => count += 1,
                Err(End::Gone) => failed.push(format!("{id}: {}", words.gone)),
                Err(End::Refused) => failed.push(format!("{id}: {}", words.refused)),
            }
        }
        self.wake();
        self.peer.changed(VIEW, None);
        if view != VIEW {
            self.peer.changed(view, None);
        }
        if failed.is_empty() {
            Ok(json!({"note": format!("{} ({count})", words.ended)}))
        } else {
            bail!(
                "{} {}: {}",
                failed.len(),
                words.failed_some,
                failed.join("; ")
            )
        }
    }

    fn action(&self, params: &Value) -> Result<Value> {
        match rpc::text(params, "action")? {
            "end" => self.end(params, false),
            "force" => self.end(params, true),
            chart @ ("cpu_chart" | "memory_chart") if self.charted() => {
                let (proc, _) = self.find(rpc::text(params, "item")?)?;
                let view = if chart == "cpu_chart" {
                    charts::CPU
                } else {
                    charts::MEMORY
                };
                Ok(json!({"open": {"view": view, "item": proc.id()}}))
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

    /// Samples every `refresh` seconds (or when woken), and says the machine's whole.
    fn watch(&self, woken: &Receiver<()>) {
        let every = Duration::from_secs(self.refresh);
        loop {
            let sample = match self.sampler() {
                Ok(mut sampler) => sampler.sample(),
                Err(error) => {
                    self.peer.status(&format!("{error:#}"), "wrong");
                    return;
                }
            };
            self.peer.status(&status_of(&sample, self.words), "fine");
            if self.charted() {
                let told = {
                    let mut charts = self.charts();
                    charts.record(&sample, now_millis(), |cpu| share_of(cpu, sample.cores));
                    charts.take_pending()
                };
                for points in told {
                    self.peer.notify("chart/points", &points);
                }
            }
            *self.last.lock().unwrap_or_else(PoisonError::into_inner) =
                Some((Instant::now(), sample));
            match woken.recv_timeout(every) {
                Ok(()) => std::thread::sleep(sample::SECOND_LOOK),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
            while woken.try_recv().is_ok() {}
        }
    }
}

/// The status line: the machine's CPU and memory, its network and disks a second (once read
/// twice), and how many processes.
fn status_of(sample: &Sample, words: &Words) -> String {
    #[allow(clippy::cast_precision_loss)]
    let gib = |bytes: u64| bytes as f64 / 1024.0 / 1024.0 / 1024.0;
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let rate = |bytes: f64| format!("{}/s", size(bytes.max(0.0) as u64));
    let mut parts = vec![
        format!("CPU {:.0}%", sample.cpu_percent),
        format!(
            "{} {:.1} / {:.1} GiB",
            words.memory_word,
            gib(sample.memory_used),
            gib(sample.memory_total)
        ),
    ];
    if let Some(io) = &sample.io {
        parts.push(format!("↓ {} ↑ {}", rate(io.net_down), rate(io.net_up)));
        parts.push(format!(
            "{} {} {} {} {}",
            words.disk_word,
            words.read_word,
            rate(io.disk_read),
            words.written_word,
            rate(io.disk_write)
        ));
    }
    parts.push(format!("{} {}", sample.procs.len(), words.processes));
    if let Net::Read(sockets) = &sample.net {
        let connections = sockets.iter().filter(|socket| !socket.listening).count();
        parts.push(format!("{connections} {}", words.connections_word));
    }
    parts.join(" · ")
}

/// The processes `found` takes and every process above each (by [`Proc::parent_id`], among
/// `kept`), in `kept`'s order. A loop of parents ends the line.
fn with_ancestors<'a>(kept: &[&'a Proc], found: impl Fn(&Proc) -> bool) -> Vec<&'a Proc> {
    let by_id: HashMap<String, &Proc> = kept.iter().map(|proc| (proc.id(), *proc)).collect();
    let mut shown = HashSet::new();
    for proc in kept.iter().filter(|proc| found(proc)) {
        let mut at = Some(*proc);
        // One shown already has its line shown (a loop comes back to one shown).
        while let Some(proc) = at.filter(|proc| shown.insert(proc.id())) {
            at = proc
                .parent_id
                .as_ref()
                .and_then(|id| by_id.get(id).copied());
        }
    }
    kept.iter()
        .filter(|proc| shown.contains(&proc.id()))
        .copied()
        .collect()
}

/// The manifest for UnifyTerm 0.26: the rules, the processes' CPU by the rule of rows and a last
/// minute of it beside, the CPU charts on the machine's steps.
fn rule_manifest(manifest: &mut Value, words: &Words) {
    manifest["rules"] = rules::of(&[rules::CPU, rules::MEMORY, rules::ROW_CPU]);
    let columns = &mut manifest["views"][0]["columns"];
    columns[2]["rule"] = json!(rules::ROW_CPU);
    if let Some(columns) = columns.as_array_mut() {
        columns.insert(
            3,
            json!({"id": "trend", "title": words.cpu_trend, "kind": "trend",
                       "rule": rules::ROW_CPU}),
        );
    }
    // The CPU view (the machine's, a process's beside it) on the machine's steps. The charts
    // below the processes and the connections draw the process at the cursor alone (the
    // machine's CPU is over the processes, with its line, and in the CPU view), on a row's rule,
    // as its CPU cell; their
    // height by the line (no top: a full core of 32 would be 3 % of it), the rule's line drawn
    // once a point reaches it.
    for view in manifest["views"].as_array_mut().into_iter().flatten() {
        let id = view["id"].as_str().unwrap_or_default();
        if view.get("chart").is_none() {
            continue;
        }
        if id == charts::CPU {
            view["chart"]["y"]["rule"] = json!(rules::CPU);
        } else if id == VIEW || id == CONNECTIONS {
            let y = &mut view["chart"]["y"];
            y["rule"] = json!(rules::ROW_CPU);
            if let Some(y) = y.as_object_mut() {
                y.remove("max");
            }
        }
    }
}

/// The processes view's line of numbers (UnifyTerm 0.25's `stats`): the whole machine's, as the
/// status line says it, whatever the filter.
fn stats_of(sample: &Sample, words: &Words, ruled: bool) -> Value {
    #[allow(clippy::cast_precision_loss)]
    let memory = if sample.memory_total == 0 {
        0.0
    } else {
        sample.memory_used as f64 / sample.memory_total as f64
    };
    let mut stats = vec![
        json!({"label": words.cpu, "value": f64::from(sample.cpu_percent) / 100.0, "kind": "share"}),
        json!({"label": words.memory, "value": memory, "kind": "share"}),
        json!({"label": words.memory_used, "value": sample.memory_used, "kind": "bytes"}),
        json!({"label": words.view, "value": sample.procs.len(), "kind": "number"}),
    ];
    if let Net::Read(sockets) = &sample.net {
        let connections = sockets.iter().filter(|socket| !socket.listening).count();
        stats
            .push(json!({"label": words.connections_view, "value": connections, "kind": "number"}));
    }
    if ruled {
        // UnifyTerm keeps the lines (30 numbers); the shares take the machine's rules.
        for (at, rule) in [(0, Some(rules::CPU)), (1, Some(rules::MEMORY)), (2, None)] {
            stats[at]["trend"] = json!(true);
            if let Some(rule) = rule {
                stats[at]["rule"] = json!(rule);
            }
        }
    }
    json!({"stats": stats})
}

/// A socket's title: its protocol and ends.
fn socket_title(socket: &Socket) -> String {
    match socket.remote {
        Some(remote) => format!("{} {} → {remote}", socket.proto.name(), socket.local),
        None => format!("{} {}", socket.proto.name(), socket.local),
    }
}

/// A socket kept by its view's filter (`me`: the user the plugin runs as). The connections':
/// all, established, the person's own, to another machine; the listening's: all, TCP, UDP, the
/// person's own, open to other machines.
fn socket_kept(socket: &Socket, words: &Words, filter: Option<&str>, me: Option<&str>) -> bool {
    let mine = me.is_some_and(|me| me == socket.user);
    if socket.listening {
        let filters = &words.listening_filters;
        match filter {
            Some(name) if name == filters[1] => socket.proto == net::Proto::Tcp,
            Some(name) if name == filters[2] => socket.proto == net::Proto::Udp,
            Some(name) if name == filters[3] => mine,
            Some(name) if name == filters[4] => socket.open(),
            _ => true,
        }
    } else {
        let filters = &words.connection_filters;
        match filter {
            Some(name) if name == filters[1] => socket.state == Some(TcpState::Established),
            Some(name) if name == filters[2] => mine,
            Some(name) if name == filters[3] => socket.outside(),
            _ => true,
        }
    }
}

/// A socket found by a search (lowercase): its process's name, a pid, or a part of an address
/// (a port too: `:443`, or `443` alone).
fn socket_matches(socket: &Socket, query: &str) -> bool {
    socket
        .owners
        .iter()
        .any(|owner| owner.name.to_lowercase().contains(query) || owner.pid.to_string() == query)
        || socket.local.to_string().to_lowercase().contains(query)
        || socket
            .remote
            .is_some_and(|remote| remote.to_string().to_lowercase().contains(query))
}

/// A row of the connections or the listening.
fn socket_row(socket: &Socket, words: &Words) -> Value {
    let mut cells = json!({
        "process": one_line(&socket.owner_text()),
        "user": one_line(&socket.user),
    });
    if let Some(pid) = socket.first_pid() {
        cells["pid"] = json!(pid);
    }
    let mut row = json!({"id": socket.id});
    if socket.listening {
        cells["protocol"] = json!(socket.proto.name());
        cells["address"] = json!(socket.local.ip().to_string());
        cells["port"] = json!(socket.local.port());
        if socket.open() {
            cells["reach"] = json!({"text": words.open, "color": "yellow"});
        }
    } else {
        cells["local"] = json!(socket.local.to_string());
        if let Some(remote) = socket.remote {
            cells["remote"] = json!(remote.to_string());
        }
        if let Some(state) = socket.state {
            let color = match state {
                TcpState::Established => Some("green"),
                TcpState::SynSent | TcpState::SynReceived | TcpState::CloseWait => Some("yellow"),
                _ => None,
            };
            cells["state"] = match color {
                Some(color) => json!({"text": state.to_string(), "color": color}),
                None => json!({"text": state.to_string()}),
            };
            if !matches!(
                state,
                TcpState::Established
                    | TcpState::SynSent
                    | TcpState::SynReceived
                    | TcpState::CloseWait
            ) {
                row["tone"] = json!("faint");
            }
        }
    }
    row["cells"] = cells;
    row
}

/// A share of the whole machine's CPU, from a percentage of one core.
fn share_of(cpu_percent: f32, cores: usize) -> f64 {
    #[allow(clippy::cast_precision_loss)]
    let cores = cores.max(1) as f64;
    (f64::from(cpu_percent) / 100.0 / cores).clamp(0.0, 1.0)
}

/// Milliseconds since 1970, as charts give time.
fn now_millis() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| {
            i64::try_from(since.as_millis()).unwrap_or(i64::MAX)
        })
}

/// A size for reading.
pub fn size(bytes: u64) -> String {
    #[allow(clippy::cast_precision_loss)]
    let value = bytes as f64;
    if value >= 1024.0 * 1024.0 * 1024.0 {
        format!("{:.1} GiB", value / 1024.0 / 1024.0 / 1024.0)
    } else if value >= 1024.0 * 1024.0 {
        format!("{:.1} MiB", value / 1024.0 / 1024.0)
    } else if value >= 1024.0 {
        format!("{:.1} KiB", value / 1024.0)
    } else {
        format!("{bytes} B")
    }
}

impl rpc::Plugin for Plugin {
    fn manifest(&self) -> Value {
        self.manifest_of()
    }

    fn answer(&self, method: &str, params: &Value) -> std::result::Result<Value, Refusal> {
        match method {
            "rows/list" => Ok(self.rows(params)?),
            "row/get" => Ok(self.row(params)?),
            "action/run" => Ok(self.action(params)?),
            "series/list" => Ok(self.series(params)?),
            "stats/get" => Ok(self.stats(params)?),
            "tool/call" => Ok(tools::call(self, params)),
            other => Err(Refusal::no_method(other)),
        }
    }

    fn start(self: Arc<Self>) {
        let (wake, woken) = std::sync::mpsc::channel();
        *self.wake.lock().unwrap_or_else(PoisonError::into_inner) = Some(wake);
        self.watching.store(true, Ordering::Relaxed);
        std::thread::spawn(move || self.watch(&woken));
    }

    /// For the web page: nothing watched (`start` is the window's), a sample taken again when
    /// asked and older than `refresh`, no files kept.
    fn knows_web(&self) -> bool {
        true
    }
}

fn main() {
    rpc::serve("procs", Plugin::greeted);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_status_line_says_the_network_and_the_disks_once_read_twice() {
        let gib = 1024 * 1024 * 1024;
        let mut sample = Sample {
            procs: vec![sample::tests_proc(); 3],
            cores: 4,
            cpu_percent: 23.4,
            memory_used: 3 * gib,
            memory_total: 8 * gib,
            ..Sample::default()
        };
        assert_eq!(
            status_of(&sample, Words::of(false)),
            "CPU 23% · memory 3.0 / 8.0 GiB · 3 processes",
            "before two readings: no rates"
        );
        sample.io = Some(sample::Io {
            net_down: 6_854.0,
            net_up: 512.0,
            disk_read: 26.5 * 1024.0 * 1024.0,
            disk_write: -1.0,
        });
        assert_eq!(
            status_of(&sample, Words::of(true)),
            "CPU 23% · 内存 3.0 / 8.0 GiB · ↓ 6.7 KiB/s ↑ 512 B/s · 磁盘 读 26.5 MiB/s 写 0 B/s · 3 个进程"
        );
        assert_eq!(
            status_of(&sample, Words::of(false)),
            "CPU 23% · memory 3.0 / 8.0 GiB · ↓ 6.7 KiB/s ↑ 512 B/s · disks read 26.5 MiB/s written 0 B/s · 3 processes",
            "a line's words, not the charts' titles"
        );
    }

    fn socket(id: &str, listening: bool, user: &str) -> Socket {
        let (proto, rest) = id.split_once(':').expect("proto:");
        let (local, remote) = match rest.split_once('-') {
            Some((local, remote)) => (local, Some(remote.parse().expect("an address"))),
            None => (rest, None),
        };
        Socket {
            id: id.into(),
            proto: if proto == "udp" {
                net::Proto::Udp
            } else {
                net::Proto::Tcp
            },
            local: local.parse().expect("an address"),
            remote,
            state: (proto == "tcp").then_some(if listening {
                TcpState::Listen
            } else {
                TcpState::Established
            }),
            owners: Vec::new(),
            user: user.into(),
            listening,
        }
    }

    #[test]
    fn each_filter_keeps_its_sockets_and_mine_is_by_user() {
        let words = Words::of(false);
        let kept = |sockets: &[Socket], filter: &str| -> Vec<String> {
            sockets
                .iter()
                .filter(|s| socket_kept(s, words, Some(filter), Some("me")))
                .map(|s| s.id.clone())
                .collect()
        };
        let mut closing = socket("tcp:10.0.0.2:3-1.1.1.1:443", false, "other");
        closing.state = Some(TcpState::TimeWait);
        let connections = [
            socket("tcp:10.0.0.2:1-1.1.1.1:443", false, "me"),
            socket("tcp:127.0.0.1:2-127.0.0.1:80", false, "other"),
            closing,
        ];
        assert_eq!(kept(&connections, "All").len(), 3);
        assert_eq!(
            kept(&connections, "Established"),
            ["tcp:10.0.0.2:1-1.1.1.1:443", "tcp:127.0.0.1:2-127.0.0.1:80"]
        );
        assert_eq!(kept(&connections, "Mine"), ["tcp:10.0.0.2:1-1.1.1.1:443"]);
        assert_eq!(
            kept(&connections, "Outside"),
            ["tcp:10.0.0.2:1-1.1.1.1:443", "tcp:10.0.0.2:3-1.1.1.1:443"]
        );
        let listening = [
            socket("tcp:0.0.0.0:22", true, "root"),
            socket("udp:127.0.0.1:53", true, "me"),
        ];
        assert_eq!(kept(&listening, "TCP"), ["tcp:0.0.0.0:22"]);
        assert_eq!(kept(&listening, "UDP"), ["udp:127.0.0.1:53"]);
        assert_eq!(kept(&listening, "Mine"), ["udp:127.0.0.1:53"]);
        assert_eq!(kept(&listening, "Open"), ["tcp:0.0.0.0:22"]);
        assert!(
            listening
                .iter()
                .all(|s| !socket_kept(s, words, Some("Mine"), None)),
            "no user known: none is mine"
        );
        assert!(socket_matches(&connections[0], "443") && socket_matches(&listening[0], ":22"));
        assert!(!socket_matches(&listening[1], "22"));
    }

    #[test]
    fn a_socket_row_says_its_state_and_reach() {
        let words = Words::of(true);
        let open = socket_row(&socket("tcp:10.0.0.2:1-1.1.1.1:443", false, ""), words);
        assert_eq!(
            open["cells"]["state"],
            json!({"text": "ESTABLISHED", "color": "green"})
        );
        assert_eq!(open.get("tone"), None);
        assert_eq!(open["cells"]["remote"], "1.1.1.1:443");
        let mut closing = socket("tcp:10.0.0.2:3-1.1.1.1:443", false, "");
        closing.state = Some(TcpState::TimeWait);
        let closing = socket_row(&closing, words);
        assert_eq!(closing["cells"]["state"], json!({"text": "TIME_WAIT"}));
        assert_eq!(closing["tone"], "faint");
        let mut waiting = socket("tcp:10.0.0.2:4-1.1.1.1:443", false, "");
        waiting.state = Some(TcpState::CloseWait);
        assert_eq!(
            socket_row(&waiting, words)["cells"]["state"]["color"],
            "yellow"
        );
        let reach = socket_row(&socket("udp:0.0.0.0:5353", true, ""), words);
        assert_eq!(
            reach["cells"]["reach"],
            json!({"text": "对外开放", "color": "yellow"})
        );
        assert_eq!(
            (
                &reach["cells"]["protocol"],
                &reach["cells"]["port"],
                &reach["cells"]["address"]
            ),
            (&json!("UDP"), &json!(5353), &json!("0.0.0.0"))
        );
        assert!(reach["cells"].get("pid").is_none(), "no process: no pid");
        let local = socket_row(&socket("tcp:127.0.0.1:8080", true, ""), words);
        assert!(local["cells"].get("reach").is_none());
    }

    #[test]
    fn the_status_line_counts_the_connections_not_the_listening() {
        let sample = Sample {
            memory_total: 1,
            net: Net::Read(vec![
                socket("tcp:10.0.0.2:1-1.1.1.1:443", false, ""),
                socket("tcp:10.0.0.2:2-1.1.1.1:443", false, ""),
                socket("tcp:10.0.0.2:3-1.1.1.1:443", false, ""),
                socket("tcp:0.0.0.0:22", true, ""),
                socket("udp:0.0.0.0:53", true, ""),
            ]),
            ..Sample::default()
        };
        assert!(status_of(&sample, Words::of(false)).ends_with(" · 0 processes · 3 connections"));
        let failed = Sample {
            net: Net::Failed("no".into()),
            ..sample
        };
        assert!(
            status_of(&failed, Words::of(true)).ends_with(" · 0 个进程"),
            "not read: no count"
        );
    }

    #[test]
    fn a_process_found_comes_with_the_processes_above_it_in_the_tables_order() {
        let proc = |pid: u32, name: &str, parent: Option<&str>| Proc {
            pid,
            start: 1,
            name: name.into(),
            parent_id: parent.map(str::to_owned),
            ..sample::tests_proc()
        };
        // 1 ← 2 ← 3 (node), 1 ← 4 (node), 5 alone, 6 ↔ 7 a loop (7 is node), 8 under one not kept.
        let all = [
            proc(3, "node", Some("2:1")),
            proc(5, "sh", None),
            proc(2, "shell", Some("1:1")),
            proc(4, "node", Some("1:1")),
            proc(1, "init", None),
            proc(7, "node", Some("6:1")),
            proc(6, "x", Some("7:1")),
            proc(8, "node", Some("99:1")),
        ];
        let kept: Vec<&Proc> = all.iter().collect();
        let pids = |shown: Vec<&Proc>| shown.iter().map(|proc| proc.pid).collect::<Vec<_>>();
        assert_eq!(
            pids(with_ancestors(&kept, |proc| proc.name == "node")),
            [3, 2, 4, 1, 7, 6, 8],
            "each found one and its line, once each, in the table's order; 5 not"
        );
        assert_eq!(pids(with_ancestors(&kept, |proc| proc.pid == 5)), [5]);
        assert_eq!(pids(with_ancestors(&kept, |_| false)), Vec::<u32>::new());
        // Above among the kept only: 2 left out by the filter, so 3 has no line.
        let filtered: Vec<&Proc> = all.iter().filter(|proc| proc.pid != 2).collect();
        assert_eq!(pids(with_ancestors(&filtered, |proc| proc.pid == 3)), [3]);
    }

    #[test]
    fn the_numbers_over_the_processes_are_the_machines() {
        let sample = Sample {
            procs: vec![sample::tests_proc(), sample::tests_proc()],
            cpu_percent: 25.0,
            memory_used: 3,
            memory_total: 4,
            net: Net::Read(vec![
                socket("tcp:10.0.0.2:1-1.1.1.1:443", false, ""),
                socket("tcp:10.0.0.2:2-1.1.1.1:443", false, ""),
                socket("tcp:0.0.0.0:22", true, ""),
            ]),
            ..Sample::default()
        };
        assert_eq!(
            stats_of(&sample, Words::of(false), false),
            json!({"stats": [
                {"label": "CPU", "value": 0.25, "kind": "share"},
                {"label": "Memory", "value": 0.75, "kind": "share"},
                {"label": "Memory used", "value": 3, "kind": "bytes"},
                {"label": "Processes", "value": 2, "kind": "number"},
                {"label": "Connections", "value": 2, "kind": "number"}
            ]})
        );
        let unread = Sample {
            memory_total: 0,
            net: Net::Failed("no".into()),
            ..sample
        };
        let stats = stats_of(&unread, Words::of(true), false);
        assert_eq!(
            stats["stats"][1]["value"], 0.0,
            "no memory known: none used"
        );
        assert_eq!(
            stats["stats"].as_array().map(Vec::len),
            Some(4),
            "sockets not read: no count"
        );
        assert_eq!(stats["stats"][3]["label"], "进程");
        // UnifyTerm 0.26: the shares by the machine's rules, the three with their lines.
        let ruled = stats_of(&unread, Words::of(false), true);
        let said: Vec<(Value, Value)> = ruled["stats"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|stat| (stat["rule"].clone(), stat["trend"].clone()))
            .collect();
        assert_eq!(
            said,
            [
                (json!("cpu"), json!(true)),
                (json!("memory"), json!(true)),
                (Value::Null, json!(true)),
                (Value::Null, Value::Null)
            ],
            "CPU and memory shares ruled; the bytes a line only; the count neither"
        );
    }

    #[test]
    fn sizes_read_and_shares_are_of_the_whole_machine() {
        assert_eq!(size(512), "512 B");
        assert_eq!(size(3 * 1024 * 1024), "3.0 MiB");
        assert_eq!(size(2 * 1024 * 1024 * 1024), "2.0 GiB");
        let mut proc = sample::tests_proc();
        proc.cpu_percent = 150.0;
        assert!((Plugin::share(&proc, 4) - 0.375).abs() < 1e-9);
        proc.cpu_percent = 900.0;
        assert!(
            (Plugin::share(&proc, 4) - 1.0).abs() < 1e-9,
            "never more than all of it"
        );
        assert!(
            (Plugin::share(&proc, 0) - 1.0).abs() < 1e-9,
            "no cores told: one"
        );
    }
}
