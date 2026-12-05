//! Each container's states over the last hour, for UnifyTerm 0.26's timeline (plan 20.5): from the
//! engine's events (`docker events`: every one it still keeps first, then each as it comes), and,
//! for a container they say nothing of, from what the last read of the containers says.
//!
//! Before a container's first event, its state is the one that event says it left (a `die` was
//! running before it), back to the first event the engine still kept: the engine keeps only its
//! latest events, of every kind (Docker's documents say 256; Docker 27.5.1 kept all of 312), so a
//! busy one's reach back can be shorter than the hour, and nothing is drawn before it. A change the events missed (their program ended and was started again, the daemon
//! restarted) is put right by the reads: a container they disagree with two reads in a row takes
//! the read's state, from the time the read gives (its last start or end) when it is the newer.

use std::collections::hash_map::Entry;
use std::collections::{HashMap, VecDeque};

use serde_json::{Value, json};
use ut_plugin_kit::text::one_line;

use crate::engine::Container;
use crate::words::Words;

pub const VIEW: &str = "timeline";
/// The rule of the states' colors, by this name in the manifest.
pub const RULE: &str = "container_state";
/// How far back the timeline goes, milliseconds.
pub const WINDOW: i64 = 3_600_000;
/// The most segments of a container kept, the newest (UnifyTerm draws 500 a row).
const SEGMENTS_MOST: usize = 500;
/// The most rows given (UnifyTerm draws 2000).
const ROWS_MOST: usize = 2000;
/// The exit codes of a container stopped on purpose: Ctrl-C (SIGINT), `docker kill` and
/// `docker rm -f` (SIGKILL; Docker 27 tells no `kill` before the `die` of `rm -f`), `docker stop`
/// (SIGTERM). Any other but 0 is a failure; so is an end out of memory.
const STOPPED_CODES: [i64; 4] = [0, 130, 137, 143];

/// A container's state on the timeline.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Created,
    Stopped,
    Running,
    Paused,
    Unhealthy,
    Failed,
}

impl State {
    /// From the least pressing to the most: a Compose project's row is drawn in the most pressing
    /// of its containers' at each moment.
    pub const ALL: [Self; 6] = [
        Self::Created,
        Self::Stopped,
        Self::Running,
        Self::Paused,
        Self::Unhealthy,
        Self::Failed,
    ];

    /// Its word, the one the table's state column uses for it.
    pub fn word(self, words: &Words) -> &'static str {
        match self {
            Self::Created => words.created,
            Self::Stopped => words.exited,
            Self::Running => words.running,
            Self::Paused => words.paused,
            Self::Unhealthy => words.unhealthy,
            Self::Failed => words.failed,
        }
    }

    /// Its color: as the table's state column draws it (unhealthy red, running green), stopped
    /// and paused apart (the table draws neither).
    const fn color(self) -> &'static str {
        match self {
            Self::Created | Self::Stopped => "faint",
            Self::Running => "green",
            Self::Paused => "blue",
            Self::Unhealthy | Self::Failed => "red",
        }
    }

    /// Its processes are there (running, or paused).
    pub const fn alive(self) -> bool {
        matches!(self, Self::Running | Self::Paused | Self::Unhealthy)
    }

    /// Running, as the table's filters say it (a paused one is not).
    pub const fn running(self) -> bool {
        matches!(self, Self::Running | Self::Unhealthy)
    }
}

/// The manifest's rule of the states (plan 20.1 `states`), in [`State::ALL`]'s order.
pub fn rule(words: &Words) -> Value {
    let states: Vec<Value> = State::ALL
        .iter()
        .map(|state| json!({"state": state.word(words), "color": state.color()}))
        .collect();
    json!({ "states": states })
}

/// The state a container's end leaves it in.
fn ended(code: i64, oom: bool) -> State {
    if oom || !STOPPED_CODES.contains(&code) {
        State::Failed
    } else {
        State::Stopped
    }
}

