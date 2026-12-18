//! UnifyTerm's jobs plugin: the scheduled jobs of the person's XXL-Job admins (their executors,
//! schedules, states, last and next runs), the runs of the last day with their trigger messages
//! and logs, and a job run once when the person says so (`docs/design-jobs.md`).
//!
//! In a window's run the admins are read in the background every `refresh_seconds`, answered
//! from the last read, and UnifyTerm is told when they changed; a run's log is read when its
//! details are asked. A run for agents (`ut mcp`) reads when a tool is called, acts only through
//! `jobs_run` after the person says yes, and writes nothing to the plugin's folder.

mod kept;
mod tools;
mod words;
mod xxl;

use std::collections::{BTreeMap, HashMap};
use std::fmt::Write as _;
use std::panic::AssertUnwindSafe;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result, bail};
use serde_json::{Value, json};
use ut_plugin_kit::kept::Kept;
use ut_plugin_kit::rpc::{self, ASKED_WITHIN, Hello, Peer, Refusal, StartedFor};
use ut_plugin_kit::sources::{self, Asked, Entry, FieldValue};
use ut_plugin_kit::text::{fill, one_line, shortened};

use crate::kept::Admin;
use crate::words::Words;
use crate::xxl::{Client, Job, Outcome, Run, Target};

pub const ADMINS: &str = "admins";
pub const JOBS: &str = "jobs";
pub const RUNS: &str = "runs";
/// One job's runs, opened from its row (`L`).
pub const JOB_RUNS: &str = "job_runs";
/// Separates the parts of a row's id (no admin's name holds it: it is a control character).
const SEP: char = '\u{1f}';
const REFRESH_DEFAULT: u64 = 30;
const REFRESH_LEAST: u64 = 10;
const REFRESH_MOST: u64 = 3600;
const RUNS_HOURS_DEFAULT: u64 = 24;
const RUNS_HOURS_MOST: u64 = 168;
const HOUR_MILLIS: i64 = 60 * 60 * 1000;
/// A read of one admin (its three lists, paged).
pub const READ_WITHIN: Duration = Duration::from_secs(30);
/// Asking UnifyTerm for a secret, or to open a page.
const SECRET_WITHIN: Duration = Duration::from_secs(5);
/// A job's last runs its details show.
const RECENT_RUNS: usize = 5;
/// Characters of an admin's failure shown in a row.
const REASON_MOST: usize = 300;
/// UnifyTerm versions: sources views, views agents read, numbers above a table (and trees), views
/// opened from a row, counts beside the filters.
const SOURCES_FROM: (u64, u64) = (0, 21);
const AGENTS_FROM: (u64, u64) = (0, 22);
const NUMBERS_FROM: (u64, u64) = (0, 25);
const OPENED_FROM: (u64, u64) = (0, 26);
const COUNTS_FROM: (u64, u64) = (0, 32);

fn guard<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

pub fn now_millis() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

/// A time in this machine's zone, to the second.
pub fn when_text(millis: i64) -> String {
    chrono::DateTime::from_timestamp_millis(millis)
        .map(|time| {
            time.with_timezone(&chrono::Local)
                .format("%Y-%m-%d %H:%M:%S")
                .to_string()
        })
        .unwrap_or_default()
}

/// A span as people say it: `850 ms`, `12 s`, `3 m 5 s`, `2 h 10 m`.
pub fn took_text(millis: i64) -> String {
    let seconds = millis / 1000;
    if millis < 1000 {
        format!("{} ms", millis.max(0))
    } else if seconds < 60 {
        format!("{seconds} s")
    } else if seconds < 3600 {
        format!("{} m {} s", seconds / 60, seconds % 60)
    } else {
        format!("{} h {} m", seconds / 3600, seconds / 60 % 60)
    }
}

/// What one admin's last read came to.
#[derive(Debug, Clone, Default)]
pub struct Snapshot {
    /// When it was read last (or failed), in milliseconds.
    pub at: Option<i64>,
    pub read: Option<Arc<xxl::Read>>,
    pub error: Option<String>,
}

/// One admin as read: what it is, and its last read.
#[derive(Debug, Clone)]
pub struct Facts {
    pub admin: Admin,
    pub snapshot: Snapshot,
}

impl Facts {
    /// Its runs by job, newest first.
    fn runs_by_job(&self) -> HashMap<i64, Vec<&Run>> {
        let mut by_job: HashMap<i64, Vec<&Run>> = HashMap::new();
        if let Some(read) = &self.snapshot.read {
            for run in &read.runs {
                by_job.entry(run.job_id).or_default().push(run);
            }
        }
        by_job
    }

    fn job(&self, id: i64) -> Option<&Job> {
        self.snapshot
            .read
            .as_ref()
            .and_then(|read| read.jobs.iter().find(|job| job.id == id))
    }

    fn group_title(&self, id: i64) -> String {
        self.snapshot
            .read
            .as_ref()
            .and_then(|read| read.groups.iter().find(|group| group.id == id))
            .map(|group| group_text(&group.title, &group.appname))
            .unwrap_or_default()
    }
}

fn group_text(title: &str, appname: &str) -> String {
    if title.is_empty() || title == appname {
        appname.to_owned()
    } else {
        format!("{title} ({appname})")
    }
}

/// The jobs view's filters, in the order of `Words::job_filters`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum JobFilter {
    All,
    Failed,
    Running,
    Stopped,
}

impl JobFilter {
    const ALL: [Self; 4] = [Self::All, Self::Failed, Self::Running, Self::Stopped];

    fn holds(self, job: &Job, last: Option<&Run>) -> bool {
        let outcome = last.map(Run::outcome);
        match self {
            Self::All => true,
            Self::Failed => outcome == Some(Outcome::Failed),
            Self::Running => outcome == Some(Outcome::Running),
            Self::Stopped => !job.running(),
        }
    }
}

/// The runs views' filters, in the order of `Words::run_filters`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RunFilter {
    All,
    Failed,
    Running,
}

impl RunFilter {
    const ALL: [Self; 3] = [Self::All, Self::Failed, Self::Running];

    fn holds(self, run: &Run) -> bool {
        match self {
            Self::All => true,
            Self::Failed => run.outcome() == Outcome::Failed,
            Self::Running => run.outcome() == Outcome::Running,
        }
    }
}

/// Which of `filters` is named `name` (none, or one unknown: the first, All).
fn filter_at(filters: &[&str], name: Option<&str>) -> usize {
    name.and_then(|name| filters.iter().position(|one| *one == name))
        .unwrap_or(0)
}

/// A client of one admin, held between calls, one call at a time.
type Slot = Arc<Mutex<Option<(Admin, Client)>>>;

pub struct Plugin {
    peer: Peer,
    pub words: &'static Words,
    hello: Hello,
    folder: Option<PathBuf>,
    /// Admins from the settings, and why the others were not taken.
    named: Vec<Admin>,
    problems: Vec<String>,
    /// The admins added here, kept in the folder and shared with the other runs.
    added: Kept<Vec<Admin>>,
    refresh: Duration,
    runs_hours: i64,
    known: Mutex<BTreeMap<String, Snapshot>>,
    clients: Mutex<BTreeMap<String, Slot>>,
    wake: Mutex<Option<Sender<()>>>,
    /// The job whose runs the view `job_runs` shows: the one `L` or `r` was last on. (A table
    /// opened from a row is not told the row: UnifyTerm puts its cursor on the item `open` names.)
    shown_job: Mutex<Option<(String, i64)>>,
    /// The admins not read until `R`: another login of their user ends the plugin's session.
    paused: Mutex<std::collections::BTreeSet<String>>,
    /// Counts the person's `R` and changes of admins, each made while `known` is held: a read
    /// begun before one is of what was, and neither writes over what comes after it nor pauses an
    /// admin the person just let read again.
    asked_again: AtomicU64,
}

