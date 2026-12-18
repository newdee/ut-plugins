//! UnifyTerm's software updates plugin: what is out of date across the machine's package managers
//! (winget, scoop, choco, brew, apt, dnf, npm, cargo, rustup), in one tree of manager → package,
//! and an upgrade in a UnifyTerm tab when the person asks. Design: `docs/design-updates.md`.
//!
//! In a window's run every manager found is asked in the background when the window opens (if
//! the last check is older than `check_hours`), every `check_hours`, and on `R`; what was found
//! is kept in the plugin's folder. A run for agents only reads what was kept.

mod managers;
mod tools;
mod words;

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use anyhow::{Result, bail};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use ut_plugin_kit::command::Program;
use ut_plugin_kit::kept::Kept as SharedFile;
use ut_plugin_kit::rpc::{self, Hello, Peer, Refusal};
use ut_plugin_kit::text::{by_count, fill, one_line, shortened};

use crate::managers::{Manager, Package};
use crate::words::Words;

/// The tree of managers and their packages.
pub const PACKAGES: &str = "packages";
/// The managers, found or not.
pub const MANAGERS: &str = "managers";
/// What the checks found, and what is held here.
pub const KEPT_FILE: &str = "checks.json";
/// Parts an item's id.
pub const SEP: char = '\u{241f}';
const CHECK_HOURS: u64 = 6;
/// How long one manager may take to say what is out of date (brew and winget are slow).
const CHECK_WITHIN: Duration = Duration::from_secs(60);
/// After an upgrade's tab opens, its manager is checked again this long after.
const RECHECKS: [Duration; 2] = [Duration::from_secs(60), Duration::from_secs(300)];
/// How much of what a manager printed a failure keeps.
const SAID_MOST: usize = 300;
/// How much of a name a cell shows.
const CELL_MOST: usize = 120;
/// The jumps a filter or a cell names.
const MAJOR: &str = "major";

/// What one check of a manager found.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Check {
    /// When it ended, in milliseconds since 1970.
    pub at: i64,
    pub took_ms: u64,
    pub outcome: Outcome,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Outcome {
    Found(Vec<Package>),
    Failed(String),
}

/// What is kept in the plugin's folder: the last check of each manager, and the packages held
/// here (`manager␟id`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Kept {
    #[serde(default)]
    pub checks: BTreeMap<Manager, Check>,
    #[serde(default)]
    pub held: BTreeSet<String>,
}

impl Kept {
    pub fn is_held(&self, package: &Package) -> bool {
        self.held.contains(&held_key(package))
    }
}

pub fn held_key(package: &Package) -> String {
    format!("{}{SEP}{}", package.manager.name(), package.id)
}

/// Where a manager is: turned off, not found, or its program.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Place {
    Off,
    Missing,
    At(Program),
}

/// The packages' filters, as their place in the words.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Filter {
    Outdated,
    All,
    Major,
    Held,
}

impl Filter {
    pub fn named(name: Option<&str>, words: &Words) -> Self {
        let at = name.and_then(|name| words.filters.iter().position(|one| *one == name));
        match at {
            Some(1) => Self::All,
            Some(2) => Self::Major,
            Some(3) => Self::Held,
            _ => Self::Outdated,
        }
    }

    /// Whether a package is in it.
    pub fn takes(self, package: &Package, held: bool) -> bool {
        match self {
            Self::Outdated => !held,
            Self::All => true,
            Self::Major => {
                !held && managers::jump(&package.installed, &package.available) == Some(MAJOR)
            }
            Self::Held => held,
        }
    }
}

pub struct Plugin {
    peer: Peer,
    pub words: &'static Words,
    hello: Hello,
    pub places: BTreeMap<Manager, Place>,
    check_every: Duration,
    /// What was found and held, kept in the folder and shared with the other runs.
    kept: SharedFile<Kept>,
    /// The managers being checked now.
    checking: Mutex<BTreeSet<Manager>>,
    /// Every manager is to be checked at the next wake (`R`).
    all_now: AtomicBool,
    /// A manager to check again, and when (after an upgrade).
    rechecks: Mutex<Vec<(Manager, Instant)>>,
    /// Wakes the checks in the background; dropped to end them.
    wake: Mutex<Option<Sender<()>>>,
}

