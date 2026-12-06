//! A pull request's Actions as a timeline (UnifyTerm 0.26): the newest run of each workflow on its
//! head commit, its jobs under it, each job's steps under the job. Or one run's, opened from the
//! table of runs (`board`).
//!
//! Read through gh's REST calls: the head commit (`gh pr view --json headRefOid`), the runs of
//! that commit (`actions/runs?head_sha=`), and each run's jobs with their steps
//! (`actions/runs/<id>/jobs`, the run's latest attempt). A job's wait for a runner is from its
//! `created_at` to its `started_at` (GitHub sets `started_at` when a runner takes it; a job carried
//! over from an earlier attempt keeps its first times, so it can start before it was made).
//!
//! Each read takes about 2 s a call here (three in a row, the jobs of each run at once), so reads
//! are kept: a timeline is answered from what was read, read again in the background once it is
//! older than [`FRESH_RUNNING`] (or [`FRESH_DONE`] when every run has ended), and the timeline is
//! told changed when what was read differs. The first read of a pull request is waited for up to
//! [`FIRST_WAIT`]; a longer one is said to be reading, and told changed when it is in.

use std::fmt::Write as _;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result, bail};
use serde::Deserialize;
use serde_json::{Value, json};
use ut_plugin_kit::rpc::{ASKED_WITHIN, Peer};
use ut_plugin_kit::text::one_line;

use crate::gh::{Gh, Target};
use crate::words::Words;

/// The timeline view, and the rule naming its states.
pub const VIEW: &str = "actions";
pub const RULE: &str = "actions";
/// How often UnifyTerm reads the timeline again while it is shown.
pub const REFRESH: u64 = 15;
/// How long a read stands while a run has not ended, and once every run has (a run can still be
/// run again).
const FRESH_RUNNING: Duration = Duration::from_secs(10);
const FRESH_DONE: Duration = Duration::from_secs(60);
/// How long the first read of a pull request is waited for: as long as any answer may take
/// (UnifyTerm waits 10 s; the plugin gives up before that).
const FIRST_WAIT: Duration = ASKED_WITHIN;
/// How long a read in the background may take, each call.
pub const READ_WITHIN: Duration = Duration::from_secs(30);
/// The pull requests whose reads are kept, and the ended runs whose jobs are kept.
const KEPT_MOST: usize = 16;
const DONE_KEPT_MOST: usize = 64;
/// The most runs and jobs GitHub is asked for in one call (its most a page).
const PAGE: u32 = 100;
/// The most rows a timeline is given (UnifyTerm draws 2000).
const ROWS_MOST: usize = 2000;

/// A state of a run, a job or a step, from the least to the most pressing: a run's row shows its
/// jobs' most pressing at each moment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Skipped,
    Success,
    Queued,
    Cancelled,
    Running,
    Failure,
}

impl State {
    const ALL: [Self; 6] = [
        Self::Skipped,
        Self::Success,
        Self::Queued,
        Self::Cancelled,
        Self::Running,
        Self::Failure,
    ];

    pub fn word(self, words: &Words) -> &'static str {
        words.states[self as usize]
    }

    pub fn color(self) -> &'static str {
        match self {
            Self::Skipped | Self::Queued => "faint",
            Self::Success => "green",
            Self::Cancelled => "yellow",
            Self::Running => "blue",
            Self::Failure => "red",
        }
    }

    /// GitHub's status and conclusion of a run, a job or a step.
    pub fn of(status: &str, conclusion: Option<&str>) -> Self {
        match status {
            "completed" => match conclusion.unwrap_or_default() {
                "success" | "neutral" => Self::Success,
                "skipped" | "stale" => Self::Skipped,
                "cancelled" => Self::Cancelled,
                // Waiting for someone to let it run.
                "action_required" => Self::Queued,
                // failure, timed_out, startup_failure, and any word GitHub adds.
                _ => Self::Failure,
            },
            "in_progress" => Self::Running,
            // queued, waiting, pending, requested.
            _ => Self::Queued,
        }
    }
}

/// The rule of the timeline's states.
pub fn rule(words: &Words) -> Value {
    let states: Vec<Value> = State::ALL
        .iter()
        .map(|state| json!({"state": state.word(words), "color": state.color()}))
        .collect();
    json!({"states": states})
}