/// A container's state, as a read of it says.
pub fn state_of(container: &Container) -> State {
    match container.state.as_str() {
        "running" if container.health.as_deref() == Some("unhealthy") => State::Unhealthy,
        "running" => State::Running,
        "paused" => State::Paused,
        "created" => State::Created,
        "dead" => State::Failed,
        _ => ended(container.exit_code, container.oom),
    }
}

/// A stretch of time in one state; no end: it goes on.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Segment {
    start: i64,
    end: Option<i64>,
    state: State,
}

/// What the events said of a container.
#[derive(Debug, Clone, Default)]
struct Track {
    name: String,
    project: Option<String>,
    segments: VecDeque<Segment>,
    /// Its health check's last word was "unhealthy" (it is again once unpaused).
    unhealthy: bool,
    /// It ran out of memory: its `die` is a failure.
    oom: bool,
    /// Removed: its last segment has ended.
    gone: bool,
}

impl Track {
    fn now(&self) -> Option<State> {
        if self.gone {
            None
        } else {
            self.segments.back().map(|segment| segment.state)
        }
    }

    fn last_start(&self) -> i64 {
        self.segments
            .back()
            .map_or(i64::MIN, |segment| segment.start)
    }

    /// In `state` from `at` (not before the last change). True when that is a change.
    fn change(&mut self, at: i64, state: State) -> bool {
        if self.gone {
            return false;
        }
        let at = match self.segments.back_mut() {
            Some(last) if last.state == state => return false,
            Some(last) => {
                let at = at.max(last.start);
                last.end = Some(at);
                at
            }
            None => at,
        };
        self.segments.push_back(Segment {
            start: at,
            end: None,
            state,
        });
        while self.segments.len() > SEGMENTS_MOST {
            self.segments.pop_front();
        }
        true
    }

    /// Removed at `at`.
    fn end(&mut self, at: i64) -> bool {
        if std::mem::replace(&mut self.gone, true) {
            return false;
        }
        if let Some(last) = self.segments.back_mut() {
            last.end = Some(at.max(last.start));
        }
        true
    }
}

/// An event of the engine, as `docker events --format "{{json .}}"` writes it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Event {
    /// When, in nanoseconds.
    pub nano: i64,
    /// Of a container. Another kind's (an image's, a network's) only marks where the events begin.
    pub container: bool,
    pub id: String,
    /// `start`, `die`, `health_status: unhealthy`, …
    pub action: String,
    pub name: Option<String>,
    pub project: Option<String>,
    /// A `die`'s exit code.
    pub exit: Option<i64>,
}

impl Event {
    const fn at(&self) -> i64 {
        self.nano.div_euclid(1_000_000)
    }
}

/// A line of `docker events --format "{{json .}}"`; none when it is not one.
pub fn event(line: &str) -> Option<Event> {
    let json: Value = serde_json::Deserializer::from_str(&line[line.find('{')?..])
        .into_iter::<Value>()
        .next()?
        .ok()?;
    let nano = json.get("timeNano").and_then(Value::as_i64).or_else(|| {
        json.get("time")
            .and_then(Value::as_i64)
            .map(|seconds| seconds.saturating_mul(1_000_000_000))
    })?;
    let attribute = |key: &str| {
        json.pointer("/Actor/Attributes")
            .and_then(|attributes| attributes.get(key))
            .and_then(Value::as_str)
    };
    Some(Event {
        nano,
        container: json.get("Type").and_then(Value::as_str) == Some("container"),
        id: json
            .pointer("/Actor/ID")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned(),
        action: json
            .get("Action")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned(),
        name: attribute("name").map(one_line),
        // As the containers' read keeps it: on one line, a blank one none.
        project: attribute("com.docker.compose.project")
            .map(|project| one_line(project).trim().to_owned())
            .filter(|project| !project.is_empty()),
        exit: attribute("exitCode").and_then(|code| code.trim().parse().ok()),
    })
}