/// Where each manager is: the setting of its name (`false`: off; a path or a list of words: its
/// program), else found on PATH on the systems it is for.
fn places_of(settings: &Value, path: &[PathBuf]) -> BTreeMap<Manager, Place> {
    managers::ALL
        .into_iter()
        .filter_map(|manager| {
            let place = match settings.get(manager.name()) {
                Some(Value::Bool(false)) => Place::Off,
                Some(setting @ (Value::String(_) | Value::Array(_))) => {
                    match Program::from_setting(Some(setting), manager.name(), manager.name()) {
                        Ok(program) => Place::At(program),
                        Err(_) => Place::Missing,
                    }
                }
                _ if !manager.here() => return None,
                _ => manager.locate(path).map_or(Place::Missing, |program| {
                    Place::At(Program {
                        program,
                        before: Vec::new(),
                    })
                }),
            };
            Some((manager, place))
        })
        .collect()
}

/// When the oldest check of the managers `found` was made: what is due next. One never checked
/// is due at once (`i64::MIN`); the checks of managers not found (turned off since) do not count.
fn oldest_check(kept: &Kept, found: &[Manager]) -> i64 {
    found
        .iter()
        .map(|manager| kept.checks.get(manager).map_or(i64::MIN, |check| check.at))
        .min()
        .unwrap_or(i64::MAX)
}

pub fn now_millis() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| {
            i64::try_from(since.as_millis()).unwrap_or(i64::MAX)
        })
}

/// Asks one manager what is out of date. A manager that ends without success yet names packages
/// is believed (npm ends with 1, dnf with 100, when something is out of date); one that names
/// none failed, and says why in its first line.
fn check_one(manager: Manager, program: &Program) -> Check {
    let began = Instant::now();
    let outcome = match program.run(manager.ask_args(), None, &[], CHECK_WITHIN) {
        Err(error) => Outcome::Failed(shortened(&format!("{error:#}"), SAID_MOST)),
        Ok(printed) => match manager.read(&printed.out) {
            Ok(packages) if printed.succeeded || !packages.is_empty() => Outcome::Found(packages),
            Ok(_) => Outcome::Failed(first_said(&printed.err, &printed.out)),
            Err(why) => Outcome::Failed(shortened(
                &format!("{why}: {}", first_said(&printed.err, &printed.out)),
                SAID_MOST,
            )),
        },
    };
    Check {
        at: now_millis(),
        took_ms: u64::try_from(began.elapsed().as_millis()).unwrap_or(u64::MAX),
        outcome,
    }
}

/// The first line a program said, on its standard error first.
fn first_said(err: &str, out: &str) -> String {
    let line = [err, out]
        .into_iter()
        .flat_map(str::lines)
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or_default();
    shortened(&one_line(line), SAID_MOST)
}

/// A command as a tab runs it: the manager's program found (or set), and on Windows a `.cmd` or
/// `.bat` through cmd (a tab starts programs, not scripts).
fn launched(manager: Manager, words: Vec<String>, place: &Place) -> Vec<String> {
    let Some((first, rest)) = words.split_first() else {
        return words;
    };
    if first != manager.name() {
        // sudo: it finds the manager itself.
        return words;
    }
    let program: Vec<String> = match (manager, place) {
        // scoop's setting is the PowerShell it is asked with: its upgrades go by name.
        (Manager::Scoop, _) | (_, Place::Off | Place::Missing) => {
            managers::find(&path_folders(), manager.name()).map_or_else(
                || vec![first.clone()],
                |found| vec![found.to_string_lossy().into_owned()],
            )
        }
        (_, Place::At(program)) => std::iter::once(program.program.to_string_lossy().into_owned())
            .chain(program.before.iter().cloned())
            .collect(),
    };
    let script = Path::new(&program[0])
        .extension()
        .and_then(|ending| ending.to_str())
        .is_some_and(|ending| {
            ending.eq_ignore_ascii_case("cmd") || ending.eq_ignore_ascii_case("bat")
        });
    let mut all = Vec::new();
    if cfg!(windows) && script {
        all.extend(["cmd".to_owned(), "/c".to_owned()]);
    }
    all.extend(program);
    all.extend(rest.iter().cloned());
    all
}

fn path_folders() -> Vec<PathBuf> {
    std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()).collect()
}

/// When, in local time, and how long ago.
fn when(at: i64) -> String {
    let local = chrono::DateTime::from_timestamp_millis(at)
        .map(|at| {
            at.with_timezone(&chrono::Local)
                .format("%Y-%m-%d %H:%M")
                .to_string()
        })
        .unwrap_or_default();
    format!("{local} ({} ago)", ago(at, now_millis()))
}

/// How long ago, said shortly: `5m`, `3h`, `2d`.
pub fn ago(at: i64, now: i64) -> String {
    let minutes = (now - at).max(0) / 60_000;
    match minutes {
        0 => "<1m".to_owned(),
        1..60 => format!("{minutes}m"),
        60..2880 => format!("{}h", minutes / 60),
        _ => format!("{}d", minutes / 1440),
    }
}

