//! The machine's CPU and memory over time, and each process's, for UnifyTerm 0.16's charts: a
//! point at each sample (every `refresh_seconds`), the machine's kept [`MACHINE_SPAN`], each
//! process's [`PROCESS_SPAN`]: 32 bytes a sample a process, so 400 processes every 2 s take about
//! 6 MB, where 6 hours each would take about 140 MB. Nothing
//! is kept in a file: the history begins when the plugin does (the system keeps none).

use std::collections::{HashMap, VecDeque};

use serde_json::{Value, json};
use ut_plugin_kit::series::{History, Told};
use ut_plugin_kit::text::one_line;

use crate::sample::Sample;
use crate::words::Words;

pub const CPU: &str = "cpu";
pub const MEMORY: &str = "memory";
/// The machine's series' id.
pub const MACHINE: &str = "machine";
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

/// The machine's points and every process's.
#[derive(Debug)]
pub struct Charts {
    machine: Track,
    /// By the process's id (pid and start).
    procs: HashMap<String, Track>,
    /// The processes whose charts were opened, the newest last.
    followed: VecDeque<String>,
    /// What each chart read has been told.
    told: Told,
}

/// The chart views of the manifest.
pub fn views(words: &Words) -> [Value; 2] {
    let ranges = ["15m", "1h", "6h"];
    [
        json!({"id": CPU, "kind": "chart", "title": words.cpu, "place": "side",
               "chart": {"type": "line", "x": {"kind": "time"},
                         "y": {"kind": "share", "title": words.cpu, "min": 0, "max": 1},
                         "ranges": ranges}}),
        json!({"id": MEMORY, "kind": "chart", "title": words.memory,
               "chart": {"type": "line", "x": {"kind": "time"},
                         "y": {"kind": "bytes", "title": words.memory_used, "min": 0},
                         "ranges": ranges}}),
    ]
}

impl Charts {
    pub fn new(words: &Words) -> Self {
        Self {
            machine: Track::new(words.machine.to_owned(), MACHINE_SPAN),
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
        for proc in &sample.procs {
            let track = self.procs.entry(proc.id()).or_insert_with(|| {
                Track::new(
                    format!("{} ({})", one_line(&proc.name), proc.pid),
                    PROCESS_SPAN,
                )
            });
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

    /// `series/list` of the chart `view`: the machine's, and, with `item` (a process's id), that
    /// process's before it; from `from` to `to`.
    pub fn series(
        &mut self,
        view: &str,
        item: Option<&str>,
        from: Option<i64>,
        to: Option<i64>,
    ) -> Value {
        let view: &'static str = if view == MEMORY { MEMORY } else { CPU };
        let mut series = Vec::new();
        let mut given = vec![(
            MACHINE.to_owned(),
            self.machine.of(view).last_time_until(to),
        )];
        if let Some((id, track)) = item.and_then(|id| self.procs.get_key_value(id)) {
            series.push(
                json!({"id": id, "title": track.title, "color": PROCESS_COLOR,
                               "points": track.of(view).between(from, to)}),
            );
            given.push((id.clone(), track.of(view).last_time_until(to)));
            let id = id.clone();
            self.followed.retain(|followed| *followed != id);
            self.followed.push_back(id);
            if self.followed.len() > FOLLOWED_MOST {
                self.followed.pop_front();
            }
        }
        series.push(
            json!({"id": MACHINE, "title": self.machine.title, "color": MACHINE_COLOR,
                           "points": self.machine.of(view).between(from, to)}),
        );
        self.told
            .read(view, given.iter().map(|(id, last)| (id.as_str(), *last)));
        json!({"series": series})
    }

    /// What to tell (`chart/points`) each chart read: the machine's points and the opened
    /// processes', newer than it has.
    pub fn take_pending(&mut self) -> Vec<Value> {
        let procs = &self.procs;
        let lasts: Vec<(&str, Option<i64>)> = [(MACHINE, self.machine.newest())]
            .into_iter()
            .chain(
                self.followed
                    .iter()
                    .filter_map(|id| procs.get(id).map(|track| (id.as_str(), track.newest()))),
            )
            .collect();
        let machine = &self.machine;
        self.told
            .take(&lasts)
            .into_iter()
            .map(|(view, newer)| {
                let series: Vec<Value> = newer
                    .iter()
                    .filter_map(|(id, since)| {
                        let track = if id == MACHINE {
                            Some(machine)
                        } else {
                            procs.get(id)
                        };
                        track.map(|track| {
                            json!({"id": id, "points": track.of(&view).between(Some(*since), None)})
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
