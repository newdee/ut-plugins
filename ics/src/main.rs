//! UnifyTerm's ICS calendar plugin: the events of calendars published as ICS links (Google,
//! Outlook, iCloud, Fastmail, …) as an agenda view, repeating events expanded, and a tool that
//! lets agents read them.
//!
//! A calendar's link reads the whole calendar, so it is a secret: one added with `a` is kept
//! sealed by UnifyTerm (`secret/set`), never in a file of the plugin's. Each calendar is fetched
//! every `poll_seconds`, asking only for what changed, and kept in the plugin's folder so the
//! view shows at once next time. It only reads.

mod ical;
mod tools;
mod words;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use anyhow::{Context as _, Result, bail};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use ut_plugin_kit::http::{Fetcher, Got, Marks};
use ut_plugin_kit::rpc::{self, Hello, Peer, Refusal};
use ut_plugin_kit::text::one_line;

use crate::ical::Calendar;
use crate::words::Words;

pub const VIEW: &str = "calendar";
const FETCH_WITHIN: Duration = Duration::from_secs(30);
/// While UnifyTerm waits (a tool's call): 8 seconds, less the reading.
const QUICK_WITHIN: Duration = Duration::from_secs(7);
/// How long UnifyTerm may take to give a secret.
const SECRET_WITHIN: Duration = Duration::from_secs(5);
const FILE_MOST: u64 = 32 * 1024 * 1024;
const USER_AGENT: &str = concat!(
    "unifyterm-ics/",
    env!("CARGO_PKG_VERSION"),
    " (+https://github.com/newdee/ut-plugins)"
);
const POLL_DEFAULT: u64 = 900;
/// The longest time one question may ask for: a quarter.
const DAYS_MOST: i64 = 92;
const COLORS: [&str; 6] = ["blue", "green", "magenta", "cyan", "yellow", "red"];

/// A calendar: its name, color, and where its link is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Cal {
    pub name: String,
    pub color: String,
    /// The link, when the settings give it; none: it is the secret `url:<name>`.
    #[serde(skip)]
    pub url: Option<String>,
    /// Added here (with `a`), not by the settings.
    #[serde(skip)]
    pub added: bool,
}

/// A calendar as last read.
#[derive(Debug, Clone, Default)]
pub struct Loaded {
    pub calendar: Calendar,
    pub marks: Marks,
}

/// What a calendar's file in the folder holds besides the file itself.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct CacheMarks {
    #[serde(default)]
    marks: Marks,
}

/// The calendars the settings name (`calendars = [{name, url, color}]`); what could not be read.
fn from_settings(setting: Option<&Value>) -> (Vec<Cal>, Vec<String>) {
    let mut cals: Vec<Cal> = Vec::new();
    let mut problems = Vec::new();
    for (index, row) in setting
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .enumerate()
    {
        let text = |key: &str| {
            row.get(key)
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|text| !text.is_empty())
                .map(str::to_owned)
        };
        let Some(name) = text("name") else {
            problems.push(format!("calendar {} has no name", index + 1));
            continue;
        };
        if cals.iter().any(|cal| cal.name == name) {
            problems.push(format!("calendar {name:?} named twice"));
            continue;
        }
        let url = text("url");
        if let Some(url) = &url
            && web_address(url).is_none()
        {
            problems.push(format!("calendar {name:?}: not a calendar address"));
            continue;
        }
        cals.push(Cal {
            color: color_or(text("color").as_deref(), index),
            name,
            url,
            added: false,
        });
    }
    (cals, problems)
}

fn color_or(color: Option<&str>, index: usize) -> String {
    color
        .filter(|color| COLORS.contains(color))
        .unwrap_or(COLORS[index % COLORS.len()])
        .to_owned()
}

/// A calendar link as fetched: `webcal://` is `https://`.
pub fn web_address(url: &str) -> Option<String> {
    let url = url.trim();
    let lower = url.to_ascii_lowercase();
    if lower.starts_with("https://") || lower.starts_with("http://") {
        Some(url.to_owned())
    } else if lower.starts_with("webcal://") {
        Some(format!("https://{}", &url["webcal://".len()..]))
    } else {
        None
    }
}