/// The containers' states as the events and the reads tell them.
#[derive(Debug, Default)]
pub struct Timeline {
    /// By full id.
    tracks: HashMap<String, Track>,
    /// The time of the first event the engine gave: what came before it is not known.
    origin: Option<i64>,
    /// The newest event taken (nanoseconds), and those taken at that very time: `--since` gives
    /// it again when the events are followed anew.
    newest: i64,
    at_newest: Vec<(String, String)>,
    /// The containers the last read disagreed with, and when it first did.
    doubted: HashMap<String, i64>,
}

/// A row before it is given: whose, and its segments from the window's start.
struct Drawn {
    id: String,
    name: String,
    project: Option<String>,
    segments: Vec<Segment>,
    /// Running now, as the table's filters say it.
    running: bool,
}

impl Timeline {
    /// Where `docker events` begins again: at the newest event taken (it is given again, and
    /// passed over), else at every one the engine keeps.
    pub fn since(&self) -> String {
        if self.origin.is_none() {
            return "0".to_owned();
        }
        format!(
            "{}.{:09}",
            self.newest.div_euclid(1_000_000_000),
            self.newest.rem_euclid(1_000_000_000)
        )
    }

    /// Takes an event (each once, in time order). True when a container's row changed.
    pub fn take(&mut self, event: &Event) -> bool {
        let key = (event.id.clone(), event.action.clone());
        if self.origin.is_some()
            && (event.nano < self.newest
                || (event.nano == self.newest && self.at_newest.contains(&key)))
        {
            return false;
        }
        if event.nano != self.newest {
            self.newest = event.nano;
            self.at_newest.clear();
        }
        self.at_newest.push(key);
        let at = event.at();
        let origin = *self.origin.get_or_insert(at);
        if !event.container || event.id.is_empty() {
            return false;
        }
        let (verb, said) = match event.action.split_once(':') {
            Some((verb, said)) => (verb.trim(), said.trim()),
            None => (event.action.trim(), ""),
        };
        // The state each leaves behind it, for a container's first event: what it was before.
        let before = match verb {
            "create" | "rename" => None,
            "start" | "destroy" => Some(State::Stopped),
            "unpause" => Some(State::Paused),
            "die" | "kill" | "stop" | "oom" | "pause" | "restart" | "health_status" => {
                Some(State::Running)
            }
            // `exec_start`, `attach`, `resize`, `top`, …: no change of state.
            _ => return false,
        };
        let (track, made) = match self.tracks.entry(event.id.clone()) {
            Entry::Occupied(entry) => (entry.into_mut(), false),
            Entry::Vacant(_) if verb == "rename" => return false,
            Entry::Vacant(entry) => {
                let mut track = Track::default();
                if let (Some(before), true) = (before, origin < at) {
                    track.segments.push_back(Segment {
                        start: origin,
                        end: None,
                        state: before,
                    });
                }
                (entry.insert(track), true)
            }
        };
        let renamed = match &event.name {
            Some(name) if *name != track.name => {
                track.name.clone_from(name);
                true
            }
            _ => false,
        };
        if event.project.is_some() {
            track.project.clone_from(&event.project);
        }
        let changed = match verb {
            "create" => track.change(at, State::Created),
            "start" => {
                track.unhealthy = false;
                track.oom = false;
                track.change(at, State::Running)
            }
            "die" => {
                let state = ended(event.exit.unwrap_or(0), track.oom);
                track.oom = false;
                track.change(at, state)
            }
            "oom" => {
                track.oom = true;
                false
            }
            // After its `die`: a change only when the `die` was missed.
            "stop" if track.now().is_some_and(State::alive) => track.change(at, State::Stopped),
            "pause" => track.change(at, State::Paused),
            "unpause" => {
                let state = if track.unhealthy {
                    State::Unhealthy
                } else {
                    State::Running
                };
                track.change(at, state)
            }
            "health_status" => {
                track.unhealthy = said == "unhealthy";
                match track.now() {
                    Some(State::Running) if track.unhealthy => track.change(at, State::Unhealthy),
                    Some(State::Unhealthy) if !track.unhealthy => track.change(at, State::Running),
                    _ => false,
                }
            }
            "destroy" => track.end(at),
            // `kill` and `restart`: their `die` and `start` say the change.
            _ => false,
        };
        made || renamed || changed
    }

