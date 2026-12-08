//! The Actions of the person's repositories at once, as a table (UnifyTerm 0.15): the newest run
//! of each workflow on each branch, of the repositories they pushed to last (or those the settings
//! name), the failed and the waiting first.
//!
//! Read through gh's REST calls: the repositories (`user/repos?sort=pushed`, again every
//! [`REPOS_FRESH`]), then each one's latest runs (`actions/runs?per_page=30`), [`READ_AT_ONCE`] at
//! once. As a timeline's reads (`actions`), the table is answered from what was read; a read older
//! than [`FRESH`] ([`FRESH_IDLE`] when no run is going) is read again in the background, and the
//! view is told changed when it differs. The first read is waited for as long as the answer may.

use std::fmt::Write as _;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result};
use serde_json::{Value, json};
use ut_plugin_kit::rpc::Peer;
use ut_plugin_kit::text::one_line;

use crate::actions::{self, Job, READ_WITHIN, Run, State, millis, run_id, run_label};
use crate::gh::{Gh, Target};
use crate::words::Words;

/// The table's view.
pub const VIEW: &str = "runs";
/// How many of the person's repositories, unless the settings name them.
pub const REPOS_DEFAULT: u64 = 10;
pub const REPOS_MOST: u64 = 30;
/// How often UnifyTerm reads the table again while it shows.
pub const REFRESH: u64 = 30;
/// The latest runs asked of each repository.
const RUNS_PAGE: u32 = 30;
const READ_AT_ONCE: usize = 5;
/// How long a read stands while a run is going or waiting, and while none is.
const FRESH: Duration = Duration::from_secs(30);
const FRESH_IDLE: Duration = Duration::from_secs(120);
/// How long the list of the person's repositories stands.
const REPOS_FRESH: Duration = Duration::from_secs(600);

/// Which repositories: those the settings name, else the person's `n` pushed to last.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Repos {
    Named(Vec<String>),
    Pushed(u32),
}

impl Repos {
    /// The settings' `actions_repos` (a name or a list of `owner/name`; a name GitHub would not
    /// take is left out), else the person's `count` pushed to last.
    pub fn of(setting: Option<&Value>, count: u32) -> Self {
        let named: Vec<String> = match setting {
            Some(Value::String(one)) => vec![one.clone()],
            Some(Value::Array(many)) => many
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect(),
            _ => Vec::new(),
        };
        let named = unique(named.iter().filter_map(|name| repo_named(name.trim())));
        if named.is_empty() {
            Self::Pushed(count)
        } else {
            Self::Named(named)
        }
    }
}

/// Each repository once, as first spelled: GitHub's names are the same in any case
/// (`Acme/App` is `acme/app`).
fn unique(names: impl Iterator<Item = String>) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    names
        .filter(|name| seen.insert(name.to_ascii_lowercase()))
        .collect()
}

/// `owner/name` when GitHub would take it as a repository's name.
pub fn repo_named(name: &str) -> Option<String> {
    Target::named(&format!("{name}#1"), false).map(|target| target.repo)
}

/// What a read gave.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Read {
    /// The newest run of each workflow on each branch, of every repository read, the most
    /// pressing first.
    pub runs: Vec<Run>,
    /// The repositories whose runs could not be read, with why.
    pub unread: Vec<(String, String)>,
    /// How many repositories were asked.
    pub repos: usize,
}

impl Read {
    fn going(&self) -> bool {
        self.runs
            .iter()
            .any(|run| matches!(run.state(), State::Queued | State::Running))
    }
}

/// What is known now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Seen {
    /// Being read for the first time, longer than waited.
    Reading,
    Read(Read),
    Failed(String),
}

#[derive(Debug, Default)]
struct Inner {
    read: Option<(Instant, std::result::Result<Read, String>)>,
    /// The last read that went: its runs stay at hand (the rows UnifyTerm keeps showing, their
    /// actions) when a later read fails.
    good: Option<Read>,
    /// Made old (`R`, a rerun): read again when next asked for.
    old: bool,
    reading: bool,
    /// The person's repositories, as read last.
    pushed: Option<(Instant, Vec<String>)>,
}