/// A calendar's files in the folder: by a hash of its name, so no name makes a path.
fn cache_name(name: &str) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in name.bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{hash:016x}")
}

pub struct Ics {
    pub peer: Peer,
    pub words: &'static Words,
    pub cals: Mutex<Vec<Cal>>,
    problems: Vec<String>,
    /// The person's addresses: their answer to an event is the attendee with one of them.
    emails: Vec<String>,
    poll: Duration,
    pub loaded: Mutex<HashMap<String, Loaded>>,
    folder: Option<PathBuf>,
    fetcher: std::result::Result<Fetcher, String>,
    quick: std::result::Result<Fetcher, String>,
    wake: Mutex<Option<Sender<()>>>,
}

impl Ics {
    fn greeted(hello: &Hello, peer: Peer) -> Self {
        let (mut cals, problems) = from_settings(hello.settings.get("calendars"));
        let folder = hello.data_dir.clone();
        if let Some(dir) = &folder {
            let added: Vec<Cal> = ut_plugin_kit::state::load(&dir.join("calendars.json"));
            for mut cal in added {
                if !cals.iter().any(|kept| kept.name == cal.name) {
                    cal.added = true;
                    cal.color = color_or(Some(&cal.color), cals.len());
                    cals.push(cal);
                }
            }
        }
        let emails = match hello.settings.get("email") {
            Some(Value::String(one)) => vec![one.trim().to_lowercase()],
            Some(Value::Array(many)) => many
                .iter()
                .filter_map(Value::as_str)
                .map(|email| email.trim().to_lowercase())
                .collect(),
            _ => Vec::new(),
        };
        let fetcher = |within| {
            Fetcher::new(within, FILE_MOST, USER_AGENT, hello.proxy.as_deref())
                .map_err(|error| format!("{error:#}"))
        };
        let plugin = Self {
            peer,
            words: Words::of(hello.chinese()),
            cals: Mutex::new(cals),
            problems,
            emails,
            poll: Duration::from_secs(hello.number("poll_seconds", POLL_DEFAULT, 1, 7 * 86_400)),
            loaded: Mutex::new(HashMap::new()),
            folder,
            fetcher: fetcher(FETCH_WITHIN),
            quick: fetcher(QUICK_WITHIN),
            wake: Mutex::new(None),
        };
        plugin.load_kept();
        plugin
    }

    pub fn cals(&self) -> MutexGuard<'_, Vec<Cal>> {
        self.cals.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn loaded(&self) -> MutexGuard<'_, HashMap<String, Loaded>> {
        self.loaded.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// What was read last time, from the folder.
    pub fn load_kept(&self) {
        let Some(dir) = &self.folder else { return };
        let names: Vec<String> = self.cals().iter().map(|cal| cal.name.clone()).collect();
        let mut loaded = self.loaded();
        for name in names {
            let base = dir.join("cache").join(cache_name(&name));
            let Ok(text) = std::fs::read_to_string(base.with_extension("ics")) else {
                continue;
            };
            let marks: CacheMarks = ut_plugin_kit::state::load(&base.with_extension("json"));
            loaded.insert(
                name,
                Loaded {
                    calendar: ical::parse(&text),
                    marks: marks.marks,
                },
            );
        }
    }