impl Plugin {
    fn greeted(hello: &Hello, peer: Peer) -> Self {
        let words = Words::of(hello.chinese());
        let (named, problems) = named_admins(hello.settings.get("admins"), words);
        let folder = hello.data_dir.clone();
        let added = Kept::new(folder.as_ref().map(|dir| dir.join(kept::ADDED_FILE)));
        let hours = hello.number("runs_hours", RUNS_HOURS_DEFAULT, 1, RUNS_HOURS_MOST);
        Self {
            peer,
            words,
            hello: hello.clone(),
            folder,
            named,
            problems,
            added,
            refresh: Duration::from_secs(hello.number(
                "refresh_seconds",
                REFRESH_DEFAULT,
                REFRESH_LEAST,
                REFRESH_MOST,
            )),
            runs_hours: i64::try_from(hours).unwrap_or(1),
            known: Mutex::new(BTreeMap::new()),
            clients: Mutex::new(BTreeMap::new()),
            wake: Mutex::new(None),
            shown_job: Mutex::new(None),
            paused: Mutex::default(),
            asked_again: AtomicU64::new(0),
        }
    }

    /// A run for agents: what only the person may see (a job's parameter) is hidden.
    pub fn for_tools(&self) -> bool {
        self.hello.started_for == StartedFor::Tools
    }

    /// The window's run: it reads in rounds and tells the window. Every other run (agents, the
    /// web page) reads when asked and tells nothing.
    fn watches(&self) -> bool {
        !self.hello.reads_when_asked()
    }

    fn at_least(&self, (major, minor): (u64, u64)) -> bool {
        self.hello.host_at_least(major, minor)
    }

    /// Every admin: the settings', then those added here (by any run: the newest file).
    pub fn admins(&self) -> Vec<Admin> {
        let mut all = self.named.clone();
        for one in usable(self.added.get()) {
            if !all.iter().any(|named| named.name == one.name) {
                all.push(one);
            }
        }
        all
    }

    pub fn admin(&self, name: &str) -> Result<Admin> {
        self.admins()
            .into_iter()
            .find(|one| one.name == name)
            .with_context(|| fill(self.words.no_admin, &[("name", name)]))
    }

    /// The admin an agent means: the one named, or the only one.
    pub fn admin_meant(&self, name: Option<&str>) -> Result<Admin> {
        if let Some(name) = name {
            return self.admin(name);
        }
        let mut all = self.admins();
        match all.len() {
            0 => bail!("{}", self.words.no_admins),
            1 => Ok(all.remove(0)),
            _ => bail!("{}", self.words.which_admin),
        }
    }

    pub fn ask_person(&self, message: &str, within: Duration) -> Option<bool> {
        let answer = self
            .peer
            .ask("person/confirm", &json!({"message": message}), within)
            .ok()?;
        match answer.get("answer").and_then(Value::as_str) {
            Some("yes") => Some(true),
            Some("no") => Some(false),
            _ => None,
        }
    }

    // ---- Connecting and reading ----

    /// Where and as whom `admin` is reached: its password from UnifyTerm's secrets or from the
    /// environment variable the settings name.
    fn target(&self, admin: &Admin) -> Result<Target> {
        let words = self.words;
        let password = if let Some(name) = &admin.password_secret {
            match self.peer.secret(name, SECRET_WITHIN) {
                Ok(Some(value)) => Some(value),
                Ok(None) => bail!("{}", words.secret_gone),
                Err(error) => bail!("{}: {error:#}", words.secret_unread),
            }
        } else if let Some(name) = &admin.password_env {
            Some(
                std::env::var(name)
                    .ok()
                    .with_context(|| fill(words.env_unset, &[("name", name)]))?,
            )
        } else {
            None
        };
        Ok(Target {
            address: admin.address.clone(),
            user: admin.user.clone(),
            password,
        })
    }

    /// Runs `work` with `admin`'s client (logged in first when there is none), one call at a
    /// time; a client whose call failed is let go.
    pub fn with_client<T>(
        &self,
        admin: &Admin,
        until: Instant,
        work: impl FnOnce(&mut Client, Instant) -> Result<T>,
    ) -> Result<T> {
        let slot = Arc::clone(guard(&self.clients).entry(admin.name.clone()).or_default());
        let mut held = loop {
            match slot.try_lock() {
                Ok(held) => break held,
                Err(std::sync::TryLockError::Poisoned(poisoned)) => break poisoned.into_inner(),
                Err(std::sync::TryLockError::WouldBlock) => {
                    if Instant::now() >= until {
                        bail!("{}", self.words.busy);
                    }
                    std::thread::sleep(Duration::from_millis(50));
                }
            }
        };
        if held.as_ref().is_some_and(|(of, _)| of != admin) {
            *held = None;
        }
        if held.is_none() {
            let target = self.target(admin)?;
            let client = unpanicked(|| Client::connect(&target, until))?;
            *held = Some((admin.clone(), client));
        }
        let Some((_, client)) = held.as_mut() else {
            bail!("{}", self.words.busy);
        };
        let done = unpanicked(|| work(client, until));
        if done.is_err() {
            *held = None;
        }
        done
    }

    fn read_one(&self, admin: &Admin, within: Duration) {
        // Its session was taken by another login: no login again (it would end that one) until
        // the person reads again.
        if guard(&self.paused).contains(&admin.name) {
            return;
        }
        let asked_again = self.asked_again.load(Ordering::SeqCst);
        let since = now_millis() - self.runs_hours * HOUR_MILLIS;
        let read = self.with_client(admin, Instant::now() + within, |client, until| {
            client.read(since, until)
        });
        let mut known = guard(&self.known);
        if self.asked_again.load(Ordering::SeqCst) != asked_again {
            return;
        }
        if read
            .as_ref()
            .is_err_and(anyhow::Error::is::<xxl::SessionTaken>)
        {
            guard(&self.paused).insert(admin.name.clone());
        }
        let entry = known.entry(admin.name.clone()).or_default();
        entry.at = Some(now_millis());
        match read {
            Ok(read) => {
                entry.read = Some(Arc::new(read));
                entry.error = None;
            }
            Err(error) => {
                entry.error = Some(shortened(&one_line(&format!("{error:#}")), REASON_MOST));
            }
        }
    }

    /// Reads every admin, side by side.
    pub fn read_all(&self, within: Duration) {
        let admins = self.admins();
        std::thread::scope(|scope| {
            for admin in &admins {
                scope.spawn(move || self.read_one(admin, within));
            }
        });
        let names: Vec<String> = admins.into_iter().map(|admin| admin.name).collect();
        guard(&self.known).retain(|name, _| names.contains(name));
    }

    /// A run for agents: reads the admins not read within `refresh_seconds`.
    pub fn read_if_old(&self) {
        let fresh = i64::try_from(self.refresh.as_millis()).unwrap_or(i64::MAX);
        let now = now_millis();
        let old = {
            let known = guard(&self.known);
            self.admins().into_iter().any(|admin| {
                known
                    .get(&admin.name)
                    .and_then(|snapshot| snapshot.at)
                    .is_none_or(|at| now - at >= fresh)
            })
        };
        if old {
            self.read_all(READ_WITHIN);
        }
    }