    /// Puts right what the events missed, by a read of the containers at `now` (milliseconds): a
    /// container a read disagrees with for the second read in a row takes its state (gone: it was
    /// removed), from its last start or end when that is newer than its last change, else from
    /// when the reads first disagreed. True when a row changed.
    pub fn reconcile(&mut self, containers: &[Container], now: i64) -> bool {
        let mut changed = false;
        let mut doubted = HashMap::new();
        for (id, track) in &mut self.tracks {
            let Some(was) = track.now() else { continue };
            let read = containers.iter().find(|container| container.id == *id);
            let agrees = read.is_some_and(|container| {
                let state = state_of(container);
                // Not alive, its kind is not put right: a read cannot tell a `docker stop`'s end
                // from a failure the way the events did.
                if state.alive() || was.alive() {
                    state == was
                } else {
                    true
                }
            });
            if agrees {
                continue;
            }
            let Some(&since) = self.doubted.get(id) else {
                doubted.insert(id.clone(), now);
                continue;
            };
            changed |= match read {
                None => track.end(since),
                Some(container) => {
                    let state = state_of(container);
                    let given = if state.alive() {
                        container.started
                    } else {
                        container.finished
                    };
                    let at = if given > track.last_start() {
                        given
                    } else {
                        since
                    };
                    track.change(at, state)
                }
            };
        }
        self.doubted = doubted;
        changed
    }

    /// Lets go of what ended before the window: segments, and containers removed since.
    pub fn forget_old(&mut self, now: i64) {
        let oldest = now - WINDOW;
        let ended_before = |segment: &Segment| segment.end.is_some_and(|end| end < oldest);
        self.tracks
            .retain(|_, track| !track.segments.back().is_some_and(ended_before));
        for track in self.tracks.values_mut() {
            while track.segments.front().is_some_and(ended_before) {
                track.segments.pop_front();
            }
        }
    }

    /// `spans/list`'s rows at `now`: each container of the last [`WINDOW`] (by the events, else by
    /// the read), those `keep` takes (running now, as the table's filters say it; its project),
    /// running ones first, then by name;
    /// a Compose project's row (`project_row` gives its id) before the first of its containers,
    /// with no segments: UnifyTerm draws its containers' most pressing state.
    pub fn rows(
        &self,
        containers: &[Container],
        now: i64,
        words: &Words,
        keep: impl Fn(bool, Option<&str>) -> bool,
        project_row: impl Fn(&str) -> String,
    ) -> Vec<Value> {
        let from = now - WINDOW;
        let mut entries: Vec<Drawn> = Vec::new();
        for (id, track) in &self.tracks {
            let segments = clipped(&track.segments, from);
            if segments.is_empty() {
                continue;
            }
            let read = containers.iter().find(|container| container.id == *id);
            let name = read
                .map(|container| container.name.clone())
                .filter(|name| !name.is_empty())
                .unwrap_or_else(|| track.name.clone());
            entries.push(Drawn {
                id: id.clone(),
                name,
                project: read.map_or_else(
                    || track.project.clone(),
                    |container| container.project.clone(),
                ),
                segments,
                running: track.now().is_some_and(State::running),
            });
        }
        for container in containers
            .iter()
            .filter(|container| !self.tracks.contains_key(&container.id))
        {
            entries.push(Drawn {
                id: container.id.clone(),
                name: container.name.clone(),
                project: container.project.clone(),
                segments: read_segments(container, from),
                running: state_of(container).running(),
            });
        }
        entries.retain(|entry| keep(entry.running, entry.project.as_deref()));
        entries.sort_by(|a, b| {
            b.running
                .cmp(&a.running)
                .then_with(|| a.name.cmp(&b.name))
                .then_with(|| a.id.cmp(&b.id))
        });
        let mut rows = Vec::new();
        let mut projects: Vec<&str> = Vec::new();
        for entry in &entries {
            let segments: Vec<Value> = entry
                .segments
                .iter()
                .map(|segment| {
                    let mut told =
                        json!({"start": segment.start, "state": segment.state.word(words)});
                    if let Some(end) = segment.end {
                        told["end"] = json!(end);
                    }
                    told
                })
                .collect();
            let label = if entry.name.is_empty() {
                entry.id.get(..12).unwrap_or(&entry.id).to_owned()
            } else {
                one_line(&entry.name)
            };
            let mut row = json!({"id": entry.id, "label": label, "segments": segments});
            if let Some(project) = entry.project.as_deref() {
                if !projects.contains(&project) {
                    projects.push(project);
                    rows.push(
                        json!({"id": project_row(project), "label": one_line(project),
                                     "segments": []}),
                    );
                }
                row["parent"] = json!(project_row(project));
            }
            rows.push(row);
        }
        rows.truncate(ROWS_MOST);
        rows
    }
}