    fn manifest_of(&self) -> Value {
        let words = self.words;
        let cals = self.cals().clone();
        let names: Vec<&str> = cals.iter().map(|cal| cal.name.as_str()).collect();
        let mut actions = vec![
            json!({"id": "refresh", "title": words.refresh, "key": "R", "on": "view"}),
            json!({"id": "add", "title": words.add, "key": "a", "on": "view", "input": {"form": {
            "title": words.add_title, "submit": words.add_submit, "fields": [
                {"id": "name", "label": words.name, "kind": "text", "required": true},
                {"id": "url", "label": words.url, "kind": "secret", "required": true, "hint": words.url_hint},
                {"id": "color", "label": words.color, "kind": "choice", "choices": COLORS,
                 "value": COLORS[cals.len() % COLORS.len()]}
            ]}}}),
        ];
        let added: Vec<&str> = cals
            .iter()
            .filter(|cal| cal.added)
            .map(|cal| cal.name.as_str())
            .collect();
        // A choice with nothing to choose is refused by UnifyTerm: the action is offered only
        // when there is one to remove.
        if !added.is_empty() {
            actions.push(
                json!({"id": "remove", "title": words.remove, "key": "x", "on": "view",
                "confirm": words.remove_confirm, "input": {"form": {
                    "title": words.remove_title, "submit": words.remove, "fields": [
                        {"id": "name", "label": words.name, "kind": "choice", "choices": added,
                         "value": added[0], "required": true}
                    ]}}}),
            );
        }
        json!({
            "protocol": rpc::PROTOCOL,
            "name": "ics",
            "title": words.title,
            "version": env!("CARGO_PKG_VERSION"),
            "icon": "日",
            "accent": "green",
            "views": [{"id": VIEW, "kind": "agenda", "title": words.view, "filters": names, "keys": ["ctrl-alt-c"]}],
            "actions": actions,
            "tools": tools::offered(),
        })
    }