    pub fn facts(&self) -> Vec<Facts> {
        let known = guard(&self.known);
        self.admins()
            .into_iter()
            .map(|admin| Facts {
                snapshot: known.get(&admin.name).cloned().unwrap_or_default(),
                admin,
            })
            .collect()
    }

    pub fn facts_of(&self, name: &str) -> Result<Facts> {
        self.facts()
            .into_iter()
            .find(|facts| facts.admin.name == name)
            .with_context(|| fill(self.words.no_admin, &[("name", name)]))
    }

    fn wake(&self) {
        if let Some(wake) = guard(&self.wake).as_ref() {
            let _ = wake.send(());
        }
    }

    /// Reads again soon: the window's rounds woken, else (no rounds) now.
    fn read_soon(&self) {
        if self.watches() {
            self.wake();
        } else {
            self.read_all(READ_WITHIN);
        }
    }

    fn watch(&self, woken: &Receiver<()>) {
        loop {
            self.read_all(READ_WITHIN);
            for view in [JOBS, RUNS, JOB_RUNS, ADMINS] {
                self.peer.changed(view, None);
            }
            if !rpc::rest(woken, self.refresh) {
                return;
            }
        }
    }

    // ---- The manifest ----

    fn manifest_of(&self) -> Value {
        let words = self.words;
        let many = self.admins().len() > 1;
        let job_columns = json!([
            {"id": "description", "title": words.description, "kind": "text", "grow": true},
            {"id": "id", "title": words.id, "kind": "number"},
            {"id": "schedule", "title": words.schedule, "kind": "text"},
            {"id": "state", "title": words.state, "kind": "tag"},
            {"id": "last_run", "title": words.last_run, "kind": "time"},
            {"id": "result", "title": words.result, "kind": "tag"},
            {"id": "next_run", "title": words.next_run, "kind": "time"},
            {"id": "handler", "title": words.handler, "kind": "text"},
            {"id": "owner", "title": words.owner, "kind": "text"}
        ]);
        let mut run_columns = vec![
            json!({"id": "when", "title": words.when, "kind": "time"}),
            json!({"id": "job", "title": words.job, "kind": "text", "grow": true}),
            json!({"id": "executor", "title": words.executor, "kind": "text"}),
            json!({"id": "trigger", "title": words.trigger, "kind": "tag"}),
            json!({"id": "handle", "title": words.handle, "kind": "tag"}),
            json!({"id": "took", "title": words.took, "kind": "text"}),
            json!({"id": "retries", "title": words.retries, "kind": "number"}),
            json!({"id": "alarm", "title": words.alarm, "kind": "text"}),
        ];
        if many {
            run_columns.push(json!({"id": "admin", "title": words.admin, "kind": "text"}));
        }
        let mut jobs = json!({"id": JOBS, "kind": "table", "title": words.jobs,
                              "filters": words.job_filters, "details": true, "columns": job_columns});
        let mut runs = json!({"id": RUNS, "kind": "table", "title": words.runs,
                              "filters": words.run_filters, "details": true, "columns": run_columns});
        if self.at_least(NUMBERS_FROM) {
            // Numbers over the table; the jobs as a tree (admin, executor, job).
            jobs["components"] =
                json!([{"type": "stats"}, {"type": "table", "tree": true}, {"type": "detail"}]);
            runs["components"] = json!([{"type": "stats"}, {"type": "table"}, {"type": "detail"}]);
        }
        if self.at_least(AGENTS_FROM) {
            // Agents read the rows and details (never a job's parameter: see `job_details`).
            jobs["agents"] = json!("read");
            runs["agents"] = json!("read");
        }
        let mut views = vec![jobs, runs.clone()];
        let mut actions = vec![
            json!({"id": "run", "title": words.run, "key": "r", "on": "item",
            "views": [JOBS], "sends": true, "confirm": words.run_confirm,
            "input": {"form": {"title": words.run_title, "submit": words.run, "fields": [
                {"id": "parameter", "label": words.parameter, "kind": "multiline", "hint": words.parameter_hint},
                {"id": "address", "label": words.address_once, "kind": "text", "hint": words.address_once_hint}
            ]}}}),
        ];
        let mut paged = vec![JOBS, RUNS];
        if self.at_least(OPENED_FROM) {
            runs["id"] = json!(JOB_RUNS);
            runs["title"] = json!(words.job_runs);
            runs["opened"] = json!("from-item");
            views.push(runs);
            actions.push(
                json!({"id": "runs", "title": words.job_runs, "key": "L", "on": "item",
                                "views": [JOBS]}),
            );
            paged.push(JOB_RUNS);
        }
        actions.push(
            json!({"id": "page", "title": words.page, "key": "T", "on": "item",
                            "views": paged}),
        );
        let mut refreshed = vec![JOBS, RUNS];
        if self.at_least(SOURCES_FROM) {
            views.push(json!({"id": ADMINS, "kind": "sources", "title": words.admins,
                "components": [sources::component(&self.fields(), &["address", "user", "password"], false)]}));
            refreshed.push(ADMINS);
        }
        actions.push(
            json!({"id": "refresh", "title": words.refresh, "key": "R", "on": "view",
                            "views": refreshed}),
        );
        json!({
            "protocol": rpc::PROTOCOL,
            "name": "jobs",
            "title": words.title,
            "version": env!("CARGO_PKG_VERSION"),
            "icon": "JB",
            "accent": "yellow",
            "views": views,
            "actions": actions,
            "tools": tools::offered(),
        })
    }

    fn fields(&self) -> Value {
        let words = self.words;
        json!([
            {"id": "name", "label": words.name, "kind": "text", "required": true},
            {"id": "address", "label": words.address, "kind": "text", "required": true, "hint": words.address_hint},
            {"id": "user", "label": words.user, "kind": "text"},
            {"id": "password", "label": words.password, "kind": "secret"}
        ])
    }

    // ---- Rows ----

    fn rows(&self, params: &Value) -> Result<Value> {
        if !self.watches() {
            self.read_if_old();
        }
        let view = rpc::text(params, "view")?;
        let filter = params.get("filter").and_then(Value::as_str);
        match view {
            JOBS => Ok(self.job_rows(filter)),
            RUNS => Ok(self.run_rows(filter, None)),
            JOB_RUNS => Ok(self.run_rows(filter, Some(&self.shown_job()?))),
            other => bail!("no view {other:?}"),
        }
    }

