//! The containers' CPU and memory over time, for UnifyTerm 0.16's charts: a point every
//! [`EVERY`] at most for each container, from what `docker stats` says, kept [`SPAN`]; a mark
//! where a container was seen to start, stop or restart. Nothing is kept in a file: the history
//! begins when the plugin does (docker keeps none).

use std::collections::{HashMap, VecDeque};

use serde_json::{Value, json};
use ut_plugin_kit::rules;
use ut_plugin_kit::series::{History, Told, color_for};
use ut_plugin_kit::text::one_line;

use crate::engine::Container;
use crate::words::Words;

pub const CPU: &str = "cpu";
pub const MEMORY: &str = "memory";
/// How long the points and marks are kept: the longest range offered.
pub const SPAN: i64 = 6 * 3_600_000;
/// The least time between two points of a container.
pub const EVERY: i64 = 2_000;
/// The most marks kept, the newest: a container restarting again and again (each read sees one)
/// would otherwise leave thousands within the span.
pub const MARKS_MOST: usize = 1000;
/// The ranges offered, as UnifyTerm writes them.
const RANGES: [&str; 3] = ["15m", "1h", "6h"];

/// A container's points, and its name as last seen (it stays when the container is gone).
#[derive(Debug, Clone)]
struct Track {
    title: String,
    cpu: History,
    memory: History,
}

impl Track {
    fn history(&self, view: &str) -> &History {
        if view == MEMORY {
            &self.memory
        } else {
            &self.cpu
        }
    }
}

/// A moment a container was seen to change.
#[derive(Debug, Clone, PartialEq)]
struct Mark {
    at: i64,
    /// Whose (short id).
    id: String,
    text: String,
    color: &'static str,
}

/// Every container's points and marks, and what each chart has been told.
#[derive(Debug, Default)]
pub struct Charts {
    tracks: HashMap<String, Track>,
    marks: VecDeque<Mark>,
    told: Told,
    /// The containers have been read once: what changes from then on is marked.
    seen: bool,
}

/// The containers view's chart (UnifyTerm 0.23, below the table): the container at the cursor's
/// CPU, as the CPU chart draws it.
pub fn row_chart(words: &Words) -> Value {
    json!({"type": "line", "x": {"kind": "time"},
           "y": {"kind": "share", "title": words.cpu, "min": 0, "max": 1},
           "ranges": RANGES})
}

/// The chart views of the manifest.
pub fn views(words: &Words) -> [Value; 2] {
    [
        json!({"id": CPU, "kind": "chart", "title": words.cpu, "place": "side",
               "chart": {"type": "line", "x": {"kind": "time"},
                         "y": {"kind": "share", "title": words.cpu, "min": 0, "max": 1},
                         "ranges": RANGES}}),
        json!({"id": MEMORY, "kind": "chart", "title": words.memory,
               "chart": {"type": "area", "stacked": true, "x": {"kind": "time"},
                         "y": {"kind": "bytes", "title": words.memory},
                         "ranges": RANGES}}),
    ]
}

impl Charts {
    /// A container's usage at `now` (milliseconds): kept when [`EVERY`] has passed since its last
    /// point. `share` is of the whole engine. True when it is the container's first: a chart read
    /// before has no series for it, and is to be read again.
    pub fn record(&mut self, id: &str, now: i64, share: f64, memory: u64) -> bool {
        let new = !self.tracks.contains_key(id);
        let track = self.tracks.entry(id.to_owned()).or_insert_with(|| Track {
            title: String::new(),
            cpu: History::new(SPAN),
            memory: History::new(SPAN),
        });
        if track.cpu.last_time().is_some_and(|last| now - last < EVERY) {
            return false;
        }
        #[allow(clippy::cast_precision_loss)]
        let memory = memory as f64;
        track.cpu.push(now, share);
        track.memory.push(now, memory);
        new
    }

    /// A container's last minute of CPU back from `now` (UnifyTerm 0.26's `trend` cell), by its
    /// short id; none kept: none.
    pub fn trend(&self, id: &str, now: i64) -> Value {
        self.tracks
            .get(id)
            .map_or_else(|| json!([]), |track| rules::trend(&track.cpu, now))
    }