    /// The person's answer to an event: the attendee with one of their addresses.
    fn answer_of(&self, event: &ical::Event) -> &'static str {
        let mine = event
            .attendees
            .iter()
            .find(|attendee| self.emails.contains(&attendee.address.to_lowercase()));
        match mine.map(|attendee| attendee.answer.as_str()) {
            Some("TENTATIVE") => "tentative",
            Some("DECLINED") => "declined",
            Some("NEEDS-ACTION") => "invited",
            _ => "accepted",
        }
    }

    /// The events of every calendar (or of the one `only` names) overlapping `from..to`.
    pub fn events(&self, from: i64, to: i64, only: Option<&str>) -> Result<Vec<Event>> {
        if to <= from {
            bail!("the end is not after the start");
        }
        if to.saturating_sub(from) > DAYS_MOST * 86_400_000 {
            bail!("at most {DAYS_MOST} days at a time");
        }
        let cals = self.cals().clone();
        let loaded = self.loaded();
        let mut events = Vec::new();
        for (index, cal) in cals.iter().enumerate() {
            if only.is_some_and(|only| only != cal.name) {
                continue;
            }
            let Some(kept) = loaded.get(&cal.name) else {
                continue;
            };
            let (found, _) = kept.calendar.between(from, to);
            for happening in found {
                let event = &kept.calendar.events[happening.event];
                events.push(Event {
                    id: format!("{index}:{}:{}", event.uid, happening.start),
                    title: if event.title.trim().is_empty() {
                        self.words.untitled.to_owned()
                    } else {
                        event.title.clone()
                    },
                    start: happening.start,
                    end: happening.end,
                    all_day: happening.all_day,
                    place: event.place.clone(),
                    calendar: cal.name.clone(),
                    color: cal.color.clone(),
                    status: self.answer_of(event),
                    organizer: event.organizer.clone(),
                    people: event
                        .attendees
                        .iter()
                        .map(|a| (a.name.clone(), a.address.clone(), a.answer.clone()))
                        .collect(),
                    text: event.text.clone(),
                });
            }
        }
        events.sort_by(|a, b| a.start.cmp(&b.start).then_with(|| a.id.cmp(&b.id)));
        Ok(events)
    }

    fn list(&self, params: &Value) -> Result<Value> {
        let from = params
            .get("from")
            .and_then(Value::as_i64)
            .context("no from")?;
        let to = params.get("to").and_then(Value::as_i64).context("no to")?;
        let only = params.get("filter").and_then(Value::as_str);
        let events = self.events(from, to, only)?;
        Ok(
            json!({"events": events.iter().map(|event| event.to_json(self.words)).collect::<Vec<_>>()}),
        )
    }

    fn action(&self, params: &Value) -> Result<Value> {
        let words = self.words;
        match rpc::text(params, "action")? {
            "refresh" => {
                self.loaded()
                    .values_mut()
                    .for_each(|kept| kept.marks = Marks::default());
                self.wake();
                Ok(json!({"note": words.refreshing}))
            }
            "add" => {
                let field = |id: &str| {
                    params
                        .pointer(&format!("/form/{id}"))
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .unwrap_or_default()
                        .to_owned()
                };
                let name = one_line(&field("name"));
                let url = field("url");
                if name.is_empty() {
                    bail!("no name");
                }
                if web_address(&url).is_none() {
                    bail!("{}", words.not_a_calendar_address);
                }
                if self.cals().iter().any(|cal| cal.name == name) {
                    bail!("{}", words.taken);
                }
                self.peer
                    .set_secret(&format!("url:{name}"), &url, SECRET_WITHIN)?;
                let count = self.cals().len();
                let color = color_or(Some(&field("color")), count);
                self.cals().push(Cal {
                    name: name.clone(),
                    color,
                    url: None,
                    added: true,
                });
                // Not kept in the folder: nothing of it is left, its link neither.
                if let Err(error) = self.save_added() {
                    self.cals().retain(|cal| cal.name != name);
                    let _ = self
                        .peer
                        .delete_secret(&format!("url:{name}"), SECRET_WITHIN);
                    return Err(error);
                }
                self.wake();
                // Its filter, and `x`, now (UnifyTerm 0.20); an older UnifyTerm passes over it.
                self.peer.manifest_changed(&self.manifest_of());
                Ok(json!({"note": words.added}))
            }
            "remove" => {
                let name = params
                    .pointer("/form/name")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned();
                if !self.cals().iter().any(|cal| cal.added && cal.name == name) {
                    bail!("no calendar {name:?} added here");
                }
                self.peer
                    .delete_secret(&format!("url:{name}"), SECRET_WITHIN)?;
                {
                    // Held to the end, as a read that keeps a calendar holds them.
                    let mut cals = self.cals();
                    cals.retain(|cal| cal.name != name);
                    self.loaded().remove(&name);
                    if let Some(dir) = &self.folder {
                        let base = dir.join("cache").join(cache_name(&name));
                        let _ = std::fs::remove_file(base.with_extension("ics"));
                        let _ = std::fs::remove_file(base.with_extension("json"));
                    }
                }
                self.save_added()?;
                self.peer.changed(VIEW, None);
                self.peer.manifest_changed(&self.manifest_of());
                Ok(json!({"note": words.removed}))
            }
            other => bail!("no action {other:?}"),
        }
    }

    fn save_added(&self) -> Result<()> {
        let Some(dir) = &self.folder else {
            return Ok(());
        };
        let added: Vec<Cal> = self
            .cals()
            .iter()
            .filter(|cal| cal.added)
            .cloned()
            .collect();
        ut_plugin_kit::state::save(&dir.join("calendars.json"), &added)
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

    /// A calendar's link: the settings', else its secret.
    fn url_of(&self, cal: &Cal) -> Result<String> {
        let url = match &cal.url {
            Some(url) => url.clone(),
            None => self
                .peer
                .secret(&format!("url:{}", cal.name), SECRET_WITHIN)?
                .with_context(|| format!("no link kept for {:?}", cal.name))?,
        };
        web_address(&url).context(self.words.not_a_calendar_address)
    }

    /// Reads every calendar now, each on a thread of its own; how many could not be read, and the
    /// first reason. `quick`: within UnifyTerm's wait.
    pub fn read_all(&self, quick: bool) -> (usize, Option<String>) {
        let fetcher = match if quick { &self.quick } else { &self.fetcher } {
            Ok(fetcher) => fetcher.clone(),
            Err(why) => return (self.cals().len(), Some(why.clone())),
        };
        let cals = self.cals().clone();
        let mut jobs = Vec::new();
        for cal in cals {
            let url = self.url_of(&cal);
            let before = self
                .loaded()
                .get(&cal.name)
                .filter(|kept| !kept.calendar.events.is_empty())
                .map(|kept| kept.marks.clone())
                .unwrap_or_default();
            let fetcher = fetcher.clone();
            jobs.push(std::thread::spawn(move || {
                let got = url.and_then(|url| fetcher.get(&url, &before));
                (cal.name, got)
            }));
        }
        let mut failed = 0;
        let mut first = None;
        for job in jobs {
            let Ok((name, got)) = job.join() else {
                continue;
            };
            match got {
                // Nothing new: the copy kept is as fresh as a read now (its marks written again,
                // so a run for tools knows).
                Ok(Got::Same) => self.keep_marks(&name),
                Ok(Got::New { body, marks }) => {
                    let text = String::from_utf8_lossy(&body).into_owned();
                    if !text.contains("BEGIN:VCALENDAR") {
                        failed += 1;
                        first.get_or_insert(format!("{name}: not an ICS file"));
                        continue;
                    }
                    let calendar = ical::parse(&text);
                    for problem in &calendar.problems {
                        self.peer.notify(
                            "host/log",
                            &json!({"text": format!("ics: {name}: {problem}")}),
                        );
                    }
                    // With the calendars held, as `remove` holds them: one removed while it was
                    // read is not kept again, in memory or in the folder.
                    let cals = self.cals();
                    if !cals.iter().any(|cal| cal.name == name) {
                        continue;
                    }
                    self.keep_file(&name, &text, &marks);
                    self.loaded().insert(name, Loaded { calendar, marks });
                    drop(cals);
                }
                Err(error) => {
                    failed += 1;
                    first.get_or_insert(format!("{name}: {error:#}"));
                }
            }
        }
        (failed, first)
    }

    /// The marks of the copy kept of a calendar, written again: the copy is as new as now.
    fn keep_marks(&self, name: &str) {
        let Some(dir) = &self.folder else { return };
        let marks = self.loaded().get(name).map(|kept| kept.marks.clone());
        if let Some(marks) = marks {
            let base = dir.join("cache").join(cache_name(name));
            let _ = ut_plugin_kit::state::save(&base.with_extension("json"), &CacheMarks { marks });
        }
    }

    /// How long ago the oldest copy kept of a calendar was read (none: one has no copy).
    pub fn kept_age(&self) -> Option<Duration> {
        let dir = self.folder.as_ref()?;
        let names: Vec<String> = self.cals().iter().map(|cal| cal.name.clone()).collect();
        let mut oldest = Duration::ZERO;
        for name in names {
            let marks = dir
                .join("cache")
                .join(cache_name(&name))
                .with_extension("json");
            let age = std::fs::metadata(marks)
                .and_then(|meta| meta.modified())
                .ok()?
                .elapsed()
                .ok()?;
            oldest = oldest.max(age);
        }
        Some(oldest)
    }

    pub fn poll(&self) -> Duration {
        self.poll
    }

    fn keep_file(&self, name: &str, text: &str, marks: &Marks) {
        let Some(dir) = &self.folder else { return };
        let base = dir.join("cache").join(cache_name(name));
        let written = std::fs::create_dir_all(dir.join("cache"))
            .and_then(|()| std::fs::write(base.with_extension("ics"), text));
        if let Err(error) = written {
            eprintln!("ics: keeping {name}: {error}");
            return;
        }
        let _ = ut_plugin_kit::state::save(
            &base.with_extension("json"),
            &CacheMarks {
                marks: marks.clone(),
            },
        );
    }

    fn sync(&self, woken: &Receiver<()>) {
        loop {
            if self.cals().is_empty() {
                let mut said = self.words.no_calendars.to_owned();
                if let Some(problem) = self.problems.first() {
                    said = format!("{said} ({problem})");
                }
                self.peer.status(&said, "wrong");
            } else {
                if self.loaded().is_empty() {
                    self.peer.status(self.words.reading, "waiting");
                }
                let (failed, first) = self.read_all(false);
                self.peer.changed(VIEW, None);
                if failed == 0 {
                    let now = chrono::Local::now().format("%H:%M");
                    self.peer
                        .status(&format!("{} {now}", self.words.synced), "fine");
                } else {
                    self.peer.status(
                        &format!(
                            "{failed} {}: {}",
                            self.words.failed,
                            ut_plugin_kit::text::shortened(first.as_deref().unwrap_or(""), 200)
                        ),
                        "wrong",
                    );
                }
            }
            match woken.recv_timeout(self.poll) {
                Ok(()) | Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
            while woken.try_recv().is_ok() {}
        }
    }
}

/// An event as answered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Event {
    pub id: String,
    pub title: String,
    pub start: i64,
    pub end: i64,
    pub all_day: bool,
    pub place: String,
    pub calendar: String,
    pub color: String,
    pub status: &'static str,
    pub organizer: String,
    /// Name, address, answer as written.
    pub people: Vec<(String, String, String)>,
    pub text: String,
}