/// The table's runs, read and being read, shared with the reads in the background.
#[derive(Debug, Clone)]
pub struct Board {
    inner: Arc<(Mutex<Inner>, Condvar)>,
    repos: Repos,
}

impl Board {
    pub fn new(repos: Repos) -> Self {
        Self {
            inner: Arc::default(),
            repos,
        }
    }

    fn inner(&self) -> MutexGuard<'_, Inner> {
        self.inner.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The runs as known now: read before (read again in the background when old), or read now,
    /// waited for up to `within`.
    pub fn now(&self, gh: &Gh, peer: &Peer, within: Duration) -> Seen {
        let mut inner = self.inner();
        let stale = inner.old
            || inner
                .read
                .as_ref()
                .is_none_or(|(at, read)| at.elapsed() >= stands_for(read));
        if stale && !inner.reading {
            inner.reading = true;
            let (board, gh, peer) = (self.clone(), gh.clone(), peer.clone());
            std::thread::spawn(move || board.read(&gh, &peer));
        }
        let (inner, _) = self
            .inner
            .1
            .wait_timeout_while(inner, within, |inner| inner.read.is_none())
            .unwrap_or_else(PoisonError::into_inner);
        match &inner.read {
            None => Seen::Reading,
            Some((_, Ok(read))) => Seen::Read(read.clone()),
            Some((_, Err(why))) => Seen::Failed(why.clone()),
        }
    }

    /// What was read old, the person's repositories too: read again when next asked for.
    pub fn forget(&self) {
        let mut inner = self.inner();
        inner.old = true;
        inner.pushed = None;
    }

    /// A run read, by its row's id.
    pub fn run(&self, id: &str) -> Option<Run> {
        let inner = self.inner();
        inner
            .good
            .as_ref()?
            .runs
            .iter()
            .find(|run| run_id(&run.repo, run.id) == id)
            .cloned()
    }

    /// Reads, keeps what was read, and tells the table when it differs from before. A repository
    /// not read this time keeps the runs last read of it (its row says why it was not read), even
    /// when the reads between failed.
    fn read(&self, gh: &Gh, peer: &Peer) {
        let read = self.read_all(gh).map_err(|why| format!("{why:#}"));
        let changed = {
            let mut inner = self.inner();
            let read = match (read, &inner.good) {
                (Ok(read), Some(before)) => Ok(kept_over(read, before)),
                (read, _) => read,
            };
            if let Ok(read) = &read {
                inner.good = Some(read.clone());
            }
            inner.reading = false;
            inner.old = false;
            let changed = inner.read.as_ref().map(|(_, before)| before) != Some(&read);
            inner.read = Some((Instant::now(), read));
            changed
        };
        self.inner.1.notify_all();
        if changed {
            peer.changed(VIEW, None);
        }
    }

    /// The repositories to read: those named, else the person's pushed to last.
    fn repos_now(&self, gh: &Gh) -> Result<Vec<String>> {
        let count = match &self.repos {
            Repos::Named(named) => return Ok(named.clone()),
            Repos::Pushed(count) => *count,
        };
        if let Some((at, repos)) = &self.inner().pushed
            && at.elapsed() < REPOS_FRESH
        {
            return Ok(repos.clone());
        }
        let path = format!(
            "user/repos?sort=pushed&per_page={count}&affiliation=owner,collaborator,organization_member"
        );
        let listed = gh.json(&["api", &path], READ_WITHIN)?;
        let repos = unique(
            listed
                .as_array()
                .context("GitHub gave no repositories")?
                .iter()
                .filter_map(|repo| repo.get("full_name").and_then(Value::as_str))
                .filter_map(repo_named),
        );
        self.inner().pushed = Some((Instant::now(), repos.clone()));
        Ok(repos)
    }