/// A workflow run, as `actions/runs` gives it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Run {
    pub id: u64,
    #[serde(default, deserialize_with = "or_default")]
    pub name: String,
    #[serde(default, deserialize_with = "or_default")]
    pub workflow_id: u64,
    /// The workflow's file: a run's name when it has none.
    #[serde(default, deserialize_with = "or_default")]
    pub path: String,
    #[serde(default, deserialize_with = "or_default")]
    pub event: String,
    #[serde(default, deserialize_with = "or_default")]
    pub status: String,
    #[serde(default)]
    pub conclusion: Option<String>,
    /// Its attempt (none: the first).
    #[serde(default, rename = "run_attempt")]
    pub attempt: Option<u32>,
    #[serde(default)]
    pub created_at: Option<String>,
    #[serde(default, rename = "run_started_at")]
    pub started_at: Option<String>,
    #[serde(default)]
    pub updated_at: Option<String>,
    #[serde(default, deserialize_with = "or_default")]
    pub html_url: String,
    /// The branch it ran on, the commit's title, who started it.
    #[serde(default, deserialize_with = "or_default")]
    pub head_branch: String,
    #[serde(default, deserialize_with = "or_default")]
    pub display_title: String,
    #[serde(default)]
    pub actor: Option<Actor>,
    /// Its jobs (read apart).
    #[serde(skip)]
    pub jobs: Vec<Job>,
    /// Its repository, `owner/name` (set when read).
    #[serde(skip)]
    pub repo: String,
}