/// The segments from `from` on, the first begun there at the earliest.
fn clipped(segments: &VecDeque<Segment>, from: i64) -> Vec<Segment> {
    segments
        .iter()
        .filter(|segment| segment.end.is_none_or(|end| end >= from))
        .map(|segment| {
            let start = segment.start.max(from);
            Segment {
                start,
                end: segment.end.map(|end| end.max(start)),
                state: segment.state,
            }
        })
        .collect()
}

/// A container the events said nothing of, from `from` on, as a read of it says: alive, since its
/// last start; ended within the window, its last run and its end; else as it is the whole time
/// (stopped, whatever its exit code: nothing happened to it in the window).
fn read_segments(container: &Container, from: i64) -> Vec<Segment> {
    let state = state_of(container);
    let segment = |start: i64, end: Option<i64>, state: State| Segment { start, end, state };
    if state.alive() {
        return vec![segment(container.started.max(from), None, state)];
    }
    if state == State::Created || container.finished <= from {
        let state = if matches!(state, State::Created) || container.state == "dead" {
            state
        } else {
            State::Stopped
        };
        return vec![segment(from, None, state)];
    }
    let mut segments = Vec::new();
    if container.started > 0 && container.started < container.finished {
        segments.push(segment(
            container.started.max(from),
            Some(container.finished),
            State::Running,
        ));
    }
    segments.push(segment(container.finished, None, state));
    segments
}

#[cfg(test)]
mod tests {
    use std::fmt::Write as _;

    use super::*;

    const A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
    /// A moment well after the window's length, in milliseconds.
    const NOW: i64 = 10 * WINDOW;

    fn at(millis: i64) -> i64 {
        millis * 1_000_000
    }

    fn line(millis: i64, id: &str, action: &str, attributes: &Value) -> String {
        json!({"Type": "container", "Action": action,
               "Actor": {"ID": id, "Attributes": attributes},
               "scope": "local", "time": millis / 1000, "timeNano": at(millis)})
        .to_string()
    }

    fn take(timeline: &mut Timeline, millis: i64, id: &str, action: &str) -> bool {
        let name = if id == A { "web" } else { "db" };
        let read = event(&line(
            millis,
            id,
            action,
            &json!({"name": name, "com.docker.compose.project": "shop"}),
        ))
        .expect("an event");
        timeline.take(&read)
    }

    fn die(timeline: &mut Timeline, millis: i64, id: &str, code: i64) -> bool {
        let read = event(&line(
            millis,
            id,
            "die",
            &json!({"name": if id == A { "web" } else { "db" }, "exitCode": code.to_string()}),
        ))
        .expect("an event");
        timeline.take(&read)
    }

    /// Each row as `label parent: state start-end …`, times in seconds from the window's start.
    fn drawn(rows: &[Value]) -> Vec<String> {
        let from = NOW - WINDOW;
        rows.iter()
            .map(|row| {
                let mut text = format!(
                    "{}{}:",
                    row["label"].as_str().unwrap_or_default(),
                    row["parent"]
                        .as_str()
                        .map(|parent| format!(" <{parent}>"))
                        .unwrap_or_default()
                );
                for segment in row["segments"].as_array().into_iter().flatten() {
                    let start = (segment["start"].as_i64().unwrap_or(0) - from) / 1000;
                    let end = segment["end"]
                        .as_i64()
                        .map_or_else(|| "…".to_owned(), |end| ((end - from) / 1000).to_string());
                    let _ = write!(
                        text,
                        " {} {start}-{end}",
                        segment["state"].as_str().unwrap_or_default()
                    );
                }
                text
            })
            .collect()
    }

