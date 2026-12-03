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
mod sample;
mod tools;
mod words;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{Context as _, Result, bail};
use chrono::{Local, TimeZone as _};
use serde_json::{Value, json};
use ut_plugin_kit::rpc::{self, Hello, Peer, Refusal};
use ut_plugin_kit::text::one_line;

use crate::charts::Charts;
use crate::sample::{End, Proc, Sample, Sampler};
use crate::words::Words;

pub const VIEW: &str = "processes";
const REFRESH_DEFAULT: u64 = 2;
/// A process using this share of the whole machine's CPU is busy (its row red, tagged).
const HIGH_CPU: f64 = 0.10;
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
    /// UnifyTerm draws charts (0.16): they are offered, and their points kept.
    charted: bool,
    /// UnifyTerm draws a chart below a table (0.23): the processes view has the machine's CPU,
    /// and the process at the cursor's, below its rows.
    chart_below: bool,
    charts: Mutex<Charts>,
}

impl Plugin {
    fn greeted(hello: &Hello, peer: Peer) -> Self {
        Self {
            peer,
            words: Words::of(hello.chinese()),
            refresh: hello.number("refresh_seconds", REFRESH_DEFAULT, 2, 600),
            sampler: Sampler::new().map(Mutex::new),
            last: Mutex::new(None),
            wake: Mutex::new(None),
            watching: AtomicBool::new(false),
            charted: hello.host_at_least(0, 16),
            chart_below: hello.host_at_least(0, 23),
            charts: Mutex::new(Charts::new(Words::of(hello.chinese()))),
        }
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
                 ]}
            ],
            // `k` is the table's own (up): `x` ends, as Docker's stops.
            "actions": [
                {"id": "end", "title": words.end, "key": "x", "on": "item", "many": true,
                 "views": [VIEW], "confirm": words.end_confirm},
                {"id": "force", "title": words.force, "key": "X", "on": "item", "many": true,
                 "views": [VIEW], "confirm": words.force_confirm}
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
                           "views": [VIEW]}),
                    json!({"id": "memory_chart", "title": words.memory_curve, "key": "m",
                           "on": "item", "views": [VIEW]}),
                ]);
            }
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
        let below = self.chart_below && view == VIEW;
        if !below && (!self.charted || !charts::ALL.contains(&view)) {
            bail!("no chart {view:?}");
        }
        let item = params
            .get("item")
            .and_then(Value::as_str)
            .filter(|item| !item.is_empty());
        let from = params.get("from").and_then(Value::as_i64);
        let to = params.get("to").and_then(Value::as_i64);
        if below {
            // As the table names it: a process the table sampled before the charts did has no
            // series yet, and is given one with no point.
            let title = item.and_then(|item| {
                self.last
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .as_ref()
                    .and_then(|(_, sample)| sample.procs.iter().find(|proc| proc.id() == item))
                    .map(charts::title_of)
            });
            return Ok(self
                .charts()
                .row_series(view, item, title.as_deref(), from, to));
        }
        Ok(self.charts().series(view, item, from, to))
    }

    fn rows(&self, params: &Value) -> Result<Value> {
        let words = self.words;
        let sample = self.sample()?;
        let filter = params.get("filter").and_then(Value::as_str);
        let query = params
            .get("query")
            .and_then(Value::as_str)
            .map(|query| query.trim().to_lowercase())
            .filter(|query| !query.is_empty());
        let rows: Vec<Value> = sample
            .procs
            .iter()
            .filter(|proc| {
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
            })
            .filter(|proc| {
                query.as_ref().is_none_or(|query| {
                    proc.name.to_lowercase().contains(query) || proc.pid.to_string() == *query
                })
            })
            .map(|proc| {
                let share = Self::share(proc, sample.cores);
                let mut cells = json!({
                    "name": one_line(&proc.name),
                    "pid": proc.pid,
                    "cpu": share,
                    "memory": proc.memory,
                    "user": one_line(&proc.user),
                });
                if proc.start > 0 {
                    cells["started"] = json!(proc.start.saturating_mul(1000));
                }
                if share >= HIGH_CPU {
                    cells["load"] = json!({"text": words.high_cpu, "color": "red"});
                } else if proc.memory >= BIG_MEMORY {
                    cells["load"] = json!({"text": words.big_memory, "color": "yellow"});
                }
                let mut row = json!({"id": proc.id(), "cells": cells});
                if share >= HIGH_CPU {
                    row["tone"] = json!("red");
                } else if proc.idle {
                    row["tone"] = json!("faint");
                }
                row
            })
            .collect();
        Ok(json!({"rows": rows}))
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
        let words = self.words;
        let (proc, _) = self.find(rpc::text(params, "id")?)?;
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
        let ours = self.sample()?.ours;
        let mut failed = Vec::new();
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
                Err(End::Refused) => failed.push(format!("{id}: refused by the system")),
            }
        }
        self.wake();
        self.peer.changed(VIEW, None);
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
            chart @ ("cpu_chart" | "memory_chart") if self.charted => {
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
            if self.charted {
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
    parts.join(" · ")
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
