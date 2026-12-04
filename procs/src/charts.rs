//! The machine's CPU and memory over time, and each process's, for UnifyTerm 0.16's charts: a
//! point at each sample (every `refresh_seconds`), the machine's kept [`MACHINE_SPAN`], each
//! process's [`PROCESS_SPAN`]: 32 bytes a sample a process, so 400 processes every 2 s take about
//! 6 MB, where 6 hours each would take about 140 MB. The machine's network (down and up) and
//! disks (read and written), a second, are kept as long as its CPU. Nothing is kept in a file:
//! the history begins when the plugin does (the system keeps none).

use std::collections::{HashMap, VecDeque};

use serde_json::{Value, json};
use ut_plugin_kit::rules;
use ut_plugin_kit::series::{History, Told};
use ut_plugin_kit::text::one_line;

use crate::sample::{Io, Sample};
use crate::words::Words;

pub const CPU: &str = "cpu";
pub const MEMORY: &str = "memory";
pub const NETWORK: &str = "network";
pub const DISK: &str = "disk";
/// Every chart, in the manifest's order.
pub const ALL: [&str; 4] = [CPU, MEMORY, NETWORK, DISK];
/// The machine's series' id.
pub const MACHINE: &str = "machine";
/// The rates' series: each chart's two, their ids unlike the others'.
const DOWN: &str = "down";
const UP: &str = "up";
const READ: &str = "read";
const WRITE: &str = "write";
pub const MACHINE_SPAN: i64 = 6 * 3_600_000;
pub const PROCESS_SPAN: i64 = 15 * 60_000;
/// How many processes' charts opened are followed with new points (the newest opened).
const FOLLOWED_MOST: usize = 8;
const MACHINE_COLOR: &str = "green";
const PROCESS_COLOR: &str = "blue";

/// A series' CPU (a share of the whole machine) and memory (bytes).
#[derive(Debug, Clone)]
struct Track {
    title: String,
    cpu: History,
    memory: History,
    /// The last sample it was in (a CPU that is no number is no point, but the process was there).
    seen: i64,
}

impl Track {
    fn new(title: String, span: i64) -> Self {
        Self {
            title,
            cpu: History::new(span),
            memory: History::new(span),
            seen: i64::MIN,
        }
    }

    /// The last sample it was in, if any.
    fn newest(&self) -> Option<i64> {
        (self.seen > i64::MIN).then_some(self.seen)
    }

    fn of(&self, view: &str) -> &History {
        if view == MEMORY {
            &self.memory
        } else {
            &self.cpu
        }
    }
}

/// The machine's network and disks, bytes a second.
#[derive(Debug)]
struct Rates {
    down: History,
    up: History,
    read: History,
    write: History,
}

impl Rates {
    fn new() -> Self {
        Self {
            down: History::new(MACHINE_SPAN),
            up: History::new(MACHINE_SPAN),
            read: History::new(MACHINE_SPAN),
            write: History::new(MACHINE_SPAN),
        }
    }

    fn push(&mut self, now: i64, io: &Io) {
        self.down.push(now, io.net_down);
        self.up.push(now, io.net_up);
        self.read.push(now, io.disk_read);
        self.write.push(now, io.disk_write);
    }

    /// The series of this id, if it is one of these.
    fn get(&self, id: &str) -> Option<&History> {
        match id {
            DOWN => Some(&self.down),
            UP => Some(&self.up),
            READ => Some(&self.read),
            WRITE => Some(&self.write),
            _ => None,
        }
    }
}