    fn rows_of(timeline: &Timeline, containers: &[Container]) -> Vec<String> {
        drawn(&timeline.rows(
            containers,
            NOW,
            Words::of(false),
            |_, _| true,
            |project| format!("compose:{project}"),
        ))
    }

    fn container(id: &str, name: &str, state: &str, started: i64, finished: i64) -> Container {
        Container {
            id: id.to_owned(),
            name: name.to_owned(),
            state: state.to_owned(),
            started,
            finished,
            ..Container::default()
        }
    }

    /// Seconds into the window, in milliseconds.
    fn s(seconds: i64) -> i64 {
        NOW - WINDOW + seconds * 1000
    }

    #[test]
    fn docker_27_s_events_are_read_and_others_are_none() {
        let real = r#"{"Type":"container","Action":"die","Actor":{"ID":"ebb6","Attributes":{"com.docker.compose.project":"ut-live","exitCode":"137","image":"busybox:1.36","name":"ut-live-web-1"}},"scope":"local","time":1796381052,"timeNano":1796381052755650442}"#;
        assert_eq!(
            event(real),
            Some(Event {
                nano: 1_796_381_052_755_650_442,
                container: true,
                id: "ebb6".into(),
                action: "die".into(),
                name: Some("ut-live-web-1".into()),
                project: Some("ut-live".into()),
                exit: Some(137),
            })
        );
        let image = r#"{"Type":"image","Action":"pull","Actor":{"ID":"busybox:1.36","Attributes":{}},"time":5}"#;
        let counted = event(image).expect("counted");
        assert_eq!(
            (counted.container, counted.nano),
            (false, 5_000_000_000),
            "by its seconds"
        );
        for odd in ["", "--", "{", "{\"Type\":\"container\"}", "[1]"] {
            assert_eq!(event(odd), None, "{odd:?}");
        }
    }

    #[test]
    fn a_container_s_life_is_its_segments_and_its_first_event_says_what_came_before() {
        let mut timeline = Timeline::default();
        // The first event the engine kept: an image's, at 100 s. Nothing is known before it.
        let first = event(
            &json!({"Type": "image", "Action": "pull", "Actor": {"ID": "x"},
                                  "timeNano": at(s(100))})
            .to_string(),
        )
        .expect("an event");
        assert!(!timeline.take(&first));
        // web: running before its first event (it died at 600 s with 1, a failure), started
        // again, made unhealthy, paused, unpaused (unhealthy still), healthy, stopped by
        // `docker stop` (143: stopped, not failed), removed.
        assert!(die(&mut timeline, s(600), A, 1));
        assert!(take(&mut timeline, s(610), A, "start"));
        assert!(take(&mut timeline, s(700), A, "health_status: unhealthy"));
        assert!(take(&mut timeline, s(800), A, "pause"));
        assert!(take(&mut timeline, s(900), A, "unpause"));
        assert!(take(&mut timeline, s(1000), A, "health_status: healthy"));
        assert!(
            !take(&mut timeline, s(1100), A, "kill"),
            "kill changes nothing"
        );
        assert!(die(&mut timeline, s(1101), A, 143));
        assert!(!take(&mut timeline, s(1102), A, "stop"), "after its die");
        assert!(
            !take(&mut timeline, s(1103), A, "exec_start: sh"),
            "not a state"
        );
        assert!(take(&mut timeline, s(1200), A, "destroy"));
        // db: made and started in the window; it runs out of memory.
        assert!(take(&mut timeline, s(2000), B, "create"));
        assert!(take(&mut timeline, s(2001), B, "start"));
        assert!(!take(&mut timeline, s(3000), B, "oom"));
        assert!(
            die(&mut timeline, s(3000), B, 137),
            "137 out of memory: failed"
        );
        assert_eq!(
            rows_of(&timeline, &[]),
            [
                "shop:",
                "db <compose:shop>: created 2000-2001 running 2001-3000 failed 3000-…",
                "web <compose:shop>: running 100-600 failed 600-610 running 610-700 unhealthy \
                 700-800 paused 800-900 unhealthy 900-1000 running 1000-1101 exited 1101-1200",
            ]
        );
    }