    /// Each repository's newest runs, several at once. Refused only when no repository could be
    /// read.
    fn read_all(&self, gh: &Gh) -> Result<Read> {
        let repos = self.repos_now(gh)?;
        let next = AtomicUsize::new(0);
        let results: Mutex<Vec<(usize, Result<Vec<Run>>)>> = Mutex::new(Vec::new());
        std::thread::scope(|scope| {
            for _ in 0..READ_AT_ONCE.min(repos.len()) {
                scope.spawn(|| {
                    loop {
                        let at = next.fetch_add(1, Ordering::Relaxed);
                        let Some(repo) = repos.get(at) else { return };
                        let runs = runs_of(gh, repo);
                        results
                            .lock()
                            .unwrap_or_else(PoisonError::into_inner)
                            .push((at, runs));
                    }
                });
            }
        });
        let mut results = results.into_inner().unwrap_or_else(PoisonError::into_inner);
        results.sort_by_key(|(at, _)| *at);
        let mut read = Read {
            repos: repos.len(),
            ..Read::default()
        };
        let mut first_failure = None;
        for (at, runs) in results {
            match runs {
                Ok(runs) => read.runs.extend(runs),
                Err(why) => {
                    let why = format!("{why:#}");
                    first_failure.get_or_insert_with(|| why.clone());
                    read.unread.push((repos[at].clone(), why));
                }
            }
        }
        if let Some(why) = first_failure
            && read.unread.len() == repos.len()
        {
            anyhow::bail!("{why}");
        }
        order(&mut read.runs);
        Ok(read)
    }
}

/// How long a read stands: [`FRESH`] while a run is going or waiting, or when it failed;
/// [`FRESH_IDLE`] when every run has ended.
fn stands_for(read: &std::result::Result<Read, String>) -> Duration {
    if read.as_ref().is_ok_and(|read| !read.going()) {
        FRESH_IDLE
    } else {
        FRESH
    }
}

/// `read`, with the runs read `before` of each repository it could not read.
fn kept_over(mut read: Read, before: &Read) -> Read {
    let carried: Vec<Run> = before
        .runs
        .iter()
        .filter(|run| read.unread.iter().any(|(repo, _)| *repo == run.repo))
        .cloned()
        .collect();
    if !carried.is_empty() {
        read.runs.extend(carried);
        order(&mut read.runs);
    }
    read
}

/// A repository's newest run of each workflow on each branch.
fn runs_of(gh: &Gh, repo: &str) -> Result<Vec<Run>> {
    let path = format!("repos/{repo}/actions/runs?per_page={RUNS_PAGE}&exclude_pull_requests=true");
    let listed = gh.json(&["api", &path], READ_WITHIN)?;
    let mut runs: Vec<Run> = serde_json::from_value(
        listed
            .get("workflow_runs")
            .cloned()
            .context("GitHub gave no workflow runs")?,
    )
    .context("GitHub's workflow runs could not be read")?;
    for run in &mut runs {
        repo.clone_into(&mut run.repo);
    }
    Ok(newest_each(runs))
}

/// The newest run of each workflow on each branch: a failure since fixed is not shown.
fn newest_each(mut runs: Vec<Run>) -> Vec<Run> {
    runs.sort_by(|a, b| {
        (a.workflow_id, &a.head_branch)
            .cmp(&(b.workflow_id, &b.head_branch))
            .then_with(|| millis(b.created_at.as_ref()).cmp(&millis(a.created_at.as_ref())))
            .then_with(|| b.id.cmp(&a.id))
    });
    runs.dedup_by(|later, kept| {
        later.workflow_id == kept.workflow_id && later.head_branch == kept.head_branch
    });
    runs
}

/// How pressing a state is in the table: failed, waiting, running, cancelled, then the rest.
fn rank(state: State) -> u8 {
    match state {
        State::Failure => 0,
        State::Queued => 1,
        State::Running => 2,
        State::Cancelled => 3,
        State::Success => 4,
        State::Skipped => 5,
    }
}