/// A rate chart's two series: id, title, color.
fn rate_series(view: &str, words: &Words) -> [(&'static str, &'static str, &'static str); 2] {
    if view == NETWORK {
        [(DOWN, words.down, "cyan"), (UP, words.up, "magenta")]
    } else {
        [(READ, words.read, "blue"), (WRITE, words.written, "yellow")]
    }
}

/// The machine's points and every process's.
#[derive(Debug)]
pub struct Charts {
    words: &'static Words,
    machine: Track,
    rates: Rates,
    /// By the process's id (pid and start).
    procs: HashMap<String, Track>,
    /// The processes whose charts were opened, the newest last.
    followed: VecDeque<String>,
    /// What each chart read has been told.
    told: Told,
}

/// A process's series' title: its name and pid.
pub fn title_of(proc: &crate::sample::Proc) -> String {
    format!("{} ({})", one_line(&proc.name), proc.pid)
}

/// The processes view's chart (UnifyTerm 0.23, below the table): the machine's CPU and the process
/// at the cursor's, as the CPU chart draws them (UnifyTerm 0.26: the process alone, `rule_manifest`).
pub fn row_chart(words: &Words) -> Value {
    json!({"type": "line", "x": {"kind": "time"},
           "y": {"kind": "share", "title": words.cpu, "min": 0, "max": 1},
           "ranges": ["15m", "1h", "6h"]})
}

/// The chart views of the manifest.
pub fn views(words: &Words) -> [Value; 4] {
    let ranges = ["15m", "1h", "6h"];
    // UnifyTerm writes bytes (KiB, MiB); "a second" is in the axis' title.
    let rate = |id: &str, title: &str| {
        json!({"id": id, "kind": "chart", "title": title,
               "chart": {"type": "line", "x": {"kind": "time"},
                         "y": {"kind": "bytes", "title": words.per_second, "min": 0},
                         "ranges": ranges}})
    };
    [
        json!({"id": CPU, "kind": "chart", "title": words.cpu, "place": "side",
               "chart": {"type": "line", "x": {"kind": "time"},
                         "y": {"kind": "share", "title": words.cpu, "min": 0, "max": 1},
                         "ranges": ranges}}),
        json!({"id": MEMORY, "kind": "chart", "title": words.memory,
               "chart": {"type": "line", "x": {"kind": "time"},
                         "y": {"kind": "bytes", "title": words.memory_used, "min": 0},
                         "ranges": ranges}}),
        rate(NETWORK, words.network),
        rate(DISK, words.disks),
    ]
}

impl Charts {
    pub fn new(words: &'static Words) -> Self {
        Self {
            words,
            machine: Track::new(words.machine.to_owned(), MACHINE_SPAN),
            rates: Rates::new(),
            procs: HashMap::new(),
            followed: VecDeque::new(),
            told: Told::default(),
        }
    }

    /// A sample taken at `now` (milliseconds): a point of the machine and of each process.
    /// `share` gives a process's share of the whole machine's CPU.
    pub fn record(&mut self, sample: &Sample, now: i64, share: impl Fn(f32) -> f64) {
        self.machine
            .cpu
            .push(now, (f64::from(sample.cpu_percent) / 100.0).clamp(0.0, 1.0));
        #[allow(clippy::cast_precision_loss)]
        self.machine.memory.push(now, sample.memory_used as f64);
        self.machine.seen = now;
        if let Some(io) = &sample.io {
            self.rates.push(now, io);
        }
        for proc in &sample.procs {
            let track = self
                .procs
                .entry(proc.id())
                .or_insert_with(|| Track::new(title_of(proc), PROCESS_SPAN));
            track.cpu.push(now, share(proc.cpu_percent));
            #[allow(clippy::cast_precision_loss)]
            track.memory.push(now, proc.memory as f64);
            track.seen = now;
        }
        // A process with no point for its span is gone.
        let oldest = now - PROCESS_SPAN;
        self.procs.retain(|_, track| track.seen >= oldest);
        let procs = &self.procs;
        self.followed.retain(|id| procs.contains_key(id));
    }

    /// A process's last minute of CPU back from `now` (UnifyTerm 0.26's `trend` cell); none kept:
    /// none.
    pub fn trend(&self, id: &str, now: i64) -> Value {
        self.procs
            .get(id)
            .map_or_else(|| json!([]), |track| rules::trend(&track.cpu, now))
    }

    /// `series/list` of the chart `view`: the machine's, and, with `item` (a process's id), that
    /// process's before it; from `from` to `to`. The network's and the disks' are the machine's
    /// two each (no item: the system gives a process's network nowhere).
    pub fn series(
        &mut self,
        view: &str,
        item: Option<&str>,
        from: Option<i64>,
        to: Option<i64>,
    ) -> Value {
        let view: &'static str = match view {
            MEMORY => MEMORY,
            NETWORK => NETWORK,
            DISK => DISK,
            _ => CPU,
        };
        if view == NETWORK || view == DISK {
            let pairs = rate_series(view, self.words);
            let series: Vec<Value> = pairs
                .iter()
                .map(|(id, title, color)| {
                    let points = self
                        .rates
                        .get(id)
                        .map(|history| history.between(from, to))
                        .unwrap_or_default();
                    json!({"id": id, "title": title, "color": color, "points": points})
                })
                .collect();
            let rates = &self.rates;
            self.told.read(
                view,
                pairs.iter().map(|(id, _, _)| {
                    (
                        *id,
                        rates
                            .get(id)
                            .and_then(|history| history.last_time_until(to)),
                    )
                }),
            );
            return json!({"series": series});
        }
        self.usage(view, view, item, None, from, to, false, true)
    }

    /// `series/list` of the processes view's chart (UnifyTerm 0.23, below the table, following
    /// the row at the cursor): the process at the cursor's CPU, and the machine's after it unless
    /// `alone` (UnifyTerm 0.26: one line, on a row's rule; the machine's CPU is over the processes
    /// with its own line, and in the CPU view). Its series is given even with no point yet (one the table sampled
    /// before the charts did: titled `title`), so the points told after are drawn. Read whole
    /// each time the cursor moves: the view has what this answer gives, and no other process's.
    #[allow(clippy::too_many_arguments)]
    pub fn row_series(
        &mut self,
        view: &str,
        item: Option<&str>,
        title: Option<&str>,
        from: Option<i64>,
        to: Option<i64>,
        alone: bool,
    ) -> Value {
        self.usage(view, CPU, item, title, from, to, true, !alone)
    }

    /// `item`'s series of `kind` (CPU or memory; one with no track yet, given `unseen` as its
    /// title: no point), and the machine's after it if `machine`; what `view` has been given is
    /// kept (anew: only this).
    #[allow(clippy::too_many_arguments)]
    fn usage(
        &mut self,
        view: &str,
        kind: &str,
        item: Option<&str>,
        unseen: Option<&str>,
        from: Option<i64>,
        to: Option<i64>,
        anew: bool,
        machine: bool,
    ) -> Value {
        let mut series = Vec::new();
        let mut given = Vec::new();
        if machine {
            given.push((
                MACHINE.to_owned(),
                self.machine.of(kind).last_time_until(to),
            ));
        }
        let row = match item.and_then(|id| self.procs.get_key_value(id)) {
            Some((id, track)) => Some((
                id.clone(),
                track.title.clone(),
                track.of(kind).between(from, to),
                track.of(kind).last_time_until(to),
            )),
            None => item
                .zip(unseen)
                .map(|(id, title)| (id.to_owned(), title.to_owned(), Vec::new(), None)),
        };
        if let Some((id, title, points, newest)) = row {
            series
                .push(json!({"id": id, "title": title, "color": PROCESS_COLOR, "points": points}));
            given.push((id.clone(), newest));
            // Followed: its points are told as they come (one not recorded yet, from its first).
            self.followed.retain(|followed| *followed != id);
            self.followed.push_back(id);
            if self.followed.len() > FOLLOWED_MOST {
                self.followed.pop_front();
            }
        }
        if machine {
            series.push(
                json!({"id": MACHINE, "title": self.machine.title, "color": MACHINE_COLOR,
                               "points": self.machine.of(kind).between(from, to)}),
            );
        }
        let given = given.iter().map(|(id, last)| (id.as_str(), *last));
        if anew {
            self.told.read_anew(view, given);
        } else {
            self.told.read(view, given);
        }
        json!({"series": series})
    }

    /// What to tell (`chart/points`) each chart read: the machine's points, the network's and the
    /// disks', and the opened processes', newer than it has.
    pub fn take_pending(&mut self) -> Vec<Value> {
        let procs = &self.procs;
        let rates = &self.rates;
        let lasts: Vec<(&str, Option<i64>)> = [(MACHINE, self.machine.newest())]
            .into_iter()
            .chain(
                [DOWN, UP, READ, WRITE].map(|id| (id, rates.get(id).and_then(History::last_time))),
            )
            .chain(
                self.followed
                    .iter()
                    .filter_map(|id| procs.get(id).map(|track| (id.as_str(), track.newest()))),
            )
            .collect();
        let machine = &self.machine;
        // A series by its chart and id: each id is the machine's, a rate's or a process's.
        let history = |view: &str, id: &str| -> Option<&History> {
            if id == MACHINE {
                Some(machine.of(view))
            } else {
                rates
                    .get(id)
                    .or_else(|| procs.get(id).map(|track| track.of(view)))
            }
        };
        self.told
            .take(&lasts)
            .into_iter()
            .map(|(view, newer)| {
                let series: Vec<Value> = newer
                    .iter()
                    .filter_map(|(id, since)| {
                        history(&view, id).map(|history| {
                            json!({"id": id, "points": history.between(Some(*since), None)})
                        })
                    })
                    .collect();
                json!({"view": view, "series": series})
            })
            .collect()
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::sample::{Proc, tests_proc};

    fn sample(cpu: f32, used: u64, procs: Vec<Proc>) -> Sample {
        Sample {
            procs,
            cores: 4,
            cpu_percent: cpu,
            memory_used: used,
            memory_total: 100,
            ..Sample::default()
        }
    }

    fn proc(pid: u32, start: u64, cpu: f32, memory: u64) -> Proc {
        Proc {
            pid,
            start,
            name: "node".into(),
            cpu_percent: cpu,
            memory,
            ..tests_proc()
        }
    }

    #[test]
    fn the_machine_and_each_process_have_their_points_and_a_process_its_own_span() {
        let words = Words::of(false);
        let mut charts = Charts::new(words);
        let share = |cpu: f32| f64::from(cpu) / 400.0;
        charts.record(&sample(50.0, 10, vec![proc(7, 1, 200.0, 5)]), 1_000, share);
        charts.record(
            &sample(25.0, 20, vec![proc(7, 1, 100.0, 6), proc(8, 2, 0.0, 1)]),
            3_000,
            share,
        );
        let machine = charts.series(CPU, None, None, None);
        assert_eq!(
            machine["series"],
            json!([{"id": "machine", "title": "This machine", "color": "green",
                                               "points": [[1_000.0, 0.5], [3_000.0, 0.25]]}])
        );
        let node = charts.series(MEMORY, Some("7:1"), Some(2_000), None);
        assert_eq!(
            node["series"][0],
            json!({"id": "7:1", "title": "node (7)", "color": "blue", "points": [[3_000.0, 6.0]]})
        );
        assert_eq!(node["series"][1]["id"], "machine", "beside the machine's");
        assert_eq!(
            charts.series(CPU, Some("7:9"), None, None)["series"]
                .as_array()
                .map(Vec::len),
            Some(1),
            "another start: not it"
        );

        // Told once read: the machine's and the opened process's, each point once.
        assert!(
            charts.take_pending().is_empty(),
            "its read gave every point"
        );
        charts.record(&sample(10.0, 30, vec![proc(7, 1, 40.0, 7)]), 5_000, share);
        let told = charts.take_pending();
        assert_eq!(told.len(), 2, "both charts were read");
        assert_eq!(
            told[0]["series"],
            json!([{"id": "machine", "points": [[5_000.0, 0.1]]}]),
            "the CPU chart read 7:1 never"
        );
        assert_eq!(
            told[1]["series"],
            json!([{"id": "machine", "points": [[5_000.0, 30.0]]}, {"id": "7:1", "points": [[5_000.0, 7.0]]}]),
            "the memory chart read it"
        );
        charts.series(CPU, Some("7:1"), None, None);
        charts.record(&sample(10.0, 30, vec![proc(7, 1, 40.0, 7)]), 7_000, share);
        assert_eq!(
            charts.take_pending()[0]["series"][1],
            json!({"id": "7:1", "points": [[7_000.0, 0.1]]}),
            "40% of one core of 4"
        );

        // A process with no point for 15 minutes is let go; the machine's go back 6 hours.
        charts.record(&sample(10.0, 30, vec![]), 7_000 + PROCESS_SPAN + 1, share);
        assert_eq!(
            charts.series(CPU, Some("7:1"), None, None)["series"]
                .as_array()
                .map(Vec::len),
            Some(1)
        );
        assert_eq!(charts.machine.cpu.len(), 5);
        assert!(charts.followed.is_empty(), "nor followed");
    }

    #[test]
    fn odd_samples_and_reads_break_nothing() {
        let mut charts = Charts::new(Words::of(false));
        assert_eq!(
            charts.series(CPU, None, None, None)["series"][0]["points"],
            json!([]),
            "read before any sample"
        );
        assert_eq!(charts.take_pending(), Vec::<Value>::new());
        charts.record(
            &sample(f32::NAN, 5, vec![proc(9, 1, f32::NAN, 3)]),
            1_000,
            f64::from,
        );
        let machine = charts.series(MEMORY, Some("9:1"), None, None);
        assert_eq!(
            machine["series"].as_array().map(Vec::len),
            Some(2),
            "its memory, though its CPU was no number"
        );
        assert_eq!(
            charts.series(CPU, Some("no such"), Some(5), Some(1))["series"],
            json!([{"id": "machine", "title": "This machine", "color": "green", "points": []}])
        );
        charts.record(&sample(0.0, 0, vec![]), 2_000, f64::from);
        assert_eq!(charts.machine.memory.len(), 2, "an empty sample is a point");
    }
    fn with_io(io: Option<Io>) -> Sample {
        Sample {
            io,
            ..sample(10.0, 1, vec![proc(7, 1, 40.0, 7)])
        }
    }

    fn io(down: f64, up: f64, read: f64, write: f64) -> Io {
        Io {
            net_down: down,
            net_up: up,
            disk_read: read,
            disk_write: write,
        }
    }

    #[test]
    fn the_network_and_the_disks_are_two_series_each_told_once() {
        let mut charts = Charts::new(Words::of(false));
        charts.record(&with_io(None), 1_000, f64::from);
        charts.record(
            &with_io(Some(io(100.0, 20.0, 4_000.0, 800.0))),
            3_000,
            f64::from,
        );
        let network = charts.series(NETWORK, Some("7:1"), None, None);
        assert_eq!(
            network["series"],
            json!([{"id": "down", "title": "Down", "color": "cyan", "points": [[3_000.0, 100.0]]},
                   {"id": "up", "title": "Up", "color": "magenta", "points": [[3_000.0, 20.0]]}]),
            "no point before two readings; no process's beside it"
        );
        let disk = charts.series(DISK, None, Some(4_000), None);
        assert_eq!(disk["series"][0]["id"], "read");
        assert_eq!(disk["series"][1]["id"], "write");
        assert_eq!(disk["series"][0]["points"], json!([]), "from 4 s: none");

        charts.record(&with_io(Some(io(1.0, 2.0, 3.0, 4.0))), 5_000, f64::from);
        charts.record(&with_io(None), 7_000, f64::from);
        let told = charts.take_pending();
        let of = |view: &str| told.iter().find(|told| told["view"] == view).cloned();
        assert_eq!(
            of(NETWORK).map(|told| told["series"].clone()),
            Some(
                json!([{"id": "down", "points": [[5_000.0, 1.0]]}, {"id": "up", "points": [[5_000.0, 2.0]]}])
            ),
            "the reading with no rate is no point"
        );
        assert_eq!(
            of(DISK).map(|told| told["series"].clone()),
            Some(json!([{"id": "read", "points": [[5_000.0, 3.0]]},
                        {"id": "write", "points": [[5_000.0, 4.0]]}])),
            "read from 4 s, it has up to the newest (3 s, before its time): only what is newer"
        );
        assert!(of(CPU).is_none(), "the CPU chart was never read");
        assert_eq!(charts.take_pending(), Vec::<Value>::new(), "told once");
    }

    #[test]
    fn a_row_the_charts_have_not_seen_yet_is_given_and_told_from_its_first_point() {
        let mut charts = Charts::new(Words::of(false));
        charts.record(&sample(10.0, 1, vec![]), 1_000, f64::from);
        // The table sampled process 7 before the charts did: listed with no point.
        let answer = charts.row_series(
            "processes",
            Some("7:1"),
            Some("node (7)"),
            None,
            None,
            false,
        );
        assert_eq!(
            answer["series"][0],
            json!({"id": "7:1", "title": "node (7)", "color": "blue", "points": []})
        );
        assert_eq!(answer["series"][1]["id"], "machine");
        charts.record(
            &sample(20.0, 1, vec![proc(7, 1, 40.0, 5)]),
            3_000,
            f64::from,
        );
        let told = charts.take_pending();
        assert_eq!(
            told,
            [json!({"view": "processes", "series": [
                {"id": "machine", "points": [[3_000.0, 0.2]]},
                {"id": "7:1", "points": [[3_000.0, 40.0]]}
            ]})],
            "its first point told as it comes"
        );
        // Not a process at all, or no title given: the machine's only.
        let none = charts.row_series("processes", Some("9:9"), None, None, None, false);
        assert_eq!(none["series"].as_array().map(Vec::len), Some(1));
    }

    #[test]
    fn a_row_alone_is_its_process_only_and_only_it_is_told() {
        let mut charts = Charts::new(Words::of(false));
        charts.record(
            &sample(10.0, 1, vec![proc(7, 1, 40.0, 5)]),
            1_000,
            f64::from,
        );
        let answer = charts.row_series("processes", Some("7:1"), None, None, None, true);
        assert_eq!(
            answer["series"],
            json!([{"id": "7:1", "title": "node (7)", "color": "blue", "points": [[1_000.0, 40.0]]}])
        );
        charts.record(
            &sample(20.0, 1, vec![proc(7, 1, 30.0, 5)]),
            3_000,
            f64::from,
        );
        assert_eq!(
            charts.take_pending(),
            [json!({"view": "processes", "series": [{"id": "7:1", "points": [[3_000.0, 30.0]]}]})],
            "the machine's points not told to it"
        );
        // Not a process: nothing.
        let none = charts.row_series("processes", Some("9:9"), None, None, None, true);
        assert_eq!(none["series"], json!([]));
    }

    #[test]
    fn nothing_is_told_before_a_chart_is_read() {
        let mut charts = Charts::new(Words::of(true));
        charts.record(&sample(10.0, 1, vec![]), 1_000, f64::from);
        assert_eq!(charts.take_pending(), Vec::<Value>::new());
        assert_eq!(
            charts.series(CPU, None, None, None)["series"][0]["title"],
            "整台机器"
        );
    }
}