    fn job_rows(&self, filter: Option<&str>) -> Value {
        let words = self.words;
        let filter = JobFilter::ALL[filter_at(&words.job_filters, filter)];
        let all = self.facts();
        let many = all.len() > 1;
        let mut rows = Vec::new();
        let mut counts: BTreeMap<&str, u64> =
            words.job_filters.iter().map(|name| (*name, 0)).collect();
        for facts in &all {
            let by_job = facts.runs_by_job();
            let admin_row = admin_id(&facts.admin.name);
            // Shown when there are several, when one fails, and when its read was cut short (the
            // rows below are not all).
            let cut = facts.snapshot.read.as_ref().is_some_and(|read| read.cut);
            if many || cut || facts.snapshot.error.is_some() {
                let mut row = json!({"id": admin_row, "cells": {
                    "description": facts.admin.name, "state": self.admin_state(facts)}});
                if facts.snapshot.error.is_some() {
                    row["tone"] = json!("red");
                }
                rows.push(row);
            }
            let Some(read) = &facts.snapshot.read else {
                continue;
            };
            for group in &read.groups {
                let jobs: Vec<&Job> = read
                    .jobs
                    .iter()
                    .filter(|job| job.group == group.id)
                    .collect();
                for job in &jobs {
                    let last = by_job.get(&job.id).and_then(|runs| runs.first().copied());
                    for (at, one) in JobFilter::ALL.iter().enumerate() {
                        if one.holds(job, last) {
                            *counts.entry(words.job_filters[at]).or_default() += 1;
                        }
                    }
                }
                let shown: Vec<&&Job> = jobs
                    .iter()
                    .filter(|job| {
                        filter.holds(
                            job,
                            by_job.get(&job.id).and_then(|runs| runs.first().copied()),
                        )
                    })
                    .collect();
                if shown.is_empty() && filter != JobFilter::All {
                    continue;
                }
                let mut row = json!({"id": group_id(&facts.admin.name, group.id), "cells": {
                    "description": group_text(&group.title, &group.appname),
                    "state": self.addresses_state(group)}});
                if many || facts.snapshot.error.is_some() {
                    row["parent"] = json!(admin_row);
                }
                rows.push(row);
                for job in shown {
                    let last = by_job.get(&job.id).and_then(|runs| runs.first().copied());
                    rows.push(self.job_row(facts, job, last));
                }
            }
        }
        let mut answer = json!({"rows": rows});
        if self.at_least(COUNTS_FROM) {
            answer["counts"] = json!(counts);
        }
        answer
    }

    fn job_row(&self, facts: &Facts, job: &Job, last: Option<&Run>) -> Value {
        let words = self.words;
        let mut cells = json!({
            "description": job.desc,
            "id": job.id,
            "schedule": job.schedule(),
            "state": if job.running() { words.scheduled } else { words.stopped },
            "handler": job.executor_handler,
            "owner": job.author,
        });
        if let Some(run) = last {
            if let Some(at) = run.triggered_at() {
                cells["last_run"] = json!(at);
            }
            cells["result"] = json!(self.outcome_word(run.outcome()));
        }
        if job.running() && job.trigger_next_time > 0 {
            cells["next_run"] = json!(job.trigger_next_time);
        }
        let mut row = json!({"id": job_id(&facts.admin.name, job.id),
                             "parent": group_id(&facts.admin.name, job.group),
                             "cells": cells});
        if last.is_some_and(|run| run.outcome() == Outcome::Failed) {
            row["tone"] = json!("red");
        }
        row
    }

    fn run_rows(&self, filter: Option<&str>, job: Option<&(String, i64)>) -> Value {
        let words = self.words;
        let filter = RunFilter::ALL[filter_at(&words.run_filters, filter)];
        let all = self.facts();
        let many = all.len() > 1;
        let mut rows: Vec<(i64, Value)> = Vec::new();
        let mut counts: BTreeMap<&str, u64> =
            words.run_filters.iter().map(|name| (*name, 0)).collect();
        for facts in &all {
            if job.is_some_and(|(admin, _)| *admin != facts.admin.name) {
                continue;
            }
            let Some(read) = &facts.snapshot.read else {
                continue;
            };
            for run in &read.runs {
                if job.is_some_and(|(_, id)| *id != run.job_id) {
                    continue;
                }
                for (at, one) in RunFilter::ALL.iter().enumerate() {
                    if one.holds(run) {
                        *counts.entry(words.run_filters[at]).or_default() += 1;
                    }
                }
                if filter.holds(run) {
                    rows.push((
                        run.triggered_at().unwrap_or_default(),
                        self.run_row(facts, run, many),
                    ));
                }
            }
        }
        // Newest first across admins (each admin's runs come newest first).
        rows.sort_by_key(|(at, _)| std::cmp::Reverse(*at));
        let mut answer = json!({"rows": rows.into_iter().map(|(_, row)| row).collect::<Vec<_>>()});
        if self.at_least(COUNTS_FROM) {
            answer["counts"] = json!(counts);
        }
        answer
    }

    fn run_row(&self, facts: &Facts, run: &Run, many: bool) -> Value {
        let words = self.words;
        let job = facts
            .job(run.job_id)
            .map_or_else(|| format!("#{}", run.job_id), |job| job.desc.clone());
        let mut cells = json!({
            "job": job,
            "executor": run.executor_address,
            "trigger": self.trigger_word(run),
            "handle": self.handle_word(run),
            "retries": run.executor_fail_retry_count,
            "alarm": self.alarm_word(run.alarm_status),
        });
        if let Some(at) = run.triggered_at() {
            cells["when"] = json!(at);
            if let Some(done) = run.handled_at() {
                cells["took"] = json!(took_text(done - at));
            }
        }
        if many {
            cells["admin"] = json!(facts.admin.name);
        }
        let mut row = json!({"id": run_id(&facts.admin.name, run.id), "cells": cells});
        if run.outcome() == Outcome::Failed {
            row["tone"] = json!("red");
        }
        let _ = words;
        row
    }

    /// An executor's machines: how many are online, or written by hand (not known to be up).
    fn addresses_state(&self, group: &xxl::Group) -> String {
        let words = self.words;
        let n = group.addresses().len().to_string();
        if group.by_hand() {
            fill(words.by_hand_n, &[("n", &n)])
        } else if n == "0" {
            words.offline.to_owned()
        } else {
            fill(words.online_n, &[("n", &n)])
        }
    }