impl Event {
    fn to_json(&self, words: &Words) -> Value {
        let mut text = String::new();
        if !self.organizer.is_empty() {
            text = format!("{}: {}", words.organizer, self.organizer);
        }
        if !self.text.trim().is_empty() {
            if !text.is_empty() {
                text.push_str("\n\n");
            }
            text.push_str(self.text.trim());
        }
        let answer = |written: &str| match written {
            "ACCEPTED" => "accepted",
            "TENTATIVE" => "tentative",
            "DECLINED" => "declined",
            _ => "invited",
        };
        json!({
            "id": self.id,
            "title": self.title,
            "start": self.start,
            "end": self.end,
            "allDay": self.all_day,
            "where": self.place,
            "calendar": {"text": self.calendar, "color": self.color},
            "status": self.status,
            "people": self.people.iter().map(|(name, address, written)| json!({
                "name": name, "address": address, "answer": answer(written)
            })).collect::<Vec<_>>(),
            "text": text,
        })
    }
}

impl rpc::Plugin for Ics {
    fn manifest(&self) -> Value {
        self.manifest_of()
    }

    fn answer(&self, method: &str, params: &Value) -> std::result::Result<Value, Refusal> {
        match method {
            "events/list" => Ok(self.list(params)?),
            "action/run" => Ok(self.action(params)?),
            "tool/call" => Ok(tools::call(self, params)),
            other => Err(Refusal::no_method(other)),
        }
    }