/// The most pressing first, then the newest.
fn order(runs: &mut [Run]) {
    runs.sort_by(|a, b| {
        rank(a.state())
            .cmp(&rank(b.state()))
            .then_with(|| millis(b.created_at.as_ref()).cmp(&millis(a.created_at.as_ref())))
            .then_with(|| a.repo.cmp(&b.repo))
            .then_with(|| b.id.cmp(&a.id))
    });
}

/// The table's filters, in the order the manifest names them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Filter {
    All,
    Failed,
    Going,
}

impl Filter {
    /// Every filter, in the order of `words.board_filters`.
    const ALL: [Self; 3] = [Self::All, Self::Failed, Self::Going];

    pub fn named(name: Option<&str>, words: &Words) -> Self {
        match words
            .board_filters
            .iter()
            .position(|word| Some(*word) == name)
        {
            Some(1) => Self::Failed,
            Some(2) => Self::Going,
            _ => Self::All,
        }
    }

    fn keeps(self, run: &Run) -> bool {
        match self {
            Self::All => true,
            Self::Failed => run.state() == State::Failure,
            Self::Going => matches!(run.state(), State::Queued | State::Running),
        }
    }

    /// Whether the repositories that could not be read are shown: where failures are looked for.
    fn shows_unread(self) -> bool {
        self != Self::Going
    }
}

/// A state as a tag: its color, none for the faint ones (a tag takes no faint).
fn tag(state: State, words: &Words) -> Value {
    match state.color() {
        "faint" => json!(state.word(words)),
        color => json!({"text": state.word(words), "color": color}),
    }
}

/// How long a run took (or has taken so far, at `now`).
fn took(run: &Run, now: i64) -> Option<i64> {
    let started = millis(run.started_at.as_ref()).or_else(|| millis(run.created_at.as_ref()))?;
    let ended = if run.status == "completed" {
        millis(run.updated_at.as_ref())?
    } else {
        now
    };
    Some((ended - started).max(0))
}

/// A length of time: `42s`, `3m 12s`, `1h 05m`.
pub fn shown_length(millis: i64) -> String {
    let seconds = millis / 1000;
    match seconds {
        ..60 => format!("{seconds}s"),
        60..3600 => format!("{}m {:02}s", seconds / 60, seconds % 60),
        _ => format!("{}h {:02}m", seconds / 3600, seconds % 3600 / 60),
    }
}

/// The table's rows: the repositories that could not be read first (where failures are looked
/// for), then the runs the filter keeps that the query finds.
pub fn rows(
    read: &Read,
    filter: Filter,
    query: Option<&str>,
    now: i64,
    words: &Words,
) -> Vec<Value> {
    let mut rows = Vec::new();
    if filter.shows_unread() {
        for (repo, _) in read.unread.iter().filter(|(repo, _)| found(query, &[repo])) {
            rows.push(json!({
                "id": format!("unread:{repo}"),
                "cells": {"repo": repo, "state": {"text": words.unreadable, "color": "red"}},
                "tone": "red"
            }));
        }
    }
    for run in &read.runs {
        let name = run_label(run, false, words);
        if !filter.keeps(run) || !run_found(run, &name, query) {
            continue;
        }
        let state = run.state();
        let mut row = json!({
            "id": run_id(&run.repo, run.id),
            "cells": {
                "repo": run.repo,
                "workflow": name,
                "branch": one_line(&run.head_branch),
                "event": one_line(&run.event),
                "state": tag(state, words)
            }
        });
        if let Some(started) =
            millis(run.started_at.as_ref()).or_else(|| millis(run.created_at.as_ref()))
        {
            row["cells"]["started"] = json!(started);
        }
        if let Some(took) = took(run, now) {
            row["cells"]["took"] = json!(shown_length(took));
        }
        if matches!(state, State::Skipped | State::Cancelled) {
            row["tone"] = json!("faint");
        }
        rows.push(row);
    }
    rows
}