    fn addresses_heading(&self, group: &xxl::Group) -> &'static str {
        if group.by_hand() {
            self.words.addresses_by_hand
        } else {
            self.words.addresses_heading
        }
    }

    fn admin_state(&self, facts: &Facts) -> String {
        match (&facts.snapshot.error, facts.snapshot.at) {
            (Some(why), _) => fill(self.words.failing, &[("why", why)]),
            (None, Some(at)) if facts.snapshot.read.as_ref().is_some_and(|read| read.cut) => {
                fill(self.words.read_at_cut, &[("when", &when_text(at))])
            }
            (None, Some(at)) => fill(self.words.read_at, &[("when", &when_text(at))]),
            (None, None) => self.words.not_read.to_owned(),
        }
    }

    fn outcome_word(&self, outcome: Outcome) -> &'static str {
        let words = self.words;
        match outcome {
            Outcome::Waiting => words.waiting,
            Outcome::Running => words.running,
            Outcome::Succeeded => words.succeeded,
            Outcome::Failed => words.failed,
        }
    }

    fn trigger_word(&self, run: &Run) -> &'static str {
        match run.trigger_code {
            0 => "",
            200 => self.words.triggered,
            _ => self.words.failed,
        }
    }

    fn handle_word(&self, run: &Run) -> &'static str {
        let words = self.words;
        match (run.outcome(), run.handle_code) {
            (Outcome::Running, _) => words.running,
            (_, 200) => words.succeeded,
            (_, 0) => "",
            (_, 502) => words.timed_out,
            _ => words.failed,
        }
    }

    fn alarm_word(&self, status: i64) -> &'static str {
        let words = self.words;
        match status {
            2 => words.alarm_sent,
            3 => words.alarm_failed,
            _ => "",
        }
    }

    // ---- Numbers ----

    fn stats(&self, params: &Value) -> Result<Value> {
        let words = self.words;
        let all = self.facts();
        let toned = |label: &str, value: u64, tone: &str| {
            let mut stat = json!({"label": label, "value": value, "kind": "number"});
            if value > 0 {
                stat["tone"] = json!(tone);
            }
            stat
        };
        let count = |what: &dyn Fn(&xxl::Read) -> usize| -> u64 {
            all.iter()
                .filter_map(|facts| facts.snapshot.read.as_ref())
                .map(|read| what(read) as u64)
                .sum()
        };
        match rpc::text(params, "view")? {
            JOBS => {
                let failing = all
                    .iter()
                    .filter(|facts| facts.snapshot.error.is_some())
                    .count() as u64;
                let mut last_failed = 0;
                let mut running = 0;
                for facts in &all {
                    for runs in facts.runs_by_job().values() {
                        match runs.first().map(|run| run.outcome()) {
                            Some(Outcome::Failed) => last_failed += 1,
                            Some(Outcome::Running) => running += 1,
                            _ => {}
                        }
                    }
                }
                Ok(json!({"stats": [
                    {"label": words.admins, "value": all.len(), "kind": "number"},
                    toned(words.failing_admins, failing, "red"),
                    {"label": words.jobs, "value": count(&|read| read.jobs.len()), "kind": "number"},
                    toned(words.failed, last_failed, "red"),
                    {"label": words.running, "value": running, "kind": "number"}
                ]}))
            }
            view @ (RUNS | JOB_RUNS) => {
                let job = if view == JOB_RUNS {
                    Some(self.shown_job()?)
                } else {
                    None
                };
                let runs: Vec<&Run> = all
                    .iter()
                    .filter(|facts| {
                        job.as_ref()
                            .is_none_or(|(admin, _)| *admin == facts.admin.name)
                    })
                    .filter_map(|facts| facts.snapshot.read.as_ref())
                    .flat_map(|read| &read.runs)
                    .filter(|run| job.as_ref().is_none_or(|(_, id)| *id == run.job_id))
                    .collect();
                let of =
                    |outcome| runs.iter().filter(|run| run.outcome() == outcome).count() as u64;
                Ok(json!({"stats": [
                    {"label": words.runs, "value": runs.len(), "kind": "number"},
                    toned(words.failed, of(Outcome::Failed), "red"),
                    {"label": words.running, "value": of(Outcome::Running), "kind": "number"}
                ]}))
            }
            other => bail!("no numbers for {other:?}"),
        }
    }

    // ---- Details ----

    fn row(&self, params: &Value) -> Result<Value> {
        let id = rpc::text(params, "id")?;
        let parts: Vec<&str> = id.split(SEP).collect();
        match parts.as_slice() {
            ["a", name] => Ok(self.admin_details(&self.facts_of(name)?)),
            ["e", name, group] => {
                let facts = self.facts_of(name)?;
                let group: i64 = group.parse().with_context(|| self.words.gone)?;
                self.group_details(&facts, group)
            }
            ["j", name, job] => {
                let facts = self.facts_of(name)?;
                let job: i64 = job.parse().with_context(|| self.words.gone)?;
                self.job_details(&facts, job)
            }
            ["r", name, run] => {
                let facts = self.facts_of(name)?;
                let run: i64 = run.parse().with_context(|| self.words.gone)?;
                self.run_details(&facts, run)
            }
            _ => bail!("{}", self.words.gone),
        }
    }

    fn admin_details(&self, facts: &Facts) -> Value {
        let words = self.words;
        let mut fields = vec![
            field(words.address, &facts.admin.address),
            field(words.user, &facts.admin.user),
            field(words.state, &self.admin_state(facts)),
        ];
        if let Some(read) = &facts.snapshot.read {
            fields.push(field(words.executors, &read.groups.len().to_string()));
            fields.push(field(words.jobs, &read.jobs.len().to_string()));
            fields.push(field(words.runs, &read.runs.len().to_string()));
            if read.cut {
                fields.push(field(words.cut_short, words.cut));
            }
        }
        json!({"title": facts.admin.name, "fields": fields})
    }

    fn group_details(&self, facts: &Facts, id: i64) -> Result<Value> {
        let words = self.words;
        let read = facts.snapshot.read.as_ref().with_context(|| words.gone)?;
        let group = read
            .groups
            .iter()
            .find(|group| group.id == id)
            .with_context(|| words.gone)?;
        let addresses = group.addresses();
        let mut text = format!("{}\n", self.addresses_heading(group));
        if addresses.is_empty() {
            let _ = writeln!(text, "  {}", words.none);
        }
        for address in &addresses {
            let _ = writeln!(text, "  {address}");
        }
        let jobs = read.jobs.iter().filter(|job| job.group == id).count();
        Ok(
            json!({"title": group_text(&group.title, &group.appname), "fields": [
            field(words.appname, &group.appname),
            field(words.jobs, &jobs.to_string()),
        ], "text": text}),
        )
    }

    fn job_details(&self, facts: &Facts, id: i64) -> Result<Value> {
        let words = self.words;
        let job = facts.job(id).with_context(|| words.gone)?;
        let mut fields = vec![
            field(words.id, &job.id.to_string()),
            field(words.executor, &facts.group_title(job.group)),
            field(words.schedule, &job.schedule()),
            field(
                words.state,
                if job.running() {
                    words.scheduled
                } else {
                    words.stopped
                },
            ),
            field(words.handler, &job.executor_handler),
        ];
        // A parameter may hold what only the person should see (a key, a password): never given
        // to agents.
        if !self.for_tools() && !job.executor_param.is_empty() {
            fields.push(field(words.parameter, &one_line(&job.executor_param)));
        }
        for (label, value) in [
            (words.route, &job.executor_route_strategy),
            (words.block, &job.executor_block_strategy),
            (words.misfire, &job.misfire_strategy),
            (words.glue, &job.glue_type),
            (words.children, &job.child_job_id),
            (words.alarm_mail, &job.alarm_email),
            (words.owner, &job.author),
        ] {
            if !value.is_empty() {
                fields.push(field(label, value));
            }
        }
        if job.executor_timeout > 0 {
            fields.push(field(words.timeout, &format!("{} s", job.executor_timeout)));
        }
        fields.push(field(
            words.retries,
            &job.executor_fail_retry_count.to_string(),
        ));
        if job.running() && job.trigger_next_time > 0 {
            fields.push(field(words.next_run, &when_text(job.trigger_next_time)));
        }
        let mut text = String::new();
        if let Some(group) = facts
            .snapshot
            .read
            .as_ref()
            .and_then(|read| read.groups.iter().find(|group| group.id == job.group))
        {
            let addresses = group.addresses();
            let _ = writeln!(text, "{}", self.addresses_heading(group));
            if addresses.is_empty() {
                let _ = writeln!(text, "  {}", words.none);
            }
            for address in addresses {
                let _ = writeln!(text, "  {address}");
            }
        }
        let by_job = facts.runs_by_job();
        let runs = by_job.get(&id).map_or(&[][..], Vec::as_slice);
        let _ = writeln!(text, "\n{}", words.recent_heading);
        if runs.is_empty() {
            let _ = writeln!(text, "  {}", words.none);
        }
        for run in runs.iter().take(RECENT_RUNS) {
            let when = run.triggered_at().map(when_text).unwrap_or_default();
            let _ = write!(text, "  {when}  {}", self.outcome_word(run.outcome()));
            if !run.executor_address.is_empty() {
                let _ = write!(text, "  {}", run.executor_address);
            }
            text.push('\n');
        }
        Ok(json!({"title": job.desc, "fields": fields, "text": text}))
    }

    fn run_details(&self, facts: &Facts, id: i64) -> Result<Value> {
        let words = self.words;
        let read = facts.snapshot.read.as_ref().with_context(|| words.gone)?;
        let run = read
            .runs
            .iter()
            .find(|run| run.id == id)
            .with_context(|| words.gone)?;
        let job = facts
            .job(run.job_id)
            .map_or_else(|| format!("#{}", run.job_id), |job| job.desc.clone());
        let mut fields = vec![
            field(words.job, &job),
            field(words.executor, &run.executor_address),
            field(words.handler, &run.executor_handler),
        ];
        if !self.for_tools() && !run.executor_param.is_empty() {
            fields.push(field(words.parameter, &one_line(&run.executor_param)));
        }
        fields.push(field(words.trigger, self.trigger_word(run)));
        fields.push(field(words.handle, self.handle_word(run)));
        if !run.handle_msg.is_empty() {
            let message = shortened(&one_line(&xxl::message_text(&run.handle_msg)), REASON_MOST);
            fields.push(field(
                words.handle_message,
                &self.for_agents(facts, Some(run), message),
            ));
        }
        if let Some(at) = run.triggered_at() {
            fields.push(field(words.when, &when_text(at)));
            if let Some(done) = run.handled_at() {
                fields.push(field(words.took, &took_text(done - at)));
            }
        }
        fields.push(field(
            words.retries,
            &run.executor_fail_retry_count.to_string(),
        ));
        let alarm = self.alarm_word(run.alarm_status);
        if !alarm.is_empty() {
            fields.push(field(words.alarm, alarm));
        }
        let mut text = format!(
            "{}\n{}\n\n{}\n",
            words.trigger_heading,
            xxl::message_text(&run.trigger_msg),
            words.log_heading
        );
        if run.trigger_code == 200 {
            let log = self.with_client(
                &facts.admin,
                Instant::now() + ASKED_WITHIN,
                |client, until| client.log(run.id, until),
            );
            match log {
                Ok((log, cut)) => {
                    text.push_str(&crate::xxl::plain_lines(&log));
                    if cut {
                        let _ = write!(text, "\n{}", words.log_cut);
                    }
                }
                Err(error) => {
                    let _ = write!(
                        text,
                        "{}",
                        fill(
                            words.log_unread,
                            &[("why", &one_line(&format!("{error:#}")))]
                        )
                    );
                }
            }
        } else {
            text.push_str(words.no_log);
        }
        let title = match run.triggered_at() {
            Some(at) => format!("{job} · {}", when_text(at)),
            None => job,
        };
        let text = self.for_agents(facts, Some(run), text);
        Ok(json!({"title": title, "fields": fields, "text": text}))
    }

    /// `text` as agents may read it: in a run for agents, the parameters of the admin's jobs (and
    /// of `run`) hidden. A program's log or message often repeats its parameter, and a parameter
    /// may hold a key.
    pub fn for_agents(&self, facts: &Facts, run: Option<&Run>, text: String) -> String {
        if !self.for_tools() {
            return text;
        }
        let mut parameters: Vec<&str> = run
            .map(|run| run.executor_param.as_str())
            .into_iter()
            .collect();
        if let Some(read) = &facts.snapshot.read {
            parameters.extend(read.jobs.iter().map(|job| job.executor_param.as_str()));
        }
        hide(&text, &parameters, self.words.parameter_hidden)
    }

    // ---- Actions ----

    fn act(&self, params: &Value) -> Result<Value> {
        let words = self.words;
        let action = rpc::text(params, "action")?;
        let item = params
            .get("item")
            .and_then(Value::as_str)
            .unwrap_or_default();
        match action {
            "refresh" => {
                self.read_again(None);
                self.read_soon();
                Ok(json!({"note": words.reading_again}))
            }
            "run" => {
                let (admin, id) = job_of(item).with_context(|| words.on_a_job)?;
                let form = params.get("form").cloned().unwrap_or(Value::Null);
                let text = |key: &str| {
                    form.get(key)
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_owned()
                };
                let note = self.run_once(&admin, id, &text("parameter"), &text("address"))?;
                let mut done = json!({"note": note});
                if self.at_least(OPENED_FROM) {
                    // Its runs, where the new one shows once read.
                    done["open"] = self.open_runs_of(admin, id);
                }
                Ok(done)
            }
            "runs" => {
                let (admin, id) = job_of(item).with_context(|| words.on_a_job)?;
                Ok(json!({"open": self.open_runs_of(admin, id)}))
            }
            "page" => {
                let url = self.page_of(item)?;
                self.peer.open(&url, SECRET_WITHIN)?;
                Ok(json!({"note": fill(words.opened, &[("url", &url)])}))
            }
            other => bail!("no action {other:?}"),
        }
    }

    /// The job whose runs `job_runs` shows.
    fn shown_job(&self) -> Result<(String, i64)> {
        guard(&self.shown_job)
            .clone()
            .with_context(|| self.words.on_a_job)
    }

    /// Shows job `id`'s runs in `job_runs`: what to open, the cursor on its newest run.
    fn open_runs_of(&self, admin: String, id: i64) -> Value {
        let newest = self.facts_of(&admin).ok().and_then(|facts| {
            facts.snapshot.read.as_ref().and_then(|read| {
                read.runs
                    .iter()
                    .find(|run| run.job_id == id)
                    .map(|run| run.id)
            })
        });
        let item = newest.map_or_else(|| job_id(&admin, id), |run| run_id(&admin, run));
        *guard(&self.shown_job) = Some((admin, id));
        json!({"view": JOB_RUNS, "item": item})
    }

    /// Runs job `id` of `admin` once, with `parameter` (empty: the job's saved one) on `address`
    /// (empty: its route strategy chooses), and reads again soon. The note says what ran where.
    /// A parameter XXL-Job can keep: the run's row holds it in `executor_param`, 512 characters
    /// (a longer one fails as the run is written, after the person said yes).
    pub fn parameter_fits(&self, parameter: &str) -> Result<()> {
        let n = parameter.chars().count();
        if n > PARAMETER_MOST {
            bail!(
                "{}",
                fill(
                    self.words.parameter_too_long,
                    &[("n", &n.to_string()), ("most", &PARAMETER_MOST.to_string())]
                )
            );
        }
        Ok(())
    }

    pub fn run_once(&self, admin: &str, id: i64, parameter: &str, address: &str) -> Result<String> {
        let words = self.words;
        let facts = self.facts_of(admin)?;
        let job = facts.job(id).cloned().with_context(|| words.gone)?;
        // The admin runs with the parameter as sent, an empty one too: empty here means the
        // job's own.
        let parameter = if parameter.trim().is_empty() {
            job.executor_param.clone()
        } else {
            parameter.to_owned()
        };
        self.parameter_fits(&parameter)?;
        let address = address.trim();
        self.with_client(
            &facts.admin,
            Instant::now() + ASKED_WITHIN,
            |client, until| client.trigger(id, &parameter, address, until),
        )?;
        self.wake();
        let on = if address.is_empty() {
            fill(words.on_route, &[("route", &job.executor_route_strategy)])
        } else {
            address.to_owned()
        };
        Ok(fill(
            words.ran,
            &[("job", &job.desc), ("on", &on), ("admin", admin)],
        ))
    }

    /// The admin's page for a row: its job list (of the executor), a job's runs, or its root.
    fn page_of(&self, item: &str) -> Result<String> {
        let words = self.words;
        let parts: Vec<&str> = item.split(SEP).collect();
        let name = parts.get(1).copied().with_context(|| words.gone)?;
        let facts = self.facts_of(name)?;
        let base = facts.admin.address.trim_end_matches('/').to_owned();
        let number = |at: usize| -> Result<i64> {
            parts
                .get(at)
                .and_then(|part| part.parse().ok())
                .with_context(|| words.gone)
        };
        Ok(match parts.first().copied() {
            Some("e") => format!("{base}/jobinfo?jobGroup={}", number(2)?),
            Some("j") => {
                let job = facts.job(number(2)?).with_context(|| words.gone)?;
                format!("{base}/jobinfo?jobGroup={}", job.group)
            }
            Some("r") => {
                let id = number(2)?;
                let run = facts
                    .snapshot
                    .read
                    .as_ref()
                    .and_then(|read| read.runs.iter().find(|run| run.id == id))
                    .with_context(|| words.gone)?;
                format!(
                    "{base}/joblog?jobGroup={}&jobId={}",
                    run.job_group, run.job_id
                )
            }
            _ => format!("{base}/"),
        })
    }

    // ---- Admins (the sources view) ----

    /// The admins added changed by `change` on the newest file (what another run changed
    /// meanwhile stays).
    fn change_added<R>(&self, change: impl FnOnce(&mut Vec<Admin>) -> Result<R>) -> Result<R> {
        if !self.hello.person_acts() {
            bail!("{}", self.words.agents_only_read);
        }
        if self.folder.is_none() {
            bail!("{}", self.words.no_folder);
        }
        self.added.change(change)?
    }

    fn entries(&self) -> Vec<Entry> {
        let words = self.words;
        self.facts()
            .iter()
            .map(|facts| {
                let admin = &facts.admin;
                let mut fields: Vec<(String, FieldValue)> = [
                    ("name", &admin.name),
                    ("address", &admin.address),
                    ("user", &admin.user),
                ]
                .into_iter()
                .map(|(field, value)| (field.to_owned(), FieldValue::Text(value.clone())))
                .collect();
                if let Some(secret) = &admin.password_secret {
                    fields.push(("password".to_owned(), FieldValue::Secret(secret.clone())));
                }
                let state = match (&facts.snapshot.error, &facts.snapshot.read) {
                    (Some(why), _) => (why.clone(), "wrong"),
                    (None, Some(read)) => (
                        fill(words.jobs_n, &[("n", &read.jobs.len().to_string())]),
                        "fine",
                    ),
                    (None, None) => (words.not_read.to_owned(), "waiting"),
                };
                Entry {
                    id: admin.name.clone(),
                    fields,
                    from: if admin.from_settings {
                        sources::From::Settings
                    } else {
                        sources::From::Here
                    },
                    state: Some(state),
                    read: facts.snapshot.at,
                    count: facts
                        .snapshot
                        .read
                        .as_ref()
                        .map(|read| read.jobs.len() as u64),
                }
            })
            .collect()
    }

    fn sources_asked(&self, method: &str, params: &Value) -> Result<Value> {
        let words = self.words;
        let asked = Asked::read(params)?;
        if asked.view != ADMINS {
            bail!("no sources view {:?}", asked.view);
        }
        let text = |field: &str| one_line(asked.text(field)).trim().to_owned();
        match method {
            "sources/list" => Ok(sources::listed(&self.entries(), &[])),
            "sources/add" => {
                let admin = Admin {
                    name: text("name"),
                    address: text("address"),
                    user: text("user"),
                    password_secret: match asked.fields.get("password") {
                        Some(FieldValue::Secret(name)) => Some(name.clone()),
                        _ => None,
                    },
                    password_env: None,
                    from_settings: false,
                };
                if let Some(field) = kept::refusal(&admin) {
                    bail!("{}", fill(words.field_refused, &[("field", field)]));
                }
                if self.admins().iter().any(|one| one.name == admin.name) {
                    bail!("{}", words.taken);
                }
                let name = admin.name.clone();
                // A name another run took meanwhile is refused.
                self.change_added(|added| {
                    if added.iter().any(|one| one.name == name) {
                        bail!("{}", words.taken);
                    }
                    added.push(admin);
                    Ok(())
                })?;
                self.changed_admins(&name);
                Ok(json!({"id": name, "note": words.added}))
            }
            "sources/update" => {
                let id = asked.id()?.to_owned();
                if self.named.iter().any(|one| one.name == id) {
                    bail!("{}", words.in_settings);
                }
                self.change_added(|added| {
                    let one = added
                        .iter_mut()
                        .find(|one| one.name == id)
                        .with_context(|| words.gone)?;
                    let mut changed = one.clone();
                    for (field, into) in [
                        ("address", &mut changed.address),
                        ("user", &mut changed.user),
                    ] {
                        if asked.fields.contains_key(field) {
                            *into = text(field);
                        }
                    }
                    match asked.fields.get("password") {
                        Some(FieldValue::Secret(name)) => {
                            changed.password_secret = Some(name.clone());
                        }
                        Some(FieldValue::Text(text)) if text.trim().is_empty() => {
                            changed.password_secret = None;
                        }
                        _ => {}
                    }
                    if let Some(field) = kept::refusal(&changed) {
                        bail!("{}", fill(words.field_refused, &[("field", field)]));
                    }
                    *one = changed;
                    Ok(())
                })?;
                self.changed_admins(&id);
                Ok(json!({"note": words.changed}))
            }
            "sources/remove" => {
                let id = asked.id()?.to_owned();
                if self.named.iter().any(|one| one.name == id) {
                    bail!("{}", words.in_settings);
                }
                self.change_added(|added| {
                    added.retain(|one| one.name != id);
                    Ok(())
                })?;
                self.changed_admins(&id);
                Ok(json!({"note": words.removed}))
            }
            other => bail!("no method {other:?}"),
        }
    }

    /// Before reading again: a read under way is let go, and `name` (or every admin) is no
    /// longer paused; with `name`, its read too.
    fn read_again(&self, name: Option<&str>) {
        let mut known = guard(&self.known);
        self.asked_again.fetch_add(1, Ordering::SeqCst);
        let mut paused = guard(&self.paused);
        match name {
            Some(name) => {
                known.remove(name);
                paused.remove(name);
            }
            None => paused.clear(),
        }
    }

    /// After an admin was added, changed or removed: its client and read let go, the manifest
    /// again (a second admin adds a column), a read now.
    fn changed_admins(&self, name: &str) {
        guard(&self.clients).remove(name);
        self.read_again(Some(name));
        if self.watches() {
            self.peer.manifest_changed(&self.manifest_of());
            self.peer.changed(ADMINS, None);
        }
        self.read_soon();
    }
}