impl Run {
    pub fn state(&self) -> State {
        State::of(&self.status, self.conclusion.as_deref())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Actor {
    #[serde(default, deserialize_with = "or_default")]
    pub login: String,
}

/// GitHub may write null where a field has nothing (a run's `name`, by its schema): read as
/// missing, so one null does not lose the whole timeline.
fn or_default<'de, D, T>(reader: D) -> std::result::Result<T, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Default + Deserialize<'de>,
{
    Ok(Option::<T>::deserialize(reader)?.unwrap_or_default())
}

/// A job of a run, as `actions/runs/<id>/jobs` gives it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Job {
    pub id: u64,
    #[serde(default, deserialize_with = "or_default")]
    pub name: String,
    #[serde(default, deserialize_with = "or_default")]
    pub status: String,
    #[serde(default)]
    pub conclusion: Option<String>,
    #[serde(default)]
    pub created_at: Option<String>,
    #[serde(default)]
    pub started_at: Option<String>,
    #[serde(default)]
    pub completed_at: Option<String>,
    #[serde(default, deserialize_with = "or_default")]
    pub html_url: String,
    /// The runner that took it; none: it never ran (cancelled while it waited).
    #[serde(default)]
    pub runner_name: Option<String>,
    #[serde(default, deserialize_with = "or_default")]
    pub steps: Vec<Step>,
}

impl Job {
    /// A runner took it. GitHub sets `started_at` even for a job that never ran (to when it was
    /// made), and may give no steps for one that ran: the runner says.
    fn ran(&self) -> bool {
        !self.steps.is_empty()
            || self
                .runner_name
                .as_deref()
                .is_some_and(|name| !name.is_empty())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Step {
    #[serde(default, deserialize_with = "or_default")]
    pub name: String,
    #[serde(default, deserialize_with = "or_default")]
    pub number: u32,
    #[serde(default, deserialize_with = "or_default")]
    pub status: String,
    #[serde(default)]
    pub conclusion: Option<String>,
    #[serde(default)]
    pub started_at: Option<String>,
    #[serde(default)]
    pub completed_at: Option<String>,
}

/// A time GitHub wrote (RFC 3339), in milliseconds; none when it wrote none.
pub fn millis(time: Option<&String>) -> Option<i64> {
    chrono::DateTime::parse_from_rfc3339(time?)
        .ok()
        .map(|time| time.timestamp_millis())
}

/// A segment: from, to (none: not ended), state.
type Piece = (i64, Option<i64>, State);

fn segment((start, end, state): Piece, words: &Words) -> Value {
    match end {
        Some(end) => json!({"start": start, "end": end.max(start), "state": state.word(words)}),
        None => json!({"start": start, "state": state.word(words)}),
    }
}

/// A step's segment: from its start, as long as it ran (one that never started has none).
fn step_pieces(step: &Step) -> Vec<Piece> {
    let Some(start) = millis(step.started_at.as_ref()) else {
        return Vec::new();
    };
    let state = State::of(&step.status, step.conclusion.as_deref());
    let end = if step.status == "completed" {
        Some(millis(step.completed_at.as_ref()).unwrap_or(start))
    } else {
        None
    };
    vec![(start, end, state)]
}

/// A job's segments: its wait for a runner (from when it was made, or from its start when that
/// came first: carried over from an earlier attempt), then its run in its state. A job that ended
/// with no runner never ran: it waited until its end (cancelled while queued), or was skipped.
fn job_pieces(job: &Job) -> Vec<Piece> {
    let created = millis(job.created_at.as_ref());
    let started = millis(job.started_at.as_ref());
    let completed = millis(job.completed_at.as_ref());
    let Some(begin) = [created, started].into_iter().flatten().min() else {
        return Vec::new();
    };
    let state = State::of(&job.status, job.conclusion.as_deref());
    let waited = |until: i64| (until > begin).then_some((begin, Some(until), State::Queued));
    match job.status.as_str() {
        "completed" if !job.ran() => {
            let end = completed.unwrap_or(begin);
            if state == State::Skipped {
                return vec![(begin, Some(end), state)];
            }
            waited(end)
                .into_iter()
                .chain([(end, Some(end), state)])
                .collect()
        }
        "completed" => {
            let start = started.unwrap_or(begin);
            waited(start)
                .into_iter()
                .chain([(start, Some(completed.unwrap_or(start)), state)])
                .collect()
        }
        "in_progress" => {
            let start = started.unwrap_or(begin);
            waited(start)
                .into_iter()
                .chain([(start, None, state)])
                .collect()
        }
        _ => vec![(begin, None, State::Queued)],
    }
}

/// A run's own segment, given only when it has no jobs (yet): else UnifyTerm draws its jobs'.
fn run_pieces(run: &Run) -> Vec<Piece> {
    if !run.jobs.is_empty() {
        return Vec::new();
    }
    let Some(created) = millis(run.created_at.as_ref()) else {
        return Vec::new();
    };
    let state = State::of(&run.status, run.conclusion.as_deref());
    match state {
        State::Queued | State::Running => {
            let start = millis(run.started_at.as_ref()).unwrap_or(created);
            vec![(start, None, state)]
        }
        _ => vec![(
            created,
            Some(millis(run.updated_at.as_ref()).unwrap_or(created)),
            state,
        )],
    }
}

/// A run's name: its workflow's, else its workflow's file, else its number.
fn run_name(run: &Run) -> String {
    [&run.name, &run.path]
        .into_iter()
        .find(|name| !name.trim().is_empty())
        .map_or_else(|| format!("#{}", run.id), |name| one_line(name))
}

/// A run's label: its name, its attempt when it was run again, and what started it when two runs
/// shown have one name.
pub fn run_label(run: &Run, twin: bool, words: &Words) -> String {
    let mut label = run_name(run);
    let attempt = run.attempt.unwrap_or(1);
    if attempt > 1 {
        let _ = write!(label, "{}{}{}", words.attempt.0, attempt, words.attempt.1);
    }
    if twin && !run.event.trim().is_empty() {
        let _ = write!(label, " · {}", one_line(&run.event));
    }
    label
}

/// The timeline's rows: each run, its jobs under it, each job's steps under the job.
pub fn rows(runs: &[Run], words: &Words) -> Vec<Value> {
    let mut rows = Vec::new();
    for run in runs {
        let twin = runs
            .iter()
            .any(|other| other.id != run.id && run_name(other) == run_name(run));
        let run_id = format!("run:{}", run.id);
        rows.push(json!({
            "id": run_id,
            "label": run_label(run, twin, words),
            "segments": run_pieces(run).into_iter().map(|piece| segment(piece, words)).collect::<Vec<_>>(),
        }));
        for job in &run.jobs {
            let job_id = format!("job:{}", job.id);
            rows.push(json!({
                "id": job_id,
                "parent": run_id,
                "label": one_line(&job.name),
                "segments": job_pieces(job).into_iter().map(|piece| segment(piece, words)).collect::<Vec<_>>(),
            }));
            let mut steps: Vec<&Step> = job.steps.iter().collect();
            steps.sort_by_key(|step| step.number);
            for step in steps {
                rows.push(json!({
                    "id": format!("{job_id}:{}", step.number),
                    "parent": job_id,
                    "label": one_line(&step.name),
                    "segments": step_pieces(step).into_iter().map(|piece| segment(piece, words)).collect::<Vec<_>>(),
                }));
            }
        }
    }
    rows.truncate(ROWS_MOST);
    rows
}

/// The page of a row: a run's, a job's, or a job's at a step.
fn page_of(runs: &[Run], row: &str) -> Option<String> {
    if let Some(id) = row.strip_prefix("run:") {
        return runs
            .iter()
            .find(|run| run.id.to_string() == id)
            .map(|run| run.html_url.clone());
    }
    let rest = row.strip_prefix("job:")?;
    let (id, step) = match rest.split_once(':') {
        Some((id, step)) => (id, Some(step)),
        None => (rest, None),
    };
    let job = runs
        .iter()
        .flat_map(|run| &run.jobs)
        .find(|job| job.id.to_string() == id)?;
    Some(match step {
        Some(step) => format!("{}#step:{step}:1", job.html_url),
        None => job.html_url.clone(),
    })
}

/// The newest run of each workflow (and what started it: a push and a pull request's runs of one
/// commit are both checks), by name.
fn newest(mut runs: Vec<Run>) -> Vec<Run> {
    runs.sort_by(|a, b| {
        (&a.name, &a.event, a.workflow_id)
            .cmp(&(&b.name, &b.event, b.workflow_id))
            .then_with(|| millis(b.created_at.as_ref()).cmp(&millis(a.created_at.as_ref())))
            .then_with(|| b.id.cmp(&a.id))
    });
    runs.dedup_by(|later, kept| later.workflow_id == kept.workflow_id && later.event == kept.event);
    runs
}

/// Whose runs a timeline draws: a pull request's (its newest commit's), or one run's.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    Pr(Target),
    Run { repo: String, id: u64 },
}

impl Source {
    /// The id it is kept by, and named by in an `open`: `owner/name#12`, `owner/name/runs/34`.
    pub fn id(&self) -> String {
        match self {
            Self::Pr(target) => target.id(),
            Self::Run { repo, id } => run_id(repo, *id),
        }
    }