impl Plugin {
    fn greeted(hello: &Hello, peer: Peer) -> Self {
        let kept = SharedFile::new(hello.data_dir.as_ref().map(|dir| dir.join(KEPT_FILE)));
        Self {
            peer,
            words: Words::of(hello.chinese()),
            places: places_of(&hello.settings, &path_folders()),
            check_every: Duration::from_secs(
                3600 * hello.number("check_hours", CHECK_HOURS, 1, 168),
            ),
            kept,
            checking: Mutex::new(BTreeSet::new()),
            all_now: AtomicBool::new(false),
            rechecks: Mutex::new(Vec::new()),
            wake: Mutex::new(None),
            hello: hello.clone(),
        }
    }

    /// The window's run: it checks in the background and tells the window. Every other run
    /// (agents, the web page) checks when asked and tells nothing.
    fn watches(&self) -> bool {
        !self.hello.reads_when_asked()
    }

    /// What is kept, as the newest file has it (another run's checks and holds too).
    pub fn kept(&self) -> Kept {
        self.kept.get()
    }

    /// Tells the window the tables and the line changed (a run that is not the window's tells
    /// nothing).
    fn tell(&self, kept: Option<&Kept>) {
        if !self.watches() {
            return;
        }
        self.peer.changed(PACKAGES, None);
        self.peer.changed(MANAGERS, None);
        if let Some(kept) = kept {
            let (text, tone) = self.line(kept);
            self.peer.status(&text, tone);
        }
    }

    fn checking(&self) -> MutexGuard<'_, BTreeSet<Manager>> {
        self.checking.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// What is kept, as the newest file has it.
    pub fn kept_now(&self) -> Kept {
        self.kept()
    }

    fn manifest_of(&self) -> Value {
        let words = self.words;
        let mut packages = json!({
            "id": PACKAGES, "kind": "table", "title": words.packages, "filters": words.filters,
            "details": true,
            "columns": [
                {"id": "name", "title": words.name, "kind": "text", "grow": true},
                {"id": "installed", "title": words.installed, "kind": "text"},
                {"id": "available", "title": words.available, "kind": "text"},
                {"id": "kind", "title": words.kind, "kind": "tag"},
                {"id": "manager", "title": words.manager, "kind": "text"},
                {"id": "source", "title": words.source, "kind": "text"},
                {"id": "held", "title": words.held, "kind": "tag"}
            ]
        });
        if self.hello.host_at_least(0, 25) {
            packages["components"] = json!([{"type": "table", "tree": true}, {"type": "detail"}]);
        }
        if self.hello.host_at_least(0, 22) {
            // Agents read the packages: names and versions.
            packages["agents"] = json!("read");
        }
        let managers = json!({
            "id": MANAGERS, "kind": "table", "title": words.managers, "details": true,
            "columns": [
                {"id": "name", "title": words.manager, "kind": "text"},
                {"id": "state", "title": words.state, "kind": "tag"},
                {"id": "outdated", "title": words.outdated, "kind": "number"},
                {"id": "checked", "title": words.checked, "kind": "time"},
                {"id": "took", "title": words.took, "kind": "text"},
                {"id": "program", "title": words.program, "kind": "text", "grow": true}
            ]
        });
        json!({
            "protocol": rpc::PROTOCOL,
            "name": "updates",
            "title": words.title,
            "version": env!("CARGO_PKG_VERSION"),
            "icon": "UP",
            "accent": "green",
            "views": [packages, managers],
            "actions": [
                {"id": "upgrade", "title": words.upgrade, "key": "u", "on": "item", "views": [PACKAGES]},
                {"id": "upgrade_all", "title": words.upgrade_all, "key": "U", "on": "item", "views": [PACKAGES, MANAGERS]},
                {"id": "hold", "title": words.hold, "key": "i", "on": "item", "views": [PACKAGES]},
                {"id": "refresh", "title": words.refresh, "key": "R", "on": "view", "views": [PACKAGES, MANAGERS]}
            ],
            "tools": tools::offered()
        })
    }