    /// Marks what changed between two reads of the containers: one started (or made and started),
    /// one stopped (or removed while running), one restarted (running both times, started again
    /// between). The first read marks nothing: what was before it is not known.
    pub fn notice(&mut self, before: &[Container], after: &[Container], now: i64, words: &Words) {
        if !std::mem::replace(&mut self.seen, true) {
            return;
        }
        let mut mark = |container: &Container, what: &str, color: &'static str, at: i64| {
            self.marks.push_back(Mark {
                at,
                id: container.short_id().to_owned(),
                text: format!("{} {what}", one_line(&container.name)),
                color,
            });
            if self.marks.len() > MARKS_MOST {
                self.marks.pop_front();
            }
        };
        for container in after {
            let was = before.iter().find(|old| old.id == container.id);
            let started_at = if container.started > 0 {
                container.started
            } else {
                now
            };
            match (was, container.running()) {
                (None, true) => mark(container, words.mark_started, "green", started_at),
                (Some(was), true) if !was.running() => {
                    mark(container, words.mark_started, "green", started_at);
                }
                (Some(was), true) if container.started > was.started => {
                    mark(container, words.mark_restarted, "yellow", started_at);
                }
                (Some(was), false) if was.running() => {
                    mark(container, words.mark_stopped, "red", now);
                }
                _ => {}
            }
        }
        for gone in before
            .iter()
            .filter(|old| old.running() && !after.iter().any(|container| container.id == old.id))
        {
            mark(gone, words.mark_stopped, "red", now);
        }
    }
    /// Lets go of what is older than [`SPAN`]: marks, and the containers with no point since.
    pub fn forget_old(&mut self, now: i64) {
        let oldest = now - SPAN;
        self.marks.retain(|mark| mark.at >= oldest);
        self.tracks
            .retain(|_, track| track.cpu.last_time().is_some_and(|last| last >= oldest));
    }

    /// Each container's name, as a read of them gives it. True when a series' name is new or
    /// changed: the charts read are to be read again.
    pub fn name(&mut self, containers: &[Container]) -> bool {
        let mut renamed = false;
        for container in containers {
            if let Some(track) = self.tracks.get_mut(container.short_id()) {
                let name = one_line(&container.name);
                if track.title != name {
                    track.title = name;
                    renamed = true;
                }
            }
        }
        renamed
    }

    /// `series/list` of the chart `view`: every container's series, or only `item`'s (its id or
    /// short id), from `from` to `to`; marks in that time.
    pub fn series(
        &mut self,
        view: &str,
        item: Option<&str>,
        from: Option<i64>,
        to: Option<i64>,
    ) -> Value {
        let view: &'static str = if view == MEMORY { MEMORY } else { CPU };
        let wanted = item.map(|item| item.get(..12).unwrap_or(item));
        let mut ids: Vec<&String> = self
            .tracks
            .keys()
            .filter(|id| wanted.is_none_or(|wanted| wanted == id.as_str()))
            .collect();
        // By name, so the order stays put.
        ids.sort_by_key(|id| (self.tracks[*id].title.clone(), (*id).clone()));
        let tracks = &self.tracks;
        self.told.read(
            view,
            ids.iter()
                .map(|id| (id.as_str(), tracks[*id].history(view).last_time_until(to))),
        );
        let series: Vec<Value> = ids
            .iter()
            .filter_map(|id| {
                let track = &self.tracks[*id];
                let points = track.history(view).between(from, to);
                let title = if track.title.is_empty() {
                    id.as_str()
                } else {
                    track.title.as_str()
                };
                (!points.is_empty()).then(
                    || json!({"id": id, "title": title, "color": color_for(id), "points": points}),
                )
            })
            .collect();
        let marks = self.marks_of(|id| wanted.is_none_or(|wanted| wanted == id), from, to);
        json!({"series": series, "marks": marks})
    }

    /// `series/list` of the containers view's chart (UnifyTerm 0.23, below the table, following
    /// the row at the cursor): the CPU of the containers of that row (a container's row: it; a
    /// Compose project's, 0.25: each of its containers), each `(id, name)`. Each is given even with
    /// no point yet (one never seen running: named `name`, as the containers' list has it), so the
    /// points told after are drawn. Read whole each time the cursor moves: the view has these
    /// series, and no other's.
    pub fn row_series(
        &mut self,
        view: &str,
        rows: &[(&str, Option<&str>)],
        from: Option<i64>,
        to: Option<i64>,
    ) -> Value {
        let mut series = Vec::new();
        let mut read: Vec<(String, Option<i64>)> = Vec::new();
        for &(item, name) in rows {
            let id = item.get(..12).unwrap_or(item).to_owned();
            if read.iter().any(|(seen, _)| *seen == id) {
                continue;
            }
            let named = |title: &str| -> String {
                if title.is_empty() {
                    name.map_or_else(|| id.clone(), one_line)
                } else {
                    title.to_owned()
                }
            };
            let (title, points, newest) = match self.tracks.get(&id) {
                Some(track) => (
                    named(&track.title),
                    track.cpu.between(from, to),
                    track.cpu.last_time_until(to),
                ),
                None => (named(""), Vec::new(), None),
            };
            series
                .push(json!({"id": id, "title": title, "color": color_for(&id), "points": points}));
            read.push((id, newest));
        }
        self.told
            .read_anew(view, read.iter().map(|(id, newest)| (id.as_str(), *newest)));
        let ids: Vec<&str> = read.iter().map(|(id, _)| id.as_str()).collect();
        json!({"series": series, "marks": self.marks_of(|id| ids.contains(&id), from, to)})
    }

    /// The marks of the containers `wanted` from `from` to `to`.
    fn marks_of(
        &self,
        wanted: impl Fn(&str) -> bool,
        from: Option<i64>,
        to: Option<i64>,
    ) -> Vec<Value> {
        self.marks
            .iter()
            .filter(|mark| wanted(&mark.id))
            .filter(|mark| {
                from.is_none_or(|from| mark.at >= from) && to.is_none_or(|to| mark.at <= to)
            })
            .map(|mark| json!({"x": mark.at, "text": mark.text, "color": mark.color}))
            .collect()
    }

    /// What to tell (`chart/points`) each chart read: each container's points newer than it has.
    pub fn take_pending(&mut self) -> Vec<Value> {
        let mut lasts: Vec<(&str, Option<i64>)> = self
            .tracks
            .iter()
            .map(|(id, track)| (id.as_str(), track.cpu.last_time()))
            .collect();
        lasts.sort_unstable();
        let tracks = &self.tracks;
        self.told
            .take(&lasts)
            .into_iter()
            .map(|(view, newer)| {
                let series: Vec<Value> = newer
                    .iter()
                    .map(|(id, since)| {
                        json!({"id": id, "points": tracks[id].history(&view).between(Some(*since), None)})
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

    fn container(id: &str, name: &str, state: &str, started: i64) -> Container {
        Container {
            id: id.repeat(12),
            name: name.into(),
            state: state.into(),
            started,
            ..Container::default()
        }
    }

    #[test]
    fn points_come_two_seconds_apart_and_are_told_once_read() {
        let mut charts = Charts::default();
        let _ = charts.record("aaaaaaaaaaaa", 10_000, 0.5, 100);
        let _ = charts.record("aaaaaaaaaaaa", 11_000, 0.9, 900);
        let _ = charts.record("aaaaaaaaaaaa", 12_000, 0.25, 200);
        assert!(
            charts.take_pending().is_empty(),
            "no chart read yet: nothing told"
        );
        assert!(
            charts.name(&[container("a", "web", "running", 1)]),
            "named: read again"
        );
        assert!(
            !charts.name(&[container("a", "web", "running", 1)]),
            "the same name: not"
        );
        let cpu = charts.series(CPU, None, None, None);
        assert_eq!(
            cpu["series"][0]["points"],
            json!([[10_000.0, 0.5], [12_000.0, 0.25]])
        );
        assert_eq!(cpu["series"][0]["title"], "web");
        assert_eq!(cpu["series"][0]["color"], color_for("aaaaaaaaaaaa"));
        let _ = charts.record("aaaaaaaaaaaa", 14_000, 0.75, 300);
        let told = charts.take_pending();
        assert_eq!(told.len(), 1, "only the chart read");
        assert_eq!(told[0]["view"], "cpu");
        assert_eq!(
            told[0]["series"][0]["points"],
            json!([[14_000.0, 0.75]]),
            "only what is newer than its read"
        );
        assert_eq!(
            charts.take_pending(),
            Vec::<Value>::new(),
            "each point once"
        );
        let memory = charts.series(MEMORY, Some(&"a".repeat(64)), Some(12_000), None);
        assert_eq!(
            memory["series"][0]["points"],
            json!([[12_000.0, 200.0], [14_000.0, 300.0]]),
            "by its whole id too, from a time"
        );
        assert_eq!(
            charts.series(CPU, Some("bbbbbbbbbbbb"), None, None)["series"],
            json!([])
        );
    }

    #[test]
    fn a_first_read_with_no_container_still_marks_the_first_one_started() {
        let words = Words::of(true);
        let mut charts = Charts::default();
        charts.notice(&[], &[], 1_000, words);
        charts.notice(
            &[],
            &[container("a", "web", "running", 1_500)],
            2_000,
            words,
        );
        let marks = charts.series(CPU, None, None, None)["marks"].clone();
        assert_eq!(
            marks,
            json!([{"x": 1_500, "text": "web 启动", "color": "green"}])
        );
    }

    #[test]
    fn a_container_restarting_again_and_again_leaves_the_newest_marks() {
        let words = Words::of(false);
        let mut charts = Charts::default();
        let most = i64::try_from(MARKS_MOST).expect("small");
        let mut before = vec![container("a", "loop", "running", 1)];
        charts.notice(&[], &before, 0, words);
        for read in 2..(most + 50) {
            let after = vec![container("a", "loop", "running", read)];
            charts.notice(&before, &after, read, words);
            before = after;
        }
        let marks = charts.series(CPU, None, None, None)["marks"].clone();
        let marks = marks.as_array().expect("marks");
        assert_eq!(marks.len(), MARKS_MOST);
        assert_eq!(
            marks.last().map(|mark| mark["x"].clone()),
            Some(json!(most + 49)),
            "the newest kept"
        );
    }
    #[test]
    fn odd_reads_give_nothing_and_break_nothing() {
        let mut charts = Charts::default();
        assert_eq!(
            charts.series(CPU, None, None, None),
            json!({"series": [], "marks": []}),
            "read before any point"
        );
        assert!(
            charts.record("aaaaaaaaaaaa", 5_000, 0.5, 1),
            "its first point: read again"
        );
        assert_eq!(
            charts.take_pending(),
            Vec::<Value>::new(),
            "a series the chart has not read is not told"
        );
        assert!(!charts.record("aaaaaaaaaaaa", 7_000, 0.5, 1));
        assert_eq!(
            charts.series(CPU, None, Some(9_000), Some(1_000))["series"],
            json!([]),
            "from after to"
        );
        assert_eq!(
            charts.series(MEMORY, Some(""), None, None)["series"],
            json!([]),
            "an empty item names none"
        );
        assert_eq!(
            charts.series(MEMORY, Some("日本"), None, None)["series"],
            json!([]),
            "shorter than an id"
        );
        assert!(
            !charts.record("aaaaaaaaaaaa", 6_000, 0.5, 1),
            "back in time: not taken"
        );
        assert_eq!(
            charts.series(CPU, None, None, None)["series"][0]["points"],
            json!([[5_000.0, 0.5], [7_000.0, 0.5]])
        );
        charts.forget_old(i64::MAX);
        assert_eq!(
            charts.series(CPU, None, None, None)["series"],
            json!([]),
            "at the end of time: all let go"
        );
    }
    #[test]
    fn the_same_input_gives_the_same_answer_byte_for_byte() {
        let words = Words::of(false);
        let build = || {
            let mut charts = Charts::default();
            let first: Vec<Container> = (0..20)
                .map(|i| container(&format!("{:x}", i % 16), &format!("c{i}"), "running", 1))
                .collect();
            charts.notice(&[], &first, 0, words);
            for (i, container) in first.iter().enumerate() {
                let _ = charts.record(
                    container.short_id(),
                    1_000 + i64::try_from(i).expect("small"),
                    0.1,
                    7,
                );
            }
            let _ = charts.name(&first);
            let read = (
                charts.series(CPU, None, None, None),
                charts.series(MEMORY, None, None, None),
            );
            for container in &first {
                let _ = charts.record(container.short_id(), 9_000, 0.2, 8);
            }
            (read, charts.take_pending())
        };
        let once = serde_json::to_string(&build()).expect("json");
        for _ in 0..5 {
            assert_eq!(serde_json::to_string(&build()).expect("json"), once);
        }
    }
    #[test]
    fn a_container_gone_keeps_its_name() {
        let mut charts = Charts::default();
        let _ = charts.record("aaaaaaaaaaaa", 1_000, 0.1, 1);
        assert!(charts.name(&[container("a", "web\nx", "running", 1)]));
        assert_eq!(
            charts.series(CPU, None, None, None)["series"][0]["title"],
            "web x"
        );
        assert!(!charts.name(&[]), "gone: nothing to name");
        assert_eq!(
            charts.series(CPU, None, None, None)["series"][0]["title"],
            "web x",
            "gone since"
        );
        let mut unnamed = Charts::default();
        let _ = unnamed.record("bbbbbbbbbbbb", 1_000, 0.1, 1);
        assert_eq!(
            unnamed.series(CPU, None, None, None)["series"][0]["title"],
            "bbbbbbbbbbbb",
            "never named: its id"
        );
    }

    #[test]
    fn changes_are_marked_and_old_ones_forgotten() {
        let words = Words::of(false);
        let mut charts = Charts::default();
        let first = [
            container("a", "web", "running", 1_000),
            container("b", "db", "exited", 0),
            container("c", "job", "running", 1_000),
        ];
        charts.notice(&[], &first, 5_000, words);
        let later = [
            container("a", "web", "running", 6_000),
            container("b", "db", "running", 7_000),
            container("c", "job", "exited", 1_000),
        ];
        charts.notice(&first, &later, 8_000, words);
        let marks = charts.series(CPU, None, None, None)["marks"].clone();
        assert_eq!(
            marks,
            json!([{"x": 6_000, "text": "web restarted", "color": "yellow"},
                   {"x": 7_000, "text": "db started", "color": "green"},
                   {"x": 8_000, "text": "job stopped", "color": "red"}])
        );
        // Made and started, or removed while running: marked too; one removed stopped is not.
        let made = [
            container("a", "web", "running", 6_000),
            container("b", "db", "running", 7_000),
            container("d", "new", "running", 9_500),
        ];
        charts.notice(&later, &made, 10_000, words);
        let gone = [container("d", "new", "running", 9_500)];
        charts.notice(&made, &gone, 11_000, words);
        let texts: Vec<String> = charts.series(CPU, None, Some(9_000), None)["marks"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|mark| {
                format!(
                    "{} {}",
                    mark["x"],
                    mark["text"].as_str().unwrap_or_default()
                )
            })
            .collect();
        assert_eq!(
            texts,
            ["9500 new started", "11000 web stopped", "11000 db stopped"]
        );
        let web = charts.series(CPU, Some("aaaaaaaaaaaa"), Some(0), Some(9_000))["marks"].clone();
        assert_eq!(web.as_array().map(Vec::len), Some(1), "an item's own marks");
        // Below the table (0.23): the row's own marks, its series named though it has no point.
        let row = charts.row_series(
            "containers",
            &[(&"b".repeat(64), Some("db"))],
            Some(0),
            Some(9_000),
        );
        assert_eq!(
            row,
            json!({"series": [{"id": "bbbbbbbbbbbb", "title": "db", "color": color_for("bbbbbbbbbbbb"),
                               "points": []}],
                   "marks": [{"x": 7_000, "text": "db started", "color": "green"}]})
        );
        assert_eq!(
            charts.row_series("containers", &[], None, None),
            json!({"series": [], "marks": []}),
            "no row: nothing"
        );
        assert_eq!(
            charts.row_series(
                "containers",
                &[("bbbbbbbbbbbb", None)],
                Some(0),
                Some(9_000)
            )["series"][0]["id"],
            "bbbbbbbbbbbb",
            "a short id: the same series (named by the name given; none given, by its id)"
        );
        assert_eq!(
            charts.row_series("containers", &[("zz", None)], None, None)["series"][0],
            json!({"id": "zz", "title": "zz", "color": color_for("zz"), "points": []}),
            "an id it never saw and no name: by its id"
        );
        let _ = charts.record("aaaaaaaaaaaa", 9_000, 0.1, 1);
        charts.forget_old(11_000 + SPAN + 1);
        assert_eq!(
            charts.series(CPU, None, None, None),
            json!({"series": [], "marks": []})
        );
    }

    #[test]
    fn a_compose_project_s_row_charts_each_of_its_containers_with_their_marks() {
        let words = Words::of(false);
        let mut charts = Charts::default();
        let first = [
            container("a", "web", "running", 1_000),
            container("b", "db", "exited", 0),
            container("c", "job", "running", 1_000),
        ];
        charts.notice(&[], &first, 5_000, words);
        let later = [
            container("a", "web", "running", 6_000),
            container("b", "db", "running", 7_000),
            container("c", "job", "exited", 1_000),
        ];
        charts.notice(&first, &later, 8_000, words);
        // Each container once (by its id, short or not), with the marks of each, no other's.
        let project = charts.row_series(
            "containers",
            &[
                (&"b".repeat(64), Some("db")),
                ("aaaaaaaaaaaa", Some("web")),
                ("bbbbbbbbbbbb", None),
            ],
            None,
            None,
        );
        let ids: Vec<&str> = project["series"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|series| series["id"].as_str())
            .collect();
        assert_eq!(ids, ["bbbbbbbbbbbb", "aaaaaaaaaaaa"]);
        assert_eq!(
            project["marks"],
            json!([{"x": 6_000, "text": "web restarted", "color": "yellow"},
                   {"x": 7_000, "text": "db started", "color": "green"}]),
            "theirs, not job's (stopped at 8000)"
        );
    }
}