    #[test]
    fn each_event_is_taken_once_also_when_the_events_are_followed_again() {
        let mut timeline = Timeline::default();
        assert_eq!(timeline.since(), "0", "every one the engine keeps");
        assert!(take(&mut timeline, 1_000, A, "start"));
        assert!(die(&mut timeline, 2_500, A, 0));
        assert_eq!(timeline.since(), "2.500000000");
        // Followed again from there: the same events come first, and are passed over.
        assert!(!die(&mut timeline, 2_500, A, 0));
        assert!(!take(&mut timeline, 1_000, A, "start"), "older");
        // Another at that very time is not the same one.
        assert!(take(&mut timeline, 2_500, B, "start"));
        assert!(!take(&mut timeline, 2_500, B, "start"));
        // Two at one time, given again: taken once each (else each would change it again).
        assert!(take(&mut timeline, 3_000, B, "pause"));
        assert!(take(&mut timeline, 3_000, B, "unpause"));
        assert!(!take(&mut timeline, 3_000, B, "pause"));
        assert!(!take(&mut timeline, 3_000, B, "unpause"));
        assert_eq!(
            timeline.tracks[B].segments.len(),
            4,
            "exited before it, running, paused, running"
        );
    }

    #[test]
    fn a_container_the_events_never_named_is_drawn_as_the_read_says() {
        let timeline = Timeline::default();
        let containers = [
            container(A, "web", "running", s(-50_000), 0),
            container(B, "db", "running", s(1_200), s(1_000)),
            Container {
                exit_code: 2,
                ..container("c", "job", "exited", s(-9_000), s(30))
            },
            Container {
                exit_code: 2,
                ..container("d", "old", "exited", s(-9_000), s(-8_000))
            },
            container("e", "new", "created", 0, 0),
        ];
        assert_eq!(
            rows_of(&timeline, &containers),
            [
                "db: running 1200-…",
                "web: running 0-…",
                "job: running 0-30 failed 30-…",
                "new: created 0-…",
                "old: exited 0-…",
            ],
            "running ones first; one that ended long ago is stopped, whatever its code"
        );
    }

    #[test]
    fn what_the_events_missed_the_reads_put_right_the_second_time() {
        let mut timeline = Timeline::default();
        assert!(take(&mut timeline, s(100), A, "start"));
        assert!(take(&mut timeline, s(100), B, "start"));
        // web ended at 200 s (as its read says), its die never told; db was removed unseen.
        let read = [Container {
            exit_code: 0,
            ..container(A, "web", "exited", s(100), s(200))
        }];
        assert!(!timeline.reconcile(&read, s(300)), "once: a die on its way");
        assert!(timeline.reconcile(&read, s(303)), "twice: put right");
        assert_eq!(
            rows_of(&timeline, &read),
            [
                "shop:",
                "db <compose:shop>: running 100-300",
                "web: running 100-200 exited 200-…"
            ],
            "from the time the read gives, else from when the reads first disagreed"
        );
        // A disagreement once, then agreement: nothing.
        let mut timeline = Timeline::default();
        assert!(take(&mut timeline, s(100), A, "start"));
        let stopped = [container(A, "web", "exited", s(100), s(200))];
        assert!(!timeline.reconcile(&stopped, s(300)));
        assert!(die(&mut timeline, s(200), A, 0));
        assert!(!timeline.reconcile(&stopped, s(303)));
        // Stopped or failed: the read does not overrule the events.
        let failed = [Container {
            exit_code: 1,
            ..container(A, "web", "exited", s(100), s(200))
        }];
        assert!(!timeline.reconcile(&failed, s(306)));
        assert!(!timeline.reconcile(&failed, s(309)));
    }