    /// Checks `which` now, side by side, keeps what they found, and tells UnifyTerm.
    fn check(&self, which: &[Manager]) {
        let programs: Vec<(Manager, Program)> = which
            .iter()
            .filter_map(|manager| match self.places.get(manager) {
                Some(Place::At(program)) => Some((*manager, program.clone())),
                _ => None,
            })
            .collect();
        if programs.is_empty() {
            return;
        }
        self.checking()
            .extend(programs.iter().map(|(manager, _)| *manager));
        self.tell(None);
        let found: Vec<(Manager, Check)> = std::thread::scope(|scope| {
            let asked: Vec<_> = programs
                .iter()
                .map(|(manager, program)| {
                    scope.spawn(move || (*manager, check_one(*manager, program)))
                })
                .collect();
            asked
                .into_iter()
                .filter_map(|one| one.join().ok())
                .collect()
        });
        // On the newest file: each manager's check is its own; the holds stay.
        let kept = self
            .kept
            .change(|kept| {
                for (manager, check) in found {
                    kept.checks.insert(manager, check);
                }
                kept.clone()
            })
            .unwrap_or_else(|error| {
                eprintln!("updates: keeping the checks: {error:#}");
                self.kept()
            });
        {
            let mut checking = self.checking();
            for (manager, _) in &programs {
                checking.remove(manager);
            }
        }
        self.tell(Some(&kept));
    }

    /// The line at the top: how many updates, by manager, and which failed.
    fn line(&self, kept: &Kept) -> (String, &'static str) {
        let words = self.words;
        let mut total = 0;
        let mut by = Vec::new();
        let mut failed = Vec::new();
        for (manager, check) in &kept.checks {
            if !matches!(self.places.get(manager), Some(Place::At(_))) {
                continue;
            }
            match &check.outcome {
                Outcome::Found(packages) => {
                    let n = packages
                        .iter()
                        .filter(|package| !kept.is_held(package))
                        .count();
                    if n > 0 {
                        total += n;
                        by.push(format!("{} {n}", manager.name()));
                    }
                }
                Outcome::Failed(_) => failed.push(manager.name()),
            }
        }
        let mut text = if total == 0 {
            words.line_none.to_owned()
        } else {
            fill(
                by_count(total, words.line_update_one, words.line_updates),
                &[("n", &total.to_string()), ("list", &by.join(", "))],
            )
        };
        if !failed.is_empty() {
            text = format!(
                "{text} · {}",
                fill(words.line_failed, &[("names", &failed.join(", "))])
            );
        }
        (text, if failed.is_empty() { "fine" } else { "wrong" })
    }

    /// The managers due now: all of them when `R` asked, or the oldest check is older than
    /// `check_hours` (or a manager found was never checked); else those whose recheck is due.
    fn due(&self) -> Vec<Manager> {
        let found = self.found();
        let every = i64::try_from(self.check_every.as_millis()).unwrap_or(i64::MAX);
        let stale = now_millis().saturating_sub(oldest_check(&self.kept(), &found)) >= every;
        let mut rechecks = self.rechecks.lock().unwrap_or_else(PoisonError::into_inner);
        if self.all_now.swap(false, Ordering::Relaxed) || stale {
            rechecks.clear();
            return found;
        }
        let at = Instant::now();
        let mut due: Vec<Manager> = rechecks
            .iter()
            .filter(|(_, when)| *when <= at)
            .map(|(manager, _)| *manager)
            .collect();
        rechecks.retain(|(_, when)| *when > at);
        due.sort();
        due.dedup();
        due
    }

    /// How long to rest: until the next recheck, or the oldest check grows stale.
    fn rest_for(&self) -> Duration {
        let now = now_millis();
        let oldest = oldest_check(&self.kept(), &self.found()).min(now);
        let elapsed = Duration::from_millis(u64::try_from(now.saturating_sub(oldest)).unwrap_or(0));
        let periodic = self
            .check_every
            .saturating_sub(elapsed)
            .max(Duration::from_secs(1));
        let at = Instant::now();
        self.rechecks
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .map(|(_, when)| when.saturating_duration_since(at))
            .fold(periodic, Duration::min)
    }

    fn watch(&self, woken: &Receiver<()>) {
        let kept = self.kept();
        if !kept.checks.is_empty() {
            let (text, tone) = self.line(&kept);
            self.peer.status(&text, tone);
        }
        loop {
            let due = self.due();
            self.check(&due);
            if !rpc::rest(woken, self.rest_for()) {
                return;
            }
        }
    }