    /// A pull request's id, or a run's.
    pub fn named(item: &str) -> Option<Self> {
        if let Some((repo, id)) = item.rsplit_once("/runs/") {
            let target = Target::named(&format!("{repo}#1"), false)?;
            return Some(Self::Run {
                repo: target.repo,
                id: id.parse().ok().filter(|id| *id > 0)?,
            });
        }
        Target::named(item, true).map(Self::Pr)
    }

    fn repo(&self) -> &str {
        match self {
            Self::Pr(target) => &target.repo,
            Self::Run { repo, .. } => repo,
        }
    }
}

/// A run's id: its repository's, then its number.
pub fn run_id(repo: &str, id: u64) -> String {
    format!("{repo}/runs/{id}")
}

/// What is known of a pull request's runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Now {
    /// Being read for the first time, longer than waited.
    Reading,
    Read(Vec<Run>),
    /// Why they could not be read.
    Failed(String),
}

#[derive(Debug)]
struct Kept {
    pr: String,
    at: Instant,
    now: Now,
    /// The runs last read well: their pages stay at hand when a later read fails (UnifyTerm keeps
    /// showing the rows).
    good: Option<Vec<Run>>,
    /// Made old (`R`): read again when next asked for.
    old: bool,
}

impl Kept {
    /// Read lately enough. Runs that have all ended stand longer; none at all do not (a commit's
    /// runs begin a moment after it is pushed).
    fn fresh(&self) -> bool {
        let ended = matches!(&self.now, Now::Read(runs)
            if !runs.is_empty() && runs.iter().all(|run| run.status == "completed"));
        !self.old && self.at.elapsed() < if ended { FRESH_DONE } else { FRESH_RUNNING }
    }
}

#[derive(Debug, Default)]
struct Inner {
    /// Read, the newest last.
    kept: Vec<Kept>,
    /// The pull requests being read.
    reading: Vec<String>,
    /// The jobs of ended runs, by run and attempt: they change no more.
    done: Vec<((u64, u32), Vec<Job>)>,
}

/// The runs read and being read, shared with the reads in the background.
#[derive(Debug, Clone, Default)]
pub struct Runs {
    inner: Arc<(Mutex<Inner>, Condvar)>,
}

impl Runs {
    fn inner(&self) -> MutexGuard<'_, Inner> {
        self.inner.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The runs of `target` as known now: read before (read again in the background when old),
    /// or read now, waited for up to [`FIRST_WAIT`].
    pub fn of(&self, gh: &Gh, peer: &Peer, target: &Source) -> Now {
        let pr = target.id();
        let mut inner = self.inner();
        let stale = inner
            .kept
            .iter()
            .find(|kept| kept.pr == pr)
            .is_none_or(|kept| !kept.fresh());
        if stale && !inner.reading.contains(&pr) {
            inner.reading.push(pr.clone());
            let (runs, gh, peer, target) = (self.clone(), gh.clone(), peer.clone(), target.clone());
            std::thread::spawn(move || runs.read(&gh, &peer, &target));
        }
        let (inner, _) = self
            .inner
            .1
            .wait_timeout_while(inner, FIRST_WAIT, |inner| {
                !inner.kept.iter().any(|kept| kept.pr == pr)
            })
            .unwrap_or_else(PoisonError::into_inner);
        inner
            .kept
            .iter()
            .find(|kept| kept.pr == pr)
            .map_or(Now::Reading, |kept| kept.now.clone())
    }

    /// Every read old: each is read again when next asked for.
    pub fn forget(&self) {
        for kept in &mut self.inner().kept {
            kept.old = true;
        }
    }

    /// The page of a row of any timeline read.
    pub fn page(&self, row: &str) -> Option<String> {
        self.inner()
            .kept
            .iter()
            .rev()
            .find_map(|kept| page_of(kept.good.as_ref()?, row))
    }

    /// Reads `target`'s runs, keeps them, and tells the timeline when they differ from before.
    fn read(&self, gh: &Gh, peer: &Peer, target: &Source) {
        let pr = target.id();
        let now = match self.read_runs(gh, target) {
            Ok(runs) => Now::Read(runs),
            Err(why) => Now::Failed(format!("{why:#}")),
        };
        let changed = self.keep(&pr, now);
        if changed {
            peer.changed(VIEW, None);
        }
    }