/// The most characters of a job's parameter: XXL-Job's column `executor_param` (`varchar(512)`).
const PARAMETER_MOST: usize = 512;

/// The shortest part of a parameter hidden: shorter ones (`1`, `true`) are words of any log.
const HIDDEN_LEAST: usize = 4;

/// `text` with each of `parameters`, and each of their lines, put as `marker`: the longest first,
/// so that a whole parameter goes before a line of it.
fn hide(text: &str, parameters: &[&str], marker: &str) -> String {
    // The text agents read was cleaned (`plain_lines`: a tab or another control character is
    // `�`): each parameter is looked for as written and as cleaned.
    let mut parts: Vec<String> = parameters
        .iter()
        .flat_map(|parameter| [(*parameter).to_owned(), xxl::plain_lines(parameter)])
        .flat_map(|form| {
            let lines: Vec<String> = form.lines().map(|line| line.trim().to_owned()).collect();
            std::iter::once(form.trim().to_owned()).chain(lines)
        })
        .filter(|part| part.chars().count() >= HIDDEN_LEAST)
        .collect();
    parts.sort_by(|a, b| b.len().cmp(&a.len()).then_with(|| a.cmp(b)));
    parts.dedup();
    let mut hidden = text.to_owned();
    for part in &parts {
        hidden = hidden.replace(part.as_str(), marker);
    }
    hidden
}