    /// The managers found (or set), which are checked.
    fn found(&self) -> Vec<Manager> {
        self.places
            .iter()
            .filter(|(_, place)| matches!(place, Place::At(_)))
            .map(|(manager, _)| *manager)
            .collect()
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

    fn package(&self, id: &str) -> Result<Package> {
        let mut parts = id.split(SEP);
        let (Some("p"), Some(manager), Some(package)) = (parts.next(), parts.next(), parts.next())
        else {
            bail!("{}", self.words.on_a_package);
        };
        let kept = self.kept();
        Manager::of_name(manager)
            .and_then(|manager| match &kept.checks.get(&manager)?.outcome {
                Outcome::Found(packages) => packages.iter().find(|one| one.id == package).cloned(),
                Outcome::Failed(_) => None,
            })
            .ok_or_else(|| anyhow::anyhow!("{}", self.words.no_package))
    }

    /// The manager an item is of: a manager's row (`m␟name`), a package's (`p␟name␟id`), or a
    /// row of the managers' view (its name).
    fn manager_of(id: &str) -> Option<Manager> {
        let mut parts = id.split(SEP);
        match (parts.next(), parts.next()) {
            (Some("m" | "p"), Some(name)) | (Some(name), None) => Manager::of_name(name),
            _ => None,
        }
    }

    fn place(&self, manager: Manager) -> &Place {
        self.places.get(&manager).unwrap_or(&Place::Missing)
    }

    /// The command `u` runs for a package.
    fn upgrade_command(&self, package: &Package) -> Vec<String> {
        launched(
            package.manager,
            package.manager.upgrade(package),
            self.place(package.manager),
        )
    }

    /// The command `U` runs for a manager, when it has anything to upgrade: everything it has
    /// newer, held ones too. Holding hides a package here only: most managers' "upgrade all"
    /// cannot leave one out, so none is made to.
    fn upgrade_all_command(&self, manager: Manager, kept: &Kept) -> Option<Vec<String>> {
        let Some(Check {
            outcome: Outcome::Found(packages),
            ..
        }) = kept.checks.get(&manager)
        else {
            return None;
        };
        let all: Vec<&Package> = packages.iter().collect();
        (!all.is_empty()).then(|| launched(manager, manager.upgrade_all(&all), self.place(manager)))
    }

    fn rows(&self, params: &Value) -> Result<Value> {
        match rpc::text(params, "view")? {
            PACKAGES => Ok(self.package_rows(params)),
            MANAGERS => Ok(self.manager_rows()),
            other => bail!("no table {other:?}"),
        }
    }

    fn package_rows(&self, params: &Value) -> Value {
        let words = self.words;
        let filter = Filter::named(params.get("filter").and_then(Value::as_str), words);
        let query = params
            .get("query")
            .and_then(Value::as_str)
            .map(|query| query.trim().to_lowercase())
            .filter(|query| !query.is_empty());
        let kept = self.kept().clone();
        let checking = self.checking().clone();
        let mut counts = [0usize; 4];
        let mut rows = Vec::new();
        for (manager, place) in &self.places {
            if !matches!(place, Place::At(_)) {
                continue;
            }
            let check = kept.checks.get(manager);
            let packages: &[Package] = match check.map(|check| &check.outcome) {
                Some(Outcome::Found(packages)) => packages,
                _ => &[],
            };
            let mut children = Vec::new();
            for package in packages {
                let held = kept.is_held(package);
                if query.as_ref().is_some_and(|query| {
                    !package.name.to_lowercase().contains(query)
                        && !package.id.to_lowercase().contains(query)
                }) {
                    continue;
                }
                for (count, one) in counts.iter_mut().zip([
                    Filter::Outdated,
                    Filter::All,
                    Filter::Major,
                    Filter::Held,
                ]) {
                    *count += usize::from(one.takes(package, held));
                }
                if filter.takes(package, held) {
                    children.push(self.package_row(package, held));
                }
            }
            // A manager shows in Outdated and All always (up to date, failing, checking); in the
            // others only with packages there.
            if children.is_empty() && matches!(filter, Filter::Major | Filter::Held) {
                continue;
            }
            if children.is_empty() && query.is_some() {
                continue;
            }
            let outdated = packages
                .iter()
                .filter(|package| !kept.is_held(package))
                .count();
            let summary = if checking.contains(manager) {
                json!({"text": words.checking, "color": "yellow"})
            } else {
                match check.map(|check| &check.outcome) {
                    None => json!(words.checking),
                    Some(Outcome::Failed(why)) => {
                        json!({"text": format!("{}: {}", words.failing, shortened(why, CELL_MOST)), "color": "red"})
                    }
                    Some(Outcome::Found(_)) if outdated == 0 => {
                        json!({"text": words.up_to_date, "color": "green"})
                    }
                    Some(Outcome::Found(_)) => {
                        json!(fill(
                            by_count(outdated, words.updates_one, words.updates_n),
                            &[("n", &outdated.to_string())]
                        ))
                    }
                }
            };
            let manager_id = format!("m{SEP}{}", manager.name());
            rows.push(json!({"id": manager_id, "cells": {
                "name": manager.name(), "available": summary, "manager": manager.name()
            }}));
            for mut child in children {
                child["parent"] = json!(manager_id);
                rows.push(child);
            }
        }
        let counts: serde_json::Map<String, Value> = words
            .filters
            .iter()
            .zip(counts)
            .map(|(name, count)| ((*name).to_owned(), json!(count)))
            .collect();
        json!({"rows": rows, "counts": counts})
    }

    fn jump_tag(&self, package: &Package) -> Value {
        let words = self.words;
        match managers::jump(&package.installed, &package.available) {
            Some("major") => json!({"text": words.major, "color": "red"}),
            Some("minor") => json!({"text": words.minor, "color": "yellow"}),
            Some(_) => json!({"text": words.patch, "color": "green"}),
            None => json!(""),
        }
    }

    fn package_row(&self, package: &Package, held: bool) -> Value {
        let words = self.words;
        json!({"id": format!("p{SEP}{}{SEP}{}", package.manager.name(), package.id), "cells": {
            "name": shortened(&package.name, CELL_MOST),
            "installed": shortened(&package.installed, CELL_MOST),
            "available": shortened(&package.available, CELL_MOST),
            "kind": self.jump_tag(package),
            "manager": package.manager.name(),
            "source": shortened(&package.source, CELL_MOST),
            "held": if held { json!({"text": words.held, "color": "gray"}) } else { json!("") }
        }})
    }

    fn manager_state(&self, manager: Manager, kept: &Kept, checking: &BTreeSet<Manager>) -> Value {
        let words = self.words;
        match self.place(manager) {
            Place::Off => json!({"text": words.off, "color": "gray"}),
            Place::Missing => json!({"text": words.not_found, "color": "gray"}),
            Place::At(_) if checking.contains(&manager) => {
                json!({"text": words.checking, "color": "yellow"})
            }
            Place::At(_) => match kept.checks.get(&manager).map(|check| &check.outcome) {
                None => json!({"text": words.checking, "color": "yellow"}),
                Some(Outcome::Failed(_)) => json!({"text": words.failing, "color": "red"}),
                Some(Outcome::Found(_)) => json!({"text": words.fine, "color": "green"}),
            },
        }
    }

    fn manager_rows(&self) -> Value {
        let kept = self.kept().clone();
        let checking = self.checking().clone();
        let rows: Vec<Value> = self
            .places
            .iter()
            .map(|(manager, place)| {
                let mut cells = json!({
                    "name": manager.name(),
                    "state": self.manager_state(*manager, &kept, &checking),
                    "program": match place {
                        Place::At(program) => program.program.to_string_lossy().into_owned(),
                        _ => String::new(),
                    }
                });
                if let Some(check) = kept
                    .checks
                    .get(manager)
                    .filter(|_| matches!(place, Place::At(_)))
                {
                    cells["checked"] = json!(check.at);
                    cells["took"] = json!(format!(
                        "{:.1}s",
                        Duration::from_millis(check.took_ms).as_secs_f64()
                    ));
                    if let Outcome::Found(packages) = &check.outcome {
                        cells["outdated"] = json!(
                            packages
                                .iter()
                                .filter(|package| !kept.is_held(package))
                                .count()
                        );
                    }
                }
                json!({"id": manager.name(), "cells": cells})
            })
            .collect();
        json!({"rows": rows})
    }

    fn row(&self, params: &Value) -> Result<Value> {
        let view = rpc::text(params, "view")?;
        let id = rpc::text(params, "id")?;
        if view != PACKAGES && view != MANAGERS {
            bail!("no table {view:?}");
        }
        if id.starts_with(&format!("p{SEP}")) {
            return self.package_detail(id);
        }
        let Some(manager) = Self::manager_of(id) else {
            bail!("{}", self.words.no_package);
        };
        Ok(self.manager_detail(manager))
    }

    fn package_detail(&self, id: &str) -> Result<Value> {
        let words = self.words;
        let package = self.package(id)?;
        let kept = self.kept().clone();
        let field = |label: &str, value: &str| json!({"label": label, "value": value});
        let mut fields = vec![
            field(words.manager, package.manager.name()),
            field(words.id, &package.id),
            field(words.installed, &package.installed),
            field(words.available, &package.available),
        ];
        let jump = self.jump_tag(&package);
        if let Some(text) = jump.get("text").and_then(Value::as_str) {
            fields.push(field(words.kind, text));
        }
        if !package.source.is_empty() {
            fields.push(field(words.source, &package.source));
        }
        if kept.is_held(&package) {
            fields.push(field(words.held, words.held));
        }
        fields.push(field(
            words.command,
            &self.upgrade_command(&package).join(" "),
        ));
        if let Some(check) = kept.checks.get(&package.manager) {
            fields.push(field(words.checked, &when(check.at)));
        }
        Ok(json!({"title": package.name, "fields": fields}))
    }

    fn manager_detail(&self, manager: Manager) -> Value {
        let words = self.words;
        let kept = self.kept().clone();
        let field = |label: &str, value: &str| json!({"label": label, "value": value});
        let mut fields = vec![field(words.manager, manager.name())];
        let mut text = String::new();
        match self.place(manager) {
            Place::Off => text = fill(words.off_note, &[("name", manager.name())]),
            Place::Missing => {
                text = fill(words.not_found_note, &[("name", manager.name())]);
                if manager == Manager::Cargo {
                    text = format!("{text}\n\n{}", words.cargo_note);
                }
            }
            Place::At(program) => {
                let asked: Vec<String> =
                    std::iter::once(program.program.to_string_lossy().into_owned())
                        .chain(program.before.iter().cloned())
                        .chain(manager.ask_args().iter().map(|arg| (*arg).to_owned()))
                        .collect();
                fields.push(field(words.asked_with, &asked.join(" ")));
                if let Some(command) = self.upgrade_all_command(manager, &kept) {
                    fields.push(field(words.upgrade_all_command, &command.join(" ")));
                }
                if let Some(check) = kept.checks.get(&manager) {
                    fields.push(field(words.checked, &when(check.at)));
                    fields.push(field(
                        words.took,
                        &format!("{:.1}s", Duration::from_millis(check.took_ms).as_secs_f64()),
                    ));
                    if let Outcome::Failed(why) = &check.outcome {
                        fields.push(field(words.failure, why));
                    }
                }
            }
        }
        let mut detail = json!({"title": manager.name(), "fields": fields});
        if !text.is_empty() {
            detail["text"] = json!(text);
        }
        detail
    }

    fn act(&self, params: &Value) -> Result<Value> {
        let words = self.words;
        let action = rpc::text(params, "action")?;
        if action == "refresh" {
            if self.watches() {
                self.all_now.store(true, Ordering::Relaxed);
                self.wake();
                return Ok(json!({"note": words.checking_now}));
            }
            // Nothing checks in the background here: checked now, answered when done.
            self.check(&self.found());
            return Ok(json!({"note": words.checked_now}));
        }
        let id = rpc::text(params, "item")?;
        match action {
            "upgrade" => {
                let package = self.package(id)?;
                let command = self.upgrade_command(&package);
                self.recheck(package.manager);
                Ok(
                    json!({"note": words.upgrade_opened, "tab": {"title": package.name, "command": command}}),
                )
            }
            "upgrade_all" => {
                let Some(manager) = Self::manager_of(id) else {
                    bail!("{}", words.no_package);
                };
                let kept = self.kept().clone();
                let Some(command) = self.upgrade_all_command(manager, &kept) else {
                    bail!("{}", words.nothing_to_upgrade);
                };
                self.recheck(manager);
                Ok(
                    json!({"note": words.upgrade_opened, "tab": {"title": manager.name(), "command": command}}),
                )
            }
            "hold" => {
                let package = self.package(id)?;
                let key = held_key(&package);
                // On the newest file: the other run's holds and checks stay.
                let (kept, now_held) = self.kept.change(|kept| {
                    let now_held = kept.held.insert(key.clone());
                    if !now_held {
                        kept.held.remove(&key);
                    }
                    (kept.clone(), now_held)
                })?;
                self.tell(Some(&kept));
                Ok(json!({"note": if now_held { words.now_held } else { words.released }}))
            }
            other => bail!("no action {other:?}"),
        }
    }

    /// Checks a manager again after an upgrade: its tab is the person's, and UnifyTerm does not
    /// say when it ends.
    fn recheck(&self, manager: Manager) {
        if !self.watches() {
            // Nothing checks in the background here: refresh checks it.
            return;
        }
        let at = Instant::now();
        self.rechecks
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .extend(RECHECKS.iter().map(|after| (manager, at + *after)));
        self.wake();
    }
}

struct Shared(Arc<Plugin>);

impl rpc::Plugin for Shared {
    fn manifest(&self) -> Value {
        self.0.manifest_of()
    }