/// Whether the query (lowercased) finds one of `texts`.
fn found(query: Option<&str>, texts: &[&str]) -> bool {
    query.is_none_or(|query| texts.iter().any(|text| text.to_lowercase().contains(query)))
}

/// Whether the query finds a run: in its repository, its workflow's name (`name`), its branch or
/// its title.
fn run_found(run: &Run, name: &str, query: Option<&str>) -> bool {
    found(
        query,
        &[&run.repo, name, &run.head_branch, &run.display_title],
    )
}

/// How many rows each filter keeps of those the query finds, by the filter's name (UnifyTerm 0.32
/// shows them beside the filters): the rows each filter gives.
pub fn counts(read: &Read, query: Option<&str>, words: &Words) -> serde_json::Map<String, Value> {
    Filter::ALL
        .iter()
        .zip(words.board_filters)
        .map(|(filter, name)| {
            let unread = if filter.shows_unread() {
                read.unread
                    .iter()
                    .filter(|(repo, _)| found(query, &[repo]))
                    .count()
            } else {
                0
            };
            let runs = read
                .runs
                .iter()
                .filter(|run| {
                    filter.keeps(run) && run_found(run, &run_label(run, false, words), query)
                })
                .count();
            (name.to_owned(), json!(unread + runs))
        })
        .collect()
}

/// The numbers above the table (UnifyTerm 0.25): failed, running, queued, and the repositories.
pub fn stats(read: &Read, words: &Words) -> Value {
    let count = |state: State| read.runs.iter().filter(|run| run.state() == state).count();
    let toned = |label: &str, value: usize, tone: &str| {
        let mut stat = json!({"label": label, "value": value, "kind": "number"});
        if value > 0 {
            stat["tone"] = json!(tone);
        }
        stat
    };
    json!({"stats": [
        toned(words.failed_count, count(State::Failure), "red"),
        toned(words.running_count, count(State::Running), "blue"),
        toned(words.queued_count, count(State::Queued), "yellow"),
        {"label": words.repos_count, "value": read.repos, "kind": "number"}
    ]})
}

/// A run's details: what it is, and its jobs (when they could be read) with their states.
pub fn details(run: &Run, jobs: Result<&[Job], String>, now: i64, words: &Words) -> Value {
    let field = |label: &str, value: String| json!({"label": label, "value": value});
    let when = |time: Option<&String>| {
        millis(time)
            .and_then(chrono::DateTime::from_timestamp_millis)
            .map(|time| {
                time.with_timezone(&chrono::Local)
                    .format("%Y-%m-%d %H:%M")
                    .to_string()
            })
            .unwrap_or_default()
    };
    let mut fields = vec![
        field(words.repo, run.repo.clone()),
        field(words.workflow, run_label(run, false, words)),
        field(words.branch, one_line(&run.head_branch)),
        field(words.event, one_line(&run.event)),
        field(words.commit, one_line(&run.display_title)),
        field(
            words.by,
            run.actor
                .as_ref()
                .map(|actor| actor.login.clone())
                .unwrap_or_default(),
        ),
        field(words.state, run.state().word(words).to_owned()),
        field(
            words.started,
            when(run.started_at.as_ref().or(run.created_at.as_ref())),
        ),
    ];
    if let Some(took) = took(run, now) {
        fields.push(field(words.took, shown_length(took)));
    }
    let mut text = format!("{}\n", words.jobs);
    match jobs {
        Ok(jobs) => {
            for job in jobs {
                let state = State::of(&job.status, job.conclusion.as_deref()).word(words);
                let length = match (
                    millis(job.started_at.as_ref()),
                    millis(job.completed_at.as_ref()),
                ) {
                    (Some(start), Some(end)) => shown_length((end - start).max(0)),
                    (Some(start), None) if job.status == "in_progress" => {
                        shown_length((now - start).max(0))
                    }
                    _ => String::new(),
                };
                let _ = writeln!(text, "{state:<10} {}  {length}", one_line(&job.name));
            }
        }
        Err(why) => {
            let _ = writeln!(text, "{why}");
        }
    }
    json!({
        "title": format!("{} · {}", run.repo, run_label(run, false, words)),
        "fields": fields,
        "text": text.trim_end()
    })
}