    /// Keeps what was read of `pr`; whether it differs from what was kept.
    fn keep(&self, pr: &str, now: Now) -> bool {
        let mut inner = self.inner();
        inner.reading.retain(|reading| reading != pr);
        let before = inner
            .kept
            .iter()
            .position(|kept| kept.pr == pr)
            .map(|at| inner.kept.remove(at));
        let changed = before.as_ref().map(|kept| &kept.now) != Some(&now);
        let good = match &now {
            Now::Read(runs) => Some(runs.clone()),
            _ => before.and_then(|kept| kept.good),
        };
        inner.kept.push(Kept {
            pr: pr.to_owned(),
            at: Instant::now(),
            now,
            good,
            old: false,
        });
        let over = inner.kept.len().saturating_sub(KEPT_MOST);
        inner.kept.drain(..over);
        drop(inner);
        self.inner.1.notify_all();
        changed
    }

    fn read_runs(&self, gh: &Gh, source: &Source) -> Result<Vec<Run>> {
        let runs = match source {
            Source::Pr(target) => Self::pr_runs(gh, target)?,
            Source::Run { repo, id } => {
                let read = gh.json(
                    &["api", &format!("repos/{repo}/actions/runs/{id}")],
                    READ_WITHIN,
                )?;
                vec![serde_json::from_value(read).context("GitHub's run could not be read")?]
            }
        };
        self.with_jobs(gh, source.repo(), runs)
    }

    /// The newest run of each workflow on `target`'s newest commit.
    fn pr_runs(gh: &Gh, target: &Target) -> Result<Vec<Run>> {
        let number = target.number.to_string();
        let head = gh.json(
            &[
                "pr",
                "view",
                &number,
                "-R",
                &target.repo,
                "--json",
                "headRefOid",
            ],
            READ_WITHIN,
        )?;
        let sha = head
            .get("headRefOid")
            .and_then(Value::as_str)
            .filter(|sha| !sha.is_empty() && sha.bytes().all(|b| b.is_ascii_hexdigit()))
            .context("gh gave no head commit")?;
        let path = format!(
            "repos/{}/actions/runs?head_sha={sha}&per_page={PAGE}",
            target.repo
        );
        let listed = gh.json(&["api", &path], READ_WITHIN)?;
        let runs: Vec<Run> = serde_json::from_value(
            listed
                .get("workflow_runs")
                .cloned()
                .context("GitHub gave no workflow runs")?,
        )
        .context("GitHub's workflow runs could not be read")?;
        Ok(newest(runs))
    }