    fn answer(&self, method: &str, params: &Value) -> std::result::Result<Value, Refusal> {
        let plugin = &self.0;
        if !plugin.hello.person_acts() && method == "action/run" {
            return Err(anyhow::anyhow!("{}", plugin.words.agents_only_read).into());
        }
        match method {
            "rows/list" => Ok(plugin.rows(params)?),
            "row/get" => Ok(plugin.row(params)?),
            "action/run" => Ok(plugin.act(params)?),
            "tool/call" => Ok(tools::call(plugin, params)),
            other => Err(Refusal::no_method(other)),
        }
    }

    /// For the web page: what the window checked, read from the newest file; refresh checks
    /// now; a hold kept on the newest file; nothing told.
    fn knows_web(&self) -> bool {
        true
    }

    fn start(self: Arc<Self>) {
        let plugin = Arc::clone(&self.0);
        if !plugin.watches() {
            return;
        }
        let (wake, woken) = std::sync::mpsc::channel();
        *plugin.wake.lock().unwrap_or_else(PoisonError::into_inner) = Some(wake);
        std::thread::spawn(move || plugin.watch(&woken));
    }

    fn stop(&self) {
        self.0
            .wake
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
    }
}

fn main() {
    rpc::serve("unifyterm-updates", |hello, peer| {
        Shared(Arc::new(Plugin::greeted(hello, peer)))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn package(manager: Manager, id: &str, installed: &str, available: &str) -> Package {
        Package {
            manager,
            id: id.into(),
            name: id.into(),
            installed: installed.into(),
            available: available.into(),
            source: String::new(),
        }
    }

    #[test]
    fn the_settings_turn_a_manager_off_or_name_its_program() {
        let places = places_of(
            &json!({"npm": false, "brew": ["fake", "brew"], "rustup": 5}),
            &[],
        );
        assert_eq!(places.get(&Manager::Npm), Some(&Place::Off));
        assert_eq!(
            places.get(&Manager::Brew),
            Some(&Place::At(Program {
                program: PathBuf::from("fake"),
                before: vec!["brew".into()]
            })),
            "named: used on any system"
        );
        assert_eq!(
            places.get(&Manager::Rustup),
            Some(&Place::Missing),
            "not on an empty PATH"
        );
        assert_eq!(
            places.contains_key(&Manager::Apt),
            cfg!(target_os = "linux"),
            "apt only on Linux"
        );
    }

    #[test]
    fn filters_take_their_packages() {
        let major = package(Manager::Npm, "a", "1.0.0", "2.0.0");
        let minor = package(Manager::Npm, "b", "1.0.0", "1.1.0");
        assert!(Filter::Major.takes(&major, false) && !Filter::Major.takes(&minor, false));
        assert!(!Filter::Outdated.takes(&major, true) && Filter::Held.takes(&major, true));
        assert!(Filter::All.takes(&major, true) && Filter::All.takes(&minor, false));
    }

    #[test]
    fn a_tab_runs_the_program_found_and_sudo_finds_its_own() {
        let set = Place::At(Program {
            program: PathBuf::from("/opt/fake"),
            before: vec!["npm".into()],
        });
        let npm = package(Manager::Npm, "@demo/cli", "1", "2");
        assert_eq!(
            launched(Manager::Npm, Manager::Npm.upgrade(&npm), &set),
            ["/opt/fake", "npm", "install", "-g", "@demo/cli@latest"]
        );
        let apt = package(Manager::Apt, "demo", "1", "2");
        assert_eq!(
            launched(Manager::Apt, Manager::Apt.upgrade(&apt), &set)[0],
            "sudo"
        );
        if cfg!(windows) {
            let script = Place::At(Program {
                program: PathBuf::from(r"C:\demo\npm.cmd"),
                before: Vec::new(),
            });
            assert_eq!(
                launched(Manager::Npm, Manager::Npm.upgrade(&npm), &script)[..3],
                ["cmd", "/c", r"C:\demo\npm.cmd"]
            );
        }
    }

    #[test]
    fn only_the_managers_found_make_a_check_due() {
        let check = |at| Check {
            at,
            took_ms: 0,
            outcome: Outcome::Found(Vec::new()),
        };
        let kept = Kept {
            checks: BTreeMap::from([(Manager::Winget, check(5)), (Manager::Npm, check(100))]),
            held: BTreeSet::new(),
        };
        assert_eq!(
            oldest_check(&kept, &[Manager::Npm]),
            100,
            "winget, turned off, does not count"
        );
        assert_eq!(oldest_check(&kept, &[Manager::Npm, Manager::Winget]), 5);
        assert_eq!(
            oldest_check(&kept, &[Manager::Npm, Manager::Brew]),
            i64::MIN,
            "never checked: due"
        );
        assert_eq!(
            oldest_check(&kept, &[]),
            i64::MAX,
            "nothing found: never due"
        );
    }

    #[test]
    fn ago_is_said_shortly() {
        assert_eq!(ago(0, 30_000), "<1m");
        assert_eq!(ago(0, 5 * 60_000), "5m");
        assert_eq!(ago(0, 3 * 3_600_000), "3h");
        assert_eq!(ago(0, 72 * 3_600_000), "3d");
    }
}