fn field(label: &str, value: &str) -> Value {
    json!({"label": label, "value": value})
}

pub fn admin_id(name: &str) -> String {
    format!("a{SEP}{name}")
}

pub fn group_id(name: &str, group: i64) -> String {
    format!("e{SEP}{name}{SEP}{group}")
}

pub fn job_id(name: &str, job: i64) -> String {
    format!("j{SEP}{name}{SEP}{job}")
}

pub fn run_id(name: &str, run: i64) -> String {
    format!("r{SEP}{name}{SEP}{run}")
}

/// The admin and job a job row's id names.
pub fn job_of(id: &str) -> Option<(String, i64)> {
    match id.split(SEP).collect::<Vec<_>>().as_slice() {
        ["j", name, job] => Some(((*name).to_owned(), job.parse().ok()?)),
        _ => None,
    }
}

/// The admins added that can be used (a file changed by hand may hold others).
fn usable(mut added: Vec<Admin>) -> Vec<Admin> {
    added.retain(|one| kept::refusal(one).is_none());
    added
}

/// The settings' `admins`: those that can be used, and why the others cannot.
fn named_admins(setting: Option<&Value>, words: &Words) -> (Vec<Admin>, Vec<String>) {
    let mut named: Vec<Admin> = Vec::new();
    let mut problems = Vec::new();
    for entry in setting
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice)
    {
        let text = |key: &str| {
            entry
                .get(key)
                .and_then(Value::as_str)
                .map(|text| text.trim().to_owned())
                .unwrap_or_default()
        };
        let password_env = Some(text("password_env")).filter(|name| !name.is_empty());
        let one = Admin {
            name: text("name"),
            address: text("address"),
            user: text("user"),
            password_secret: None,
            password_env,
            from_settings: true,
        };
        if let Some(field) = kept::refusal(&one) {
            problems.push(fill(
                words.setting_refused,
                &[("name", &one_line(&one.name)), ("field", field)],
            ));
        } else if named.iter().any(|other| other.name == one.name) {
            problems.push(fill(words.setting_twice, &[("name", &one.name)]));
        } else {
            named.push(one);
        }
    }
    (named, problems)
}