    /// `runs` with their jobs, each run's read at once: an ended run's as read before.
    fn with_jobs(&self, gh: &Gh, repo: &str, mut runs: Vec<Run>) -> Result<Vec<Run>> {
        let reads: Vec<_> = runs
            .iter()
            .map(|run| {
                let key = (run.id, run.attempt.unwrap_or(1));
                let done = self
                    .inner()
                    .done
                    .iter()
                    .find(|(kept, _)| *kept == key)
                    .map(|(_, jobs)| jobs.clone());
                let (gh, repo, ended) = (gh.clone(), repo.to_owned(), run.status == "completed");
                // Kept once read when the run has ended: its jobs change no more.
                std::thread::spawn(move || match done {
                    Some(jobs) => Ok((key, jobs, false)),
                    None => jobs_of(&gh, &repo, key.0, READ_WITHIN).map(|jobs| (key, jobs, ended)),
                })
            })
            .collect();
        for (run, read) in runs.iter_mut().zip(reads) {
            let (key, jobs, keep) = read
                .join()
                .unwrap_or_else(|_| Err(anyhow::anyhow!("reading the jobs stopped")))?;
            if keep {
                let mut inner = self.inner();
                inner.done.push((key, jobs.clone()));
                let over = inner.done.len().saturating_sub(DONE_KEPT_MOST);
                inner.done.drain(..over);
            }
            run.jobs = jobs;
            repo.clone_into(&mut run.repo);
        }
        Ok(runs)
    }
}

/// The jobs of a run's latest attempt, with their steps.
pub fn jobs_of(gh: &Gh, repo: &str, run: u64, within: Duration) -> Result<Vec<Job>> {
    let path = format!("repos/{repo}/actions/runs/{run}/jobs?per_page={PAGE}");
    let listed = gh.json(&["api", &path], within)?;
    let Some(jobs) = listed.get("jobs").cloned() else {
        bail!("GitHub gave no jobs of run {run}");
    };
    serde_json::from_value(jobs).with_context(|| format!("the jobs of run {run} could not be read"))
}

/// The pull requests whose reads are kept, the oldest first.
#[cfg(test)]
fn kept_prs(runs: &Runs) -> Vec<String> {
    runs.inner()
        .kept
        .iter()
        .map(|kept| kept.pr.clone())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const T0: &str = "2026-12-04T19:46:45Z";

    fn at(seconds: i64) -> String {
        let base = chrono::DateTime::parse_from_rfc3339(T0).expect("a time");
        (base + chrono::Duration::seconds(seconds))
            .to_utc()
            .to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
    }

    fn step(
        number: u32,
        status: &str,
        conclusion: Option<&str>,
        from: Option<i64>,
        to: Option<i64>,
    ) -> Step {
        Step {
            name: format!("step {number}"),
            number,
            status: status.into(),
            conclusion: conclusion.map(str::to_owned),
            started_at: from.map(at),
            completed_at: to.map(at),
        }
    }

    fn job(
        id: u64,
        status: &str,
        conclusion: Option<&str>,
        times: [Option<i64>; 3],
        steps: Vec<Step>,
    ) -> Job {
        Job {
            id,
            name: format!("job {id}"),
            status: status.into(),
            conclusion: conclusion.map(str::to_owned),
            created_at: times[0].map(at),
            started_at: times[1].map(at),
            completed_at: times[2].map(at),
            html_url: format!("https://github.com/o/r/actions/runs/1/job/{id}"),
            runner_name: None,
            steps,
        }
    }

    fn run(id: u64, name: &str, workflow: u64, event: &str, created: i64) -> Run {
        Run {
            id,
            name: name.into(),
            workflow_id: workflow,
            event: event.into(),
            status: "completed".into(),
            conclusion: Some("success".into()),
            attempt: Some(1),
            path: String::new(),
            created_at: Some(at(created)),
            started_at: Some(at(created)),
            updated_at: Some(at(created + 60)),
            html_url: format!("https://github.com/o/r/actions/runs/{id}"),
            head_branch: String::new(),
            display_title: String::new(),
            actor: None,
            repo: String::new(),
            jobs: Vec::new(),
        }
    }

    /// Pieces in seconds after T0, each `state from-to` (`…` not ended).
    fn text(pieces: &[Piece]) -> Vec<String> {
        let base = millis(Some(&T0.to_owned())).expect("a time");
        pieces
            .iter()
            .map(|(start, end, state)| {
                let end = end.map_or("…".to_owned(), |end| ((end - base) / 1000).to_string());
                format!("{state:?} {}-{end}", (start - base) / 1000)
            })
            .collect()
    }

    #[test]
    fn github_s_words_are_six_states_least_pressing_first() {
        let cases = [
            ("completed", Some("success"), State::Success),
            ("completed", Some("neutral"), State::Success),
            ("completed", Some("failure"), State::Failure),
            ("completed", Some("timed_out"), State::Failure),
            ("completed", Some("startup_failure"), State::Failure),
            ("completed", Some("a new word"), State::Failure),
            ("completed", Some("cancelled"), State::Cancelled),
            ("completed", Some("skipped"), State::Skipped),
            ("completed", Some("action_required"), State::Queued),
            ("in_progress", None, State::Running),
            ("queued", None, State::Queued),
            ("waiting", None, State::Queued),
            ("pending", None, State::Queued),
        ];
        for (status, conclusion, state) in cases {
            assert_eq!(
                State::of(status, conclusion),
                state,
                "{status} {conclusion:?}"
            );
        }
        let words = Words::of(false);
        assert_eq!(
            rule(words)["states"]
                .as_array()
                .expect("states")
                .iter()
                .map(|s| format!(
                    "{} {}",
                    s["state"].as_str().unwrap_or_default(),
                    s["color"].as_str().unwrap_or_default()
                ))
                .collect::<Vec<_>>(),
            [
                "skipped faint",
                "success green",
                "queued faint",
                "cancelled yellow",
                "running blue",
                "failure red"
            ]
        );
    }

    #[test]
    fn a_job_s_wait_for_a_runner_comes_before_its_run() {
        let ran = vec![step(1, "completed", Some("success"), Some(601), Some(602))];
        // Waited ten minutes for a runner (macOS), then ran.
        assert_eq!(
            text(&job_pieces(&job(
                1,
                "completed",
                Some("success"),
                [Some(0), Some(600), Some(750)],
                ran.clone()
            ))),
            ["Queued 0-600", "Success 600-750"]
        );
        // Carried over from an earlier attempt: made after it ran, no wait.
        assert_eq!(
            text(&job_pieces(&job(
                2,
                "completed",
                Some("success"),
                [Some(1000), Some(2), Some(100)],
                ran.clone()
            ))),
            ["Success 2-100"]
        );
        // Cancelled while queued (GitHub sets its start when it was made): waited until its end.
        assert_eq!(
            text(&job_pieces(&job(
                3,
                "completed",
                Some("cancelled"),
                [Some(0), Some(0), Some(900)],
                Vec::new()
            ))),
            ["Queued 0-900", "Cancelled 900-900"]
        );
        // Ran with no steps given: a runner took it.
        let mut stepless = job(
            8,
            "completed",
            Some("success"),
            [Some(0), Some(2), Some(300)],
            Vec::new(),
        );
        stepless.runner_name = Some("GitHub Actions 1000009498".into());
        assert_eq!(
            text(&job_pieces(&stepless)),
            ["Queued 0-2", "Success 2-300"]
        );
        // Skipped (its `if` false).
        assert_eq!(
            text(&job_pieces(&job(
                4,
                "completed",
                Some("skipped"),
                [Some(5), Some(5), Some(5)],
                Vec::new()
            ))),
            ["Skipped 5-5"]
        );
        // Skipped in the first attempt, carried over to the second (made then): where it was.
        assert_eq!(
            text(&job_pieces(&job(
                9,
                "completed",
                Some("skipped"),
                [Some(1000), Some(5), Some(5)],
                Vec::new()
            ))),
            ["Skipped 5-5"]
        );
        // Running, after a wait; and still queued.
        assert_eq!(
            text(&job_pieces(&job(
                5,
                "in_progress",
                None,
                [Some(0), Some(30), None],
                ran.clone()
            ))),
            ["Queued 0-30", "Running 30-…"]
        );
        assert_eq!(
            text(&job_pieces(&job(
                6,
                "queued",
                None,
                [Some(40), Some(40), None],
                Vec::new()
            ))),
            ["Queued 40-…"]
        );
        assert_eq!(
            text(&job_pieces(&job(
                7,
                "queued",
                None,
                [None, None, None],
                Vec::new()
            ))),
            [] as [String; 0]
        );
    }

    #[test]
    fn a_step_is_one_segment_from_its_start() {
        assert_eq!(
            text(&step_pieces(&step(
                1,
                "completed",
                Some("failure"),
                Some(3),
                Some(9)
            ))),
            ["Failure 3-9"]
        );
        assert_eq!(
            text(&step_pieces(&step(
                2,
                "completed",
                Some("skipped"),
                Some(9),
                None
            ))),
            ["Skipped 9-9"]
        );
        assert_eq!(
            text(&step_pieces(&step(3, "in_progress", None, Some(9), None))),
            ["Running 9-…"]
        );
        assert_eq!(
            text(&step_pieces(&step(4, "queued", None, None, None))),
            [] as [String; 0]
        );
    }

    #[test]
    fn the_newest_run_of_each_workflow_its_jobs_and_steps_are_rows() {
        let words = Words::of(false);
        let mut ci_old = run(10, "CI", 1, "push", 0);
        ci_old.conclusion = Some("failure".into());
        let mut ci = run(11, "CI", 1, "push", 100);
        ci.attempt = Some(2);
        let ci_pr = run(12, "CI", 1, "pull_request", 100);
        let mut lint = run(13, "Lint", 2, "push", 100);
        lint.status = "queued".into();
        lint.conclusion = None;
        let mut runs = newest(vec![lint, ci_old, ci_pr, ci]);
        assert_eq!(
            runs.iter().map(|run| run.id).collect::<Vec<_>>(),
            [12, 11, 13],
            "by name, then what started it"
        );
        runs[0].jobs = vec![job(
            7,
            "completed",
            Some("failure"),
            [Some(100), Some(110), Some(200)],
            vec![
                step(2, "completed", Some("failure"), Some(150), Some(200)),
                step(1, "completed", Some("success"), Some(110), Some(150)),
            ],
        )];
        let rows = rows(&runs, words);
        let shown: Vec<String> = rows
            .iter()
            .map(|row| {
                format!(
                    "{} <{}> {} {}",
                    row["id"].as_str().unwrap_or_default(),
                    row["parent"].as_str().unwrap_or_default(),
                    row["label"].as_str().unwrap_or_default(),
                    row["segments"]
                        .as_array()
                        .expect("segments")
                        .iter()
                        .map(|s| s["state"].as_str().unwrap_or_default())
                        .collect::<Vec<_>>()
                        .join(",")
                )
            })
            .collect();
        assert_eq!(
            shown,
            [
                "run:12 <> CI · pull_request ",
                "job:7 <run:12> job 7 queued,failure",
                "job:7:1 <job:7> step 1 success",
                "job:7:2 <job:7> step 2 failure",
                "run:11 <> CI (attempt 2) · push success",
                "run:13 <> Lint queued",
            ]
        );
        assert_eq!(rows[5]["segments"][0].get("end"), None, "queued: not ended");
        assert_eq!(
            page_of(&runs, "run:11").as_deref(),
            Some("https://github.com/o/r/actions/runs/11")
        );
        assert_eq!(
            page_of(&runs, "job:7").as_deref(),
            Some("https://github.com/o/r/actions/runs/1/job/7")
        );
        assert_eq!(
            page_of(&runs, "job:7:2").as_deref(),
            Some("https://github.com/o/r/actions/runs/1/job/7#step:2:1")
        );
        assert_eq!(page_of(&runs, "job:8"), None);
        let zh = rows_text_zh(&runs);
        assert_eq!(
            zh,
            [
                "CI · pull_request",
                "job 7",
                "step 1",
                "step 2",
                "CI（第 2 次） · push",
                "Lint"
            ]
        );
    }

    fn rows_text_zh(runs: &[Run]) -> Vec<String> {
        rows(runs, Words::of(true))
            .iter()
            .map(|row| row["label"].as_str().unwrap_or_default().to_owned())
            .collect()
    }

    #[test]
    fn a_null_reads_as_nothing_and_a_run_with_no_name_is_named_by_its_file() {
        let runs: Vec<Run> = serde_json::from_value(json!([
            {"id": 1, "name": null, "path": ".github/workflows/ci.yml", "workflow_id": null, "event": null,
             "status": null, "conclusion": null, "run_attempt": null, "created_at": null, "html_url": null},
            {"id": 2},
            {"id": 5, "name": "CI", "event": null},
            {"id": 6, "name": "CI", "event": "push"}
        ]))
        .expect("read");
        let jobs: Vec<Job> = serde_json::from_value(json!([
            {"id": 3, "name": null, "status": null, "steps": null, "runner_name": null, "html_url": null},
            {"id": 4, "steps": [{"number": null, "name": null, "status": null}]}
        ]))
        .expect("read");
        assert_eq!((jobs[0].steps.len(), jobs[1].steps.len()), (0, 1));
        let words = Words::of(false);
        let labels: Vec<String> = rows(&runs, words)
            .iter()
            .map(|row| row["label"].as_str().unwrap_or_default().to_owned())
            .collect();
        assert_eq!(
            labels,
            [".github/workflows/ci.yml", "#2", "CI", "CI · push"],
            "what started a run said only when known"
        );
    }

    #[test]
    fn a_read_is_kept_told_when_it_differs_and_the_oldest_let_go() {
        let runs = Runs::default();
        assert!(runs.keep("o/r#1", Now::Read(Vec::new())), "the first: told");
        assert!(
            !runs.keep("o/r#1", Now::Read(Vec::new())),
            "the same: not told"
        );
        assert!(runs.keep("o/r#1", Now::Failed("502".into())));
        for n in 0..KEPT_MOST {
            runs.keep(&format!("o/r#{}", n + 10), Now::Read(Vec::new()));
        }
        let kept = kept_prs(&runs);
        assert_eq!(kept.len(), KEPT_MOST);
        assert_eq!(kept[0], "o/r#10", "the oldest (#1) let go");
    }

    #[test]
    fn a_failed_read_leaves_the_pages_of_the_runs_read_before() {
        let runs = Runs::default();
        let mut one = run(1, "CI", 1, "push", 0);
        one.html_url = "https://github.com/o/r/actions/runs/1".into();
        runs.keep("o/r#1", Now::Read(vec![one.clone()]));
        assert!(
            runs.keep("o/r#1", Now::Failed("EOF".into())),
            "told: the read failed"
        );
        runs.keep("o/r#1", Now::Failed("EOF again".into()));
        assert_eq!(runs.page("run:1").as_deref(), Some(one.html_url.as_str()));
        runs.keep("o/r#1", Now::Read(Vec::new()));
        assert_eq!(
            runs.page("run:1"),
            None,
            "a read that went says what is now"
        );
    }

    #[test]
    fn a_read_stands_shorter_while_a_run_has_not_ended() {
        let mut ended = run(1, "CI", 1, "push", 0);
        let kept = |now: Now, ago: Duration| Kept {
            pr: "o/r#1".into(),
            at: Instant::now().checked_sub(ago).expect("a time"),
            now,
            good: None,
            old: false,
        };
        assert!(kept(Now::Read(vec![ended.clone()]), Duration::from_secs(30)).fresh());
        assert!(!kept(Now::Read(vec![ended.clone()]), Duration::from_secs(61)).fresh());
        ended.status = "in_progress".into();
        assert!(!kept(Now::Read(vec![ended]), Duration::from_secs(11)).fresh());
        assert!(!kept(Now::Failed(String::new()), Duration::from_secs(11)).fresh());
        assert!(
            !kept(Now::Read(Vec::new()), Duration::from_secs(11)).fresh(),
            "no runs yet"
        );
        assert!(kept(Now::Failed(String::new()), Duration::from_secs(1)).fresh());
        // Made old: at once, however lately read.
        let runs = Runs::default();
        runs.keep("o/r#1", Now::Read(Vec::new()));
        assert!(runs.inner().kept[0].fresh());
        runs.forget();
        assert!(!runs.inner().kept[0].fresh(), "R reads again");
    }
}