/// The jobs of `run`, for its details.
pub fn jobs(gh: &Gh, run: &Run, within: Duration) -> std::result::Result<Vec<Job>, String> {
    actions::jobs_of(gh, &run.repo, run.id, within).map_err(|why| format!("{why:#}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(
        repo: &str,
        id: u64,
        workflow: u64,
        branch: &str,
        status: &str,
        conclusion: Option<&str>,
        created: i64,
    ) -> Run {
        let at = |seconds: i64| {
            chrono::DateTime::from_timestamp(seconds, 0)
                .expect("a time")
                .to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
        };
        Run {
            id,
            name: format!("W{workflow}"),
            workflow_id: workflow,
            path: String::new(),
            event: "push".into(),
            status: status.into(),
            conclusion: conclusion.map(str::to_owned),
            attempt: None,
            created_at: Some(at(created)),
            started_at: Some(at(created)),
            updated_at: Some(at(created + 75)),
            html_url: String::new(),
            head_branch: branch.into(),
            display_title: "Fix it".into(),
            actor: None,
            jobs: Vec::new(),
            repo: repo.into(),
        }
    }

    #[test]
    fn each_repository_is_read_once_whatever_its_case() {
        let names = ["acme/app", "Acme/App", "acme/web", "ACME/APP", "acme/web"];
        assert_eq!(
            unique(names.iter().map(|name| (*name).to_owned())),
            ["acme/app", "acme/web"]
        );
        let from_settings = Repos::of(Some(&json!(["Acme/App", " acme/app ", "acme/web"])), 10);
        assert_eq!(
            from_settings,
            Repos::Named(vec!["Acme/App".into(), "acme/web".into()])
        );
        let once = ["acme/web", "acme/app"];
        assert_eq!(
            unique(once.iter().map(|name| (*name).to_owned())),
            once,
            "the order kept"
        );
    }

    #[test]
    fn a_read_stands_longer_when_every_run_has_ended() {
        let read = |status: &str| Read {
            runs: vec![run("o/a", 1, 7, "main", status, None, 100)],
            unread: Vec::new(),
            repos: 1,
        };
        assert_eq!(stands_for(&Ok(read("in_progress"))), FRESH);
        assert_eq!(stands_for(&Ok(read("queued"))), FRESH);
        assert_eq!(stands_for(&Ok(read("completed"))), FRESH_IDLE);
        assert_eq!(stands_for(&Err("offline".into())), FRESH);
    }

    #[test]
    fn a_repository_not_read_this_time_keeps_its_runs_read_before() {
        let before = Read {
            runs: vec![
                run("o/a", 1, 7, "main", "completed", Some("failure"), 100),
                run("o/b", 2, 7, "main", "completed", Some("failure"), 90),
            ],
            unread: Vec::new(),
            repos: 2,
        };
        let now = Read {
            runs: vec![run("o/a", 3, 7, "main", "completed", Some("success"), 200)],
            unread: vec![("o/b".into(), "EOF".into())],
            repos: 2,
        };
        let kept = kept_over(now.clone(), &before);
        let ids: Vec<u64> = kept.runs.iter().map(|run| run.id).collect();
        assert_eq!(
            ids,
            [2, 3],
            "o/b's failure kept, the most pressing first; o/a as read now"
        );
        assert_eq!(kept.unread, now.unread, "and said not read");
        let all_read = Read {
            unread: Vec::new(),
            ..now.clone()
        };
        assert_eq!(kept_over(all_read.clone(), &before), all_read);
    }

    #[test]
    fn the_newest_run_of_each_workflow_on_each_branch_the_failed_and_waiting_first() {
        let words = Words::of(false);
        let fixed = newest_each(vec![
            run("o/a", 1, 7, "main", "completed", Some("failure"), 100),
            run("o/a", 2, 7, "main", "completed", Some("success"), 200),
            run("o/a", 3, 7, "dev", "completed", Some("failure"), 150),
            run("o/a", 4, 8, "main", "queued", None, 300),
            run("o/a", 5, 9, "main", "in_progress", None, 50),
            run("o/a", 6, 10, "main", "completed", Some("skipped"), 400),
        ]);
        let mut runs = fixed;
        order(&mut runs);
        let ids: Vec<u64> = runs.iter().map(|run| run.id).collect();
        assert_eq!(
            ids,
            [3, 4, 5, 2, 6],
            "a failure since fixed on its branch is not shown"
        );
        let read = Read {
            runs,
            unread: vec![("o/b".into(), "404".into())],
            repos: 2,
        };
        let shown = |filter: Filter, query: Option<&str>| -> Vec<String> {
            rows(&read, filter, query, 1_000_000, words)
                .iter()
                .map(|row| row["id"].as_str().unwrap_or_default().to_owned())
                .collect()
        };
        assert_eq!(
            shown(Filter::All, None),
            [
                "unread:o/b",
                "o/a/runs/3",
                "o/a/runs/4",
                "o/a/runs/5",
                "o/a/runs/2",
                "o/a/runs/6"
            ]
        );
        assert_eq!(shown(Filter::Failed, None), ["unread:o/b", "o/a/runs/3"]);
        assert_eq!(shown(Filter::Going, None), ["o/a/runs/4", "o/a/runs/5"]);
        assert_eq!(shown(Filter::All, Some("dev")), ["o/a/runs/3"]);
        // The counts beside the filters: each the rows that filter gives (the unread repository
        // where failures are looked for).
        for query in [None, Some("dev"), Some("o/b"), Some("found by nothing")] {
            let counts = counts(&read, query, words);
            assert_eq!(counts.len(), 3, "one for each filter");
            for (filter, name) in Filter::ALL.iter().zip(words.board_filters) {
                assert_eq!(
                    counts[name],
                    shown(*filter, query).len(),
                    "{name} {query:?}"
                );
            }
        }
        assert_eq!(
            Value::Object(counts(&read, None, words)),
            json!({"All": 6, "Failed": 2, "Running": 2})
        );
        let all = rows(&read, Filter::All, None, 1_000_000, words);
        assert_eq!(
            all[1]["cells"]["state"],
            json!({"text": "failure", "color": "red"})
        );
        assert_eq!(all[1]["cells"]["took"], "1m 15s");
        assert_eq!(
            all[2]["cells"]["state"], "queued",
            "a faint state is a plain tag"
        );
        assert_eq!(
            all[3]["cells"]["took"], "15m 50s",
            "a run going has taken until now"
        );
        assert_eq!(all[5]["tone"], "faint");
        let numbers = stats(&read, words);
        let values: Vec<&Value> = numbers["stats"]
            .as_array()
            .expect("stats")
            .iter()
            .map(|stat| &stat["value"])
            .collect();
        assert_eq!(values, [&json!(1), &json!(1), &json!(1), &json!(2)]);
    }

    #[test]
    fn repositories_named_in_the_settings_else_the_person_s_latest() {
        assert_eq!(Repos::of(None, 10), Repos::Pushed(10));
        assert_eq!(
            Repos::of(Some(&json!(["o/a", " o/b ", "../x", "nope", "o/a"])), 10),
            Repos::Named(vec!["o/a".into(), "o/b".into()])
        );
        assert_eq!(
            Repos::of(Some(&json!("o/c")), 3),
            Repos::Named(vec!["o/c".into()])
        );
        assert_eq!(Repos::of(Some(&json!(["-o/r"])), 3), Repos::Pushed(3));
        assert_eq!(shown_length(42_000), "42s");
        assert_eq!(shown_length(3_725_000), "1h 02m");
    }
}