/// `work`, with a panic in it (a client's) as an error.
fn unpanicked<T>(work: impl FnOnce() -> Result<T>) -> Result<T> {
    std::panic::catch_unwind(AssertUnwindSafe(work))
        .unwrap_or_else(|_| Err(anyhow::anyhow!("the admin's client stopped on an error")))
}

/// The plugin as the protocol's loop holds it: shared with the threads it starts.
struct Shared(Arc<Plugin>);

impl rpc::Plugin for Shared {
    fn manifest(&self) -> Value {
        self.0.manifest_of()
    }

    fn answer(&self, method: &str, params: &Value) -> std::result::Result<Value, Refusal> {
        let plugin = &self.0;
        // A run for agents acts on nothing and changes no list: held here, whatever is asked.
        // (`jobs_run` runs a job only after the person says yes in that run.)
        if !plugin.hello.person_acts() && (method == "action/run" || method.starts_with("sources/"))
        {
            return Err(anyhow::anyhow!("{}", plugin.words.agents_only_read).into());
        }
        match method {
            "rows/list" => Ok(plugin.rows(params)?),
            "row/get" => Ok(plugin.row(params)?),
            "stats/get" if plugin.at_least(NUMBERS_FROM) => Ok(plugin.stats(params)?),
            "action/run" => Ok(plugin.act(params)?),
            "tool/call" => Ok(tools::call(plugin, params)),
            method @ ("sources/list" | "sources/add" | "sources/update" | "sources/remove")
                if plugin.at_least(SOURCES_FROM) =>
            {
                Ok(plugin.sources_asked(method, params)?)
            }
            other => Err(Refusal::no_method(other)),
        }
    }

    /// For the web page: read when asked, nothing told, the admins changed on the newest file,
    /// the parameters shown (the person reads them).
    fn knows_web(&self) -> bool {
        true
    }

    fn start(self: Arc<Self>) {
        let plugin = Arc::clone(&self.0);
        if plugin.hello.started_for != StartedFor::Window {
            return;
        }
        for problem in &plugin.problems {
            plugin.peer.status(problem, "wrong");
        }
        let (wake, woken) = std::sync::mpsc::channel();
        *guard(&plugin.wake) = Some(wake);
        std::thread::spawn(move || plugin.watch(&woken));
    }

    fn stop(&self) {
        guard(&self.0.wake).take();
    }
}

fn main() {
    rpc::serve("unifyterm-jobs", |hello, peer| {
        Shared(Arc::new(Plugin::greeted(hello, peer)))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn row_ids_name_the_admin_and_the_job() {
        let id = job_id("prod", 42);
        assert_eq!(job_of(&id), Some(("prod".to_owned(), 42)));
        assert_eq!(job_of(&run_id("prod", 42)), None);
        assert_eq!(job_of(&format!("j{SEP}prod{SEP}x")), None);
    }

    #[test]
    fn parameters_are_hidden_whole_and_line_by_line() {
        let parameter = "region=eu-test\nkey=made-up-key";
        let text = "start with parameter: region=eu-test\nkey=made-up-key\nflag 1 done";
        assert_eq!(
            hide(text, &[parameter, "1", ""], "‹parameter›"),
            "start with parameter: ‹parameter›\nflag 1 done"
        );
        let text = "region: region=eu-test\nusing key=made-up-key now";
        assert_eq!(
            hide(text, &[parameter], "‹parameter›"),
            "region: ‹parameter›\nusing ‹parameter› now",
            "each line, where they are apart"
        );
        assert_eq!(
            hide("a=1\nb=2", &["a=1\nb=2"], "‹parameter›"),
            "‹parameter›",
            "a whole parameter goes first, though its lines are short"
        );
        assert_eq!(hide("nothing", &[], "‹parameter›"), "nothing");
        // A tab (or another control character) in a parameter: the log agents read was cleaned.
        let logged = xxl::plain_lines("using key=made-up	key now");
        assert_eq!(
            hide(&logged, &["key=made-up\tkey"], "‹parameter›"),
            "using ‹parameter› now"
        );
    }

    #[test]
    fn spans_as_people_say_them() {
        assert_eq!(took_text(850), "850 ms");
        assert_eq!(took_text(12_400), "12 s");
        assert_eq!(took_text(185_000), "3 m 5 s");
        assert_eq!(took_text(7_800_000), "2 h 10 m");
        assert_eq!(took_text(-5), "0 ms");
    }

    #[test]
    fn filters_by_name_and_the_first_for_none() {
        let words = Words::of(false);
        assert_eq!(filter_at(&words.job_filters, Some("Stopped")), 3);
        assert_eq!(filter_at(&words.job_filters, Some("nope")), 0);
        assert_eq!(filter_at(&words.run_filters, None), 0);
    }

    #[test]
    fn settings_admins_that_cannot_be_used_say_why() {
        let words = Words::of(false);
        let setting = json!([
            {"name": "prod", "address": "http://xxl.example/xxl-job-admin", "user": "reader", "password_env": "XXL_PASS"},
            {"name": "prod", "address": "http://xxl2.example/xxl-job-admin"},
            {"name": "bad", "address": "xxl.example"}
        ]);
        let (named, problems) = named_admins(Some(&setting), words);
        assert_eq!(named.len(), 1);
        assert_eq!(named[0].password_env.as_deref(), Some("XXL_PASS"));
        assert!(named[0].from_settings);
        assert_eq!(problems.len(), 2, "{problems:?}");
    }
}