    fn start(self: Arc<Self>) {
        let (wake, woken) = std::sync::mpsc::channel();
        *self.wake.lock().unwrap_or_else(PoisonError::into_inner) = Some(wake);
        std::thread::spawn(move || self.sync(&woken));
    }
}

fn main() {
    rpc::serve("ics", Ics::greeted);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_settings_name_calendars_and_say_what_is_wrong() {
        let (cals, problems) = from_settings(Some(&json!([
            {"name": "Work", "url": "webcal://example.com/a.ics", "color": "red"},
            {"name": "Home"},
            {"name": "Work", "url": "https://x"},
            {"url": "https://y"},
            {"name": "Bad", "url": "file:///etc/passwd"},
            {"name": "Odd color", "url": "https://z", "color": "chartreuse"}
        ])));
        let names: Vec<&str> = cals.iter().map(|cal| cal.name.as_str()).collect();
        assert_eq!(names, ["Work", "Home", "Odd color"]);
        assert_eq!(cals[0].color, "red");
        assert_eq!(cals[1].url, None, "its link is a secret");
        assert_eq!(
            cals[2].color, COLORS[5],
            "an unknown color: the next of the theme's"
        );
        assert_eq!(problems.len(), 3, "{problems:?}");
    }

    #[test]
    fn a_calendar_address_may_be_webcal() {
        assert_eq!(
            web_address(" webcal://e.com/x.ics").as_deref(),
            Some("https://e.com/x.ics")
        );
        assert_eq!(
            web_address("https://e.com/x").as_deref(),
            Some("https://e.com/x")
        );
        assert_eq!(web_address("ftp://e.com/x"), None);
        assert_eq!(web_address("../secret"), None);
    }

    #[test]
    fn a_name_makes_no_path() {
        assert_eq!(cache_name("../../x").len(), 16);
        assert!(cache_name("../../x").bytes().all(|b| b.is_ascii_hexdigit()));
        assert_ne!(cache_name("a"), cache_name("b"));
    }
}