    #[test]
    fn an_end_on_purpose_is_exited_and_any_other_failed() {
        for code in [0, 130, 137, 143] {
            assert_eq!(ended(code, false), State::Stopped, "{code}");
            assert_eq!(ended(code, true), State::Failed, "{code} out of memory");
        }
        for code in [1, 2, 3, 125, 126, 127, 134, 139, 255, -1] {
            assert_eq!(ended(code, false), State::Failed, "{code}");
        }
        let read = |state: &str, code: i64, oom: bool| {
            state_of(&Container {
                state: state.into(),
                exit_code: code,
                oom,
                ..Container::default()
            })
        };
        assert_eq!(read("exited", 137, false), State::Stopped);
        assert_eq!(read("exited", 137, true), State::Failed);
        assert_eq!(read("exited", 1, false), State::Failed);
        assert_eq!(read("dead", 0, false), State::Failed);
        assert_eq!(read("restarting", 1, false), State::Failed);
        assert_eq!(read("removing", 0, false), State::Stopped);
    }

    #[test]
    fn a_paused_container_is_not_running_as_the_table_s_filters_say() {
        let mut timeline = Timeline::default();
        assert!(take(&mut timeline, s(100), A, "pause"));
        let read = [
            container(B, "db", "paused", s(10), 0),
            container("c", "job", "running", s(10), 0),
        ];
        let running = timeline.rows(
            &read,
            NOW,
            Words::of(false),
            |running, _| running,
            str::to_owned,
        );
        assert_eq!(drawn(&running), ["job: running 10-…"]);
        assert_eq!(
            rows_of(&timeline, &read),
            [
                "job: running 10-…",
                "db: paused 10-…",
                "shop:",
                "web <compose:shop>: paused 100-…"
            ],
            "running ones first; the paused after"
        );
    }

    #[test]
    fn what_ended_before_the_window_goes() {
        let mut timeline = Timeline::default();
        assert!(take(&mut timeline, s(-500), A, "create"));
        assert!(take(&mut timeline, s(-400), A, "start"));
        assert!(die(&mut timeline, s(-300), A, 0));
        assert!(take(&mut timeline, s(-200), A, "destroy"));
        assert!(take(&mut timeline, s(-100), B, "start"));
        assert_eq!(
            rows_of(&timeline, &[]),
            ["shop:", "db <compose:shop>: running 0-…"],
            "web removed before the window: no row; db from the window's start"
        );
        timeline.forget_old(NOW);
        assert_eq!(timeline.tracks.len(), 1);
        assert_eq!(timeline.tracks[B].segments.len(), 1);
    }

    #[test]
    fn many_changes_keep_the_newest_segments() {
        let mut timeline = Timeline::default();
        for second in 0..1_000 {
            let verb = if second % 2 == 0 { "pause" } else { "unpause" };
            take(&mut timeline, s(second), A, verb);
        }
        assert_eq!(timeline.tracks[A].segments.len(), SEGMENTS_MOST);
        let rows = timeline.rows(&[], NOW, Words::of(false), |_, _| true, str::to_owned);
        assert_eq!(
            rows[1]["segments"].as_array().map(Vec::len),
            Some(SEGMENTS_MOST)
        );
    }

    #[test]
    fn the_rule_names_each_state_from_the_least_pressing() {
        assert_eq!(
            rule(Words::of(false)),
            json!({"states": [
                {"state": "created", "color": "faint"}, {"state": "exited", "color": "faint"},
                {"state": "running", "color": "green"}, {"state": "paused", "color": "blue"},
                {"state": "unhealthy", "color": "red"}, {"state": "failed", "color": "red"}]})
        );
        let chinese: Vec<String> = rule(Words::of(true))["states"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|state| state["state"].as_str().unwrap_or_default().to_owned())
            .collect();
        let mut distinct = chinese.clone();
        distinct.sort();
        distinct.dedup();
        assert_eq!(distinct.len(), chinese.len(), "each word once: {chinese:?}");
    }
}
