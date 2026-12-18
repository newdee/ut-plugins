//! UnifyTerm's GitHub plugin: the person's notifications as an inbox (pull requests and issues
//! read with their comments, reviews and checks), their open pull requests with their checks in
//! the side column, a count in the tab row, a line at the window's foot for each new notification,
//! comments, approvals and reruns (each asked first), with UnifyTerm 0.15 the Actions of the
//! person's repositories as a table (the failed first; their failed jobs run again, asked first),
//! and with UnifyTerm 0.26 a pull request's or a run's Actions as a timeline of its runs, jobs and
//! steps.
//!
//! It speaks UnifyTerm's plugin protocol 1 (`ut-plugin-kit`) and does all its GitHub work through
//! gh, as the person gh is signed in as. News is found by asking every `poll_seconds`.

mod actions;
mod board;
mod changes;
mod gh;
mod show;
mod tools;
mod words;

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result, bail};
use serde_json::{Value, json};
use ut_plugin_kit::command::Program;
use ut_plugin_kit::kept::Kept as Shared;
use ut_plugin_kit::rpc::{self, ASKED_WITHIN, Hello, Peer, Refusal};
use ut_plugin_kit::text::one_line;

use crate::actions::Runs;
use crate::board::Board;
use crate::changes::Changes;
use crate::gh::{Ci, Gh, Note, Pr, SignedOut, Target};
use crate::words::Words;

/// The notifications view, and the view of the person's own pull requests.
pub const INBOX: &str = "inbox";
pub const PRS: &str = "prs";
/// How long a read in the background may take.
const SYNC_WITHIN: Duration = Duration::from_secs(30);
/// The settings' defaults and bounds. GitHub asks clients to poll notifications at most once a
/// minute (`X-Poll-Interval: 60`).
const POLL_DEFAULT: u64 = 60;
const NOTES_DEFAULT: u64 = 50;
const NOTES_MOST: u64 = 50;
/// The most new notifications told at the window's foot in one round.
const NOTIFY_MOST: usize = 5;

/// What the settings ask for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
    pub poll: Duration,
    /// Only the notifications the person takes part in (not every watched repository's).
    pub participating: bool,
    /// Opening a notification marks it read on GitHub, as its page does.
    pub mark_read: bool,
    pub notes: u32,
}

impl Settings {
    fn read(hello: &Hello) -> Self {
        Self {
            poll: Duration::from_secs(hello.number("poll_seconds", POLL_DEFAULT, 1, 86_400)),
            participating: hello.flag("participating", false),
            mark_read: hello.flag("mark_read", true),
            notes: u32::try_from(hello.number("notifications", NOTES_DEFAULT, 1, NOTES_MOST))
                .unwrap_or(50),
        }
    }
}

/// What was read from GitHub, kept in the plugin's folder so the lists show at once next time.
#[derive(Debug, Default, Clone, serde::Serialize, serde::Deserialize)]
pub struct Kept {
    #[serde(default)]
    pub notes: Vec<Note>,
    #[serde(default)]
    pub prs: Vec<Pr>,
    #[serde(default)]
    pub login: Option<String>,
    /// The notifications read here, with the time each had then: read here until GitHub says so
    /// too (a round may read them before GitHub has the mark, and with `mark_read = false` it is
    /// never told), or until something new happens on them.
    #[serde(default)]
    pub read_here: HashMap<String, i64>,
}

impl Kept {
    /// What GitHub gave, with each notification read here kept read while nothing new happened
    /// on it; a mark GitHub agrees with, or one overtaken by news, is let go.
    fn keep_read_here(&mut self, notes: &mut [Note]) {
        let mut still = HashMap::new();
        for note in notes.iter_mut() {
            if let Some(&updated) = self.read_here.get(&note.id)
                && note.updated == updated
                && note.unread
            {
                note.unread = false;
                still.insert(note.id.clone(), updated);
            }
        }
        self.read_here = still;
    }
}

/// The inbox's filters, in the order the manifest gives their names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Filter {
    All,
    Unread,
    Review,
    Mentioned,
    Assigned,
}

impl Filter {
    fn named(name: Option<&str>, words: &Words) -> Self {
        match words.filters.iter().position(|word| Some(*word) == name) {
            Some(1) => Self::Unread,
            Some(2) => Self::Review,
            Some(3) => Self::Mentioned,
            Some(4) => Self::Assigned,
            _ => Self::All,
        }
    }

    fn takes(self, note: &Note) -> bool {
        match self {
            Self::All => true,
            Self::Unread => note.unread,
            Self::Review => note.reason == "review_requested",
            Self::Mentioned => matches!(note.reason.as_str(), "mention" | "team_mention"),
            Self::Assigned => note.reason == "assign",
        }
    }
}

// Each flag is what the UnifyTerm that started the plugin draws.
#[allow(clippy::struct_excessive_bools)]
pub struct GitHub {
    pub peer: Peer,
    /// gh, or why there is none.
    pub gh: std::result::Result<Gh, String>,
    pub words: &'static Words,
    pub settings: Settings,
    /// What was read, kept in the folder and shared with the other runs (the read marks merge).
    kept: Shared<Kept>,
    /// The window's run: it syncs every `poll` and tells the window. Every other run (agents, the
    /// web page) reads when asked and tells nothing.
    watches: bool,
    /// A round has ended in this run (what is shown is not only what was kept): news is what
    /// comes after it.
    synced: AtomicBool,
    /// When this run last read, where nothing syncs: read again when older than `poll`.
    read_at: Mutex<Option<Instant>>,
    /// Asks the sync for a round now.
    wake: Mutex<Option<Sender<()>>>,
    action_within: Duration,
    /// UnifyTerm reads a message's `format` (0.24): descriptions, comments and reviews are given
    /// as the Markdown GitHub keeps.
    rich: bool,
    /// UnifyTerm draws a message as a diff (0.25): a pull request's thread ends with its changes.
    diffs: bool,
    changes: Changes,
    /// UnifyTerm draws timelines (0.26): a pull request's Actions.
    timelines: bool,
    runs: Runs,
    /// The Actions of the person's repositories as a table (UnifyTerm 0.15); none before.
    board: Option<Board>,
    /// UnifyTerm draws a line of numbers above a table (0.25).
    stats: bool,
}

impl GitHub {
    fn greeted(hello: &Hello, peer: Peer) -> Self {
        let gh = Program::from_setting(hello.settings.get("gh"), "gh", "gh")
            .map(|program| {
                Gh::new(
                    program,
                    hello.proxy.as_deref(),
                    Words::of(hello.chinese()).sign_in,
                )
            })
            .map_err(|error| format!("{error:#}"));
        let kept = Shared::new(hello.data_dir.as_ref().map(|dir| dir.join("state.json")));
        Self {
            peer,
            gh,
            words: Words::of(hello.chinese()),
            settings: Settings::read(hello),
            kept,
            watches: !hello.reads_when_asked(),
            synced: AtomicBool::new(false),
            read_at: Mutex::new(None),
            wake: Mutex::new(None),
            action_within: hello.action_within(),
            rich: hello.host_at_least(0, 24),
            diffs: hello.host_at_least(0, 25),
            changes: Changes::default(),
            timelines: hello.host_at_least(0, 26),
            runs: Runs::default(),
            board: hello.host_at_least(0, 15).then(|| {
                let count = hello.number(
                    "actions_repo_count",
                    board::REPOS_DEFAULT,
                    1,
                    board::REPOS_MOST,
                );
                Board::new(board::Repos::of(
                    hello.settings.get("actions_repos"),
                    u32::try_from(count).unwrap_or(10),
                ))
            }),
            stats: hello.host_at_least(0, 25),
        }
    }

    pub fn gh(&self) -> Result<&Gh> {
        self.gh.as_ref().map_err(|why| anyhow::anyhow!("{why}"))
    }

    /// What was read, as the newest file has it (another run's round and read marks too).
    fn kept(&self) -> Kept {
        self.kept.get()
    }

    /// Reads GitHub now when this run's last read is older than `poll`, where nothing syncs.
    fn read_if_old(&self) {
        if self.watches {
            return;
        }
        let old = guard(&self.read_at).is_none_or(|at| at.elapsed() >= self.settings.poll);
        if old {
            self.round();
        }
    }

    fn manifest_of(&self) -> Value {
        let words = self.words;
        let mut manifest = json!({
            "protocol": rpc::PROTOCOL,
            "name": "github",
            "title": words.title,
            "version": env!("CARGO_PKG_VERSION"),
            "icon": "GH",
            "accent": "magenta",
            "views": [
                {"id": INBOX, "kind": "inbox", "title": words.inbox, "filters": words.filters,
                 "place": "side", "keys": ["ctrl-alt-g"]},
                {"id": PRS, "kind": "inbox", "title": words.prs, "place": "side"}
            ],
            // UnifyTerm's inbox takes c itself (something new) in every part of the view, so the
            // comment is on C (unifyterm_plugin::keys says which keys are free; the tests ask it).
            "actions": [
                {"id": "comment", "title": words.comment, "key": "C", "on": "thread", "sends": true,
                 "confirm": words.comment_confirm, "input": "compose"},
                {"id": "approve", "title": words.approve, "key": "a", "on": "thread", "sends": true,
                 "confirm": words.approve_confirm},
                {"id": "rerun", "title": words.rerun, "key": "r", "on": "item", "sends": true,
                 "confirm": words.rerun_confirm},
                {"id": "open", "title": words.open, "key": "o", "on": "item"},
                {"id": "refresh", "title": words.refresh, "key": "R", "on": "view"}
            ],
            "tools": tools::offered(),
        });
        if self.timelines {
            self.with_timeline(&mut manifest);
        }
        if self.board.is_some() {
            self.with_board(&mut manifest);
        }
        manifest
    }

    /// UnifyTerm 0.15's: the Actions of the person's repositories as a table, its failed jobs run
    /// again on `r` (asked first), its run's page on `w`; with 0.26 `A` opens a run's timeline.
    /// The lists' item and thread actions stay on the lists.
    fn with_board(&self, manifest: &mut Value) {
        let words = self.words;
        let mut view = json!({
            "id": board::VIEW, "kind": "table", "title": words.board,
            "filters": words.board_filters, "details": true, "refresh": board::REFRESH,
            "place": "side",
            "columns": [
                {"id": "repo", "title": words.repo, "kind": "text", "grow": true},
                {"id": "workflow", "title": words.workflow, "kind": "text"},
                {"id": "branch", "title": words.branch, "kind": "text"},
                {"id": "event", "title": words.event, "kind": "text"},
                {"id": "state", "title": words.state, "kind": "tag"},
                {"id": "started", "title": words.started, "kind": "time"},
                {"id": "took", "title": words.took, "kind": "text"}
            ]
        });
        if self.stats {
            view["components"] = json!([
                {"type": "stats"},
                {"type": "table"},
                {"type": "detail"}
            ]);
        }
        if let Some(views) = manifest["views"].as_array_mut() {
            views.push(view);
        }
        if let Some(list) = manifest["actions"].as_array_mut() {
            for action in list.iter_mut() {
                if action["on"] != "view" && action.get("views").is_none() {
                    action["views"] = json!([INBOX, PRS]);
                }
                if action["id"] == "actions"
                    && let Some(views) = action["views"].as_array_mut()
                {
                    views.push(json!(board::VIEW));
                }
            }
            list.push(
                json!({"id": "rerun_run", "title": words.rerun_run, "key": "r", "on": "item",
                             "views": [board::VIEW], "sends": true,
                             "confirm": words.rerun_run_confirm}),
            );
            list.push(
                json!({"id": "run_page", "title": words.open, "key": "w", "on": "item",
                             "views": [board::VIEW]}),
            );
        }
    }

    fn board(&self) -> Result<&Board> {
        self.board
            .as_ref()
            .context("no table of runs before UnifyTerm 0.15")
    }

    /// The runs read, or why there are none to show; the first read waited for up to `within`.
    fn board_read(&self, within: Duration) -> Result<board::Read> {
        let words = self.words;
        match self.board()?.now(self.gh()?, &self.peer, within) {
            board::Seen::Read(read) if read.runs.is_empty() && read.unread.is_empty() => {
                bail!("{}", words.board_none)
            }
            board::Seen::Read(read) => Ok(read),
            board::Seen::Reading => bail!("{}", words.board_reading),
            board::Seen::Failed(why) => bail!("{}: {why}", words.runs_unread),
        }
    }

    fn board_rows(&self, params: &Value) -> Result<Value> {
        let view = rpc::text(params, "view")?;
        if view != board::VIEW {
            bail!("no table {view:?}");
        }
        let filter = board::Filter::named(params.get("filter").and_then(Value::as_str), self.words);
        let query = params
            .get("query")
            .and_then(Value::as_str)
            .map(|query| query.trim().to_lowercase())
            .filter(|query| !query.is_empty());
        let read = self.board_read(ASKED_WITHIN)?;
        let now = chrono::Utc::now().timestamp_millis();
        Ok(json!({
            "rows": board::rows(&read, filter, query.as_deref(), now, self.words),
            "counts": board::counts(&read, query.as_deref(), self.words)
        }))
    }

    fn board_row(&self, params: &Value) -> Result<Value> {
        let view = rpc::text(params, "view")?;
        if view != board::VIEW {
            bail!("no table {view:?}");
        }
        let id = rpc::text(params, "id")?;
        // One answer's time: half for the first read, the rest for the run's jobs.
        let until = Instant::now() + ASKED_WITHIN;
        let read = self.board_read(ASKED_WITHIN / 2)?;
        if let Some(repo) = id.strip_prefix("unread:")
            && let Some((_, why)) = read.unread.iter().find(|(name, _)| name == repo)
        {
            return Ok(json!({"title": repo, "fields": [], "text": why}));
        }
        let run = self
            .board()?
            .run(id)
            .with_context(|| format!("{}: {id}", self.words.no_run))?;
        let jobs = board::jobs(
            self.gh()?,
            &run,
            until.saturating_duration_since(Instant::now()),
        );
        let now = chrono::Utc::now().timestamp_millis();
        Ok(board::details(
            &run,
            jobs.as_deref().map_err(Clone::clone),
            now,
            self.words,
        ))
    }

    fn board_stats(&self, params: &Value) -> Result<Value> {
        let view = rpc::text(params, "view")?;
        if view != board::VIEW {
            bail!("no numbers for {view:?}");
        }
        Ok(board::stats(&self.board_read(ASKED_WITHIN)?, self.words))
    }

    /// UnifyTerm 0.26's: a pull request's Actions as a timeline, opened from its row by `A`; the
    /// item's and the thread's actions only on the lists (a timeline's rows are runs, jobs, steps),
    /// the page of a run, job or step on `w` there (`o` folds a timeline's row).
    fn with_timeline(&self, manifest: &mut Value) {
        let words = self.words;
        let lists = json!([INBOX, PRS]);
        if let Some(list) = manifest["actions"].as_array_mut() {
            for action in list.iter_mut().filter(|action| action["on"] != "view") {
                action["views"] = lists.clone();
            }
            list.push(
                json!({"id": "actions", "title": words.actions_open, "key": "A", "on": "item",
                             "views": lists}),
            );
            list.push(
                json!({"id": "open_run", "title": words.open, "key": "w", "on": "item",
                             "views": [actions::VIEW]}),
            );
        }
        manifest["rules"] = json!({actions::RULE: actions::rule(words)});
        if let Some(views) = manifest["views"].as_array_mut() {
            views.push(
                json!({"id": actions::VIEW, "kind": "timeline", "title": words.actions,
                              "opened": "from-item", "refresh": actions::REFRESH,
                              "components": [{"type": "timeline", "states": actions::RULE}]}),
            );
        }
    }

    /// A pull request's Actions (UnifyTerm 0.26): the timeline opened from its row.
    fn spans(&self, params: &Value) -> Result<Value> {
        let words = self.words;
        let view = rpc::text(params, "view")?;
        if view != actions::VIEW {
            bail!("no timeline {view:?}");
        }
        let item = params
            .get("item")
            .and_then(Value::as_str)
            .context(words.not_a_pr)?;
        // A pull request's (opened from the lists) or a run's (from the table of runs).
        let source =
            actions::Source::named(item).with_context(|| format!("no pull request {item:?}"))?;
        match self.runs.of(self.gh()?, &self.peer, &source) {
            actions::Now::Read(runs) if runs.is_empty() => bail!("{}", words.no_runs),
            actions::Now::Read(runs) => Ok(json!({"rows": actions::rows(&runs, words)})),
            actions::Now::Reading => bail!("{}", words.runs_reading),
            actions::Now::Failed(why) => bail!("{}: {why}", words.runs_unread),
        }
    }

    fn items(&self, params: &Value) -> Value {
        let query = params
            .get("query")
            .and_then(Value::as_str)
            .map(str::to_lowercase)
            .filter(|query| !query.trim().is_empty());
        self.read_if_old();
        let found = |texts: &[&str]| {
            query.as_ref().is_none_or(|query| {
                texts
                    .iter()
                    .any(|text| text.to_lowercase().contains(query.trim()))
            })
        };
        let kept = self.kept();
        let items: Vec<Value> = if params.get("view").and_then(Value::as_str) == Some(PRS) {
            kept.prs
                .iter()
                .filter(|pr| found(&[&pr.title, &pr.target.0]))
                .map(|pr| self.pr_item(pr))
                .collect()
        } else {
            let filter = Filter::named(params.get("filter").and_then(Value::as_str), self.words);
            kept.notes
                .iter()
                .filter(|note| filter.takes(note) && found(&[&note.title, &note.repo]))
                .map(|note| self.note_item(note))
                .collect()
        };
        json!({"items": items})
    }

    fn note_item(&self, note: &Note) -> Value {
        let words = self.words;
        let kind = match note.kind.as_str() {
            "PullRequest" => "PR",
            "CheckSuite" => "CI",
            other => other,
        };
        let mut tags = vec![json!(kind)];
        let reason = match note.reason.as_str() {
            "review_requested" => Some((words.review_asked, "yellow")),
            "mention" | "team_mention" => Some((words.mentioned, "magenta")),
            "assign" => Some((words.assigned, "cyan")),
            _ => None,
        };
        if let Some((text, color)) = reason {
            tags.push(json!({"text": text, "color": color}));
        }
        json!({
            "id": note.id,
            "title": one_line(&note.title),
            "subtitle": one_line(&note.repo),
            "time": note.updated,
            "unread": note.unread,
            "tags": tags,
        })
    }

    fn pr_item(&self, pr: &Pr) -> Value {
        let words = self.words;
        let mut tags = Vec::new();
        match pr.ci {
            Some(Ci::Passing) => tags.push(json!({"text": words.passing, "color": "green"})),
            Some(Ci::Failing) => tags.push(json!({"text": words.failing, "color": "red"})),
            Some(Ci::Pending) => tags.push(json!({"text": words.pending, "color": "yellow"})),
            None => {}
        }
        match pr.review.as_deref() {
            Some("APPROVED") => tags.push(json!({"text": words.approved_tag, "color": "green"})),
            Some("CHANGES_REQUESTED") => {
                tags.push(json!({"text": words.changes_asked, "color": "red"}));
            }
            _ => {}
        }
        if pr.draft {
            tags.push(json!(words.draft));
        }
        json!({
            "id": pr.target().id(),
            "title": format!("#{} {}", pr.target.1, one_line(&pr.title)),
            "subtitle": one_line(&pr.target.0),
            "time": pr.updated,
            "tags": tags,
        })
    }

    /// The pull request or issue an item of `view` is about.
    fn target_of(&self, view: &str, item: &str) -> Result<Target> {
        if view == PRS {
            return Target::named(item, true).with_context(|| format!("no pull request {item:?}"));
        }
        let kept = self.kept();
        let note = kept
            .notes
            .iter()
            .find(|note| note.id == item)
            .with_context(|| format!("no notification {item:?}"))?;
        note.target().context(self.words.not_shown)
    }

    /// An item's thread, read from GitHub now; a pull request's ends with its changes (UnifyTerm
    /// 0.25). Opening an unread notification marks it read.
    fn thread(&self, params: &Value) -> Result<Value> {
        let id = rpc::text(params, "id")?;
        let view = params.get("view").and_then(Value::as_str).unwrap_or(INBOX);
        let note = (view == INBOX)
            .then(|| self.kept().notes.iter().find(|note| note.id == id).cloned())
            .flatten();
        if view == INBOX && note.is_none() {
            bail!("no notification {id:?}");
        }
        // Read only once it is shown: a read that fails leaves it unread, here and on GitHub.
        let read = |note: &Option<Note>| {
            if let Some(note) = note.as_ref().filter(|note| note.unread) {
                self.marked_read(note);
            }
        };
        let target = match &note {
            Some(note) => note.target(),
            None => Target::named(id, true),
        };
        let Some(target) = target else {
            // A release, a discussion, a check suite: its title, and where to read it.
            read(&note);
            let note = note.context("no item")?;
            return Ok(json!({
                "id": id,
                "title": note.title,
                "people": [],
                "messages": [{"id": "note", "author": note.repo, "time": note.updated,
                              "text": format!("{}\n{}\n\n{}", note.title, note.page(), self.words.not_shown)}],
            }));
        };
        let gh = self.gh()?;
        let data = gh.view(&target, ASKED_WITHIN)?;
        read(&note);
        // A pull request's changes (UnifyTerm 0.25): as read before, or told when they are in.
        let changes = (self.diffs && target.pr).then(|| {
            let head = data
                .get("headRefOid")
                .and_then(Value::as_str)
                .unwrap_or_default();
            self.changes.of(gh, &self.peer, &target, head, view, id)
        });
        let login = self.kept().login.clone();
        Ok(show::thread(
            id,
            &data,
            &target,
            login.as_deref(),
            self.words,
            self.rich,
            changes.as_ref(),
        ))
    }

    /// Marks `note` read here at once, and on GitHub in the background.
    fn marked_read(&self, note: &Note) {
        // On the newest file: the other run's marks stay.
        let marked = self.kept.change(|kept| {
            if let Some(kept_note) = kept.notes.iter_mut().find(|kept| kept.id == note.id) {
                kept_note.unread = false;
            }
            kept.read_here.insert(note.id.clone(), note.updated);
            kept.clone()
        });
        match marked {
            Ok(kept) => self.badge(&kept),
            Err(error) => eprintln!("github: keeping {} read: {error:#}", note.id),
        }
        if self.watches {
            self.peer
                .changed(INBOX, Some(std::slice::from_ref(&note.id)));
        }
        if !self.settings.mark_read {
            return;
        }
        if let Ok(gh) = self.gh() {
            let gh = gh.clone();
            let id = note.id.clone();
            std::thread::spawn(move || {
                if let Err(error) = gh.mark_read(&id, SYNC_WITHIN) {
                    eprintln!("github: marking {id} read: {error:#}");
                }
            });
        }
    }

    /// Tells the count of unread notifications (with what is kept held, so counts go in order).
    fn badge(&self, kept: &Kept) {
        if !self.watches {
            return;
        }
        let count = kept.notes.iter().filter(|note| note.unread).count();
        self.peer.notify(
            "badge",
            &json!({"view": INBOX, "count": u32::try_from(count).unwrap_or(u32::MAX)}),
        );
    }

    /// An action on the table of runs: a run's timeline, its failed jobs run again, its page.
    fn board_action(&self, action: &str, params: &Value) -> Result<Value> {
        let words = self.words;
        match action {
            "actions" if self.timelines => {
                let item = rpc::text(params, "item")?;
                let run = self
                    .board()?
                    .run(item)
                    .with_context(|| format!("{}: {item}", words.no_run))?;
                Ok(
                    json!({"open": {"view": actions::VIEW, "item": actions::run_id(&run.repo, run.id)}}),
                )
            }
            "rerun_run" => {
                let item = rpc::text(params, "item")?;
                let run = self
                    .board()?
                    .run(item)
                    .with_context(|| format!("{}: {item}", words.no_run))?;
                if !matches!(
                    run.state(),
                    actions::State::Failure | actions::State::Cancelled
                ) {
                    return Ok(json!({"note": words.nothing_failed}));
                }
                self.gh()?.text(
                    &[
                        "run",
                        "rerun",
                        &run.id.to_string(),
                        "--failed",
                        "-R",
                        &run.repo,
                    ],
                    None,
                    self.action_within,
                )?;
                self.board()?.forget();
                self.peer.changed(board::VIEW, None);
                Ok(json!({"note": words.rerun_run_started}))
            }
            "run_page" => {
                let item = rpc::text(params, "item")?;
                let run = self
                    .board()?
                    .run(item)
                    .with_context(|| format!("{}: {item}", words.no_run))?;
                self.peer.open(&run.html_url, ASKED_WITHIN)?;
                Ok(json!({"note": words.opened}))
            }
            other => bail!("no action {other:?}"),
        }
    }

    fn action(&self, params: &Value) -> Result<Value> {
        let view = params.get("view").and_then(Value::as_str).unwrap_or(INBOX);
        let words = self.words;
        let action = rpc::text(params, "action")?;
        if view == board::VIEW && action != "refresh" {
            return self.board_action(action, params);
        }
        match action {
            "refresh" => {
                if self.watches {
                    self.wake();
                } else {
                    self.round();
                }
                if self.timelines {
                    self.runs.forget();
                    self.peer.changed(actions::VIEW, None);
                }
                if let Some(board) = &self.board {
                    board.forget();
                    self.peer.changed(board::VIEW, None);
                }
                Ok(json!({"note": words.refreshing}))
            }
            "open" => {
                let item = rpc::text(params, "item")?;
                let page = if view == PRS {
                    Target::named(item, true)
                        .with_context(|| format!("no pull request {item:?}"))?
                        .page()
                } else {
                    self.kept()
                        .notes
                        .iter()
                        .find(|note| note.id == item)
                        .with_context(|| format!("no notification {item:?}"))?
                        .page()
                };
                self.peer.open(&page, ASKED_WITHIN)?;
                Ok(json!({"note": words.opened}))
            }
            "comment" => {
                let target = self.target_of(view, rpc::text(params, "item")?)?;
                let body = params
                    .pointer("/compose/body")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                if body.trim().is_empty() {
                    bail!("nothing to post");
                }
                self.gh()?.comment(&target, body, self.action_within)?;
                self.peer
                    .changed(view, Some(&[rpc::text(params, "item")?.to_owned()]));
                Ok(json!({"note": words.commented}))
            }
            "approve" => {
                let target = self.target_of(view, rpc::text(params, "item")?)?;
                if !target.pr {
                    bail!("{}", words.not_a_pr);
                }
                self.gh()?.approve(&target, self.action_within)?;
                self.peer
                    .changed(view, Some(&[rpc::text(params, "item")?.to_owned()]));
                self.wake();
                Ok(json!({"note": words.approved}))
            }
            "rerun" => {
                let target = self.target_of(view, rpc::text(params, "item")?)?;
                if !target.pr {
                    bail!("{}", words.not_a_pr);
                }
                let count = self.gh()?.rerun_failed(&target, self.action_within)?;
                self.wake();
                let note = if count == 0 {
                    words.rerun_none.to_owned()
                } else {
                    format!("{} ({count})", words.rerun_started)
                };
                Ok(json!({"note": note}))
            }
            "actions" if self.timelines => {
                let target = self.target_of(view, rpc::text(params, "item")?)?;
                if !target.pr {
                    bail!("{}", words.not_a_pr);
                }
                Ok(json!({"open": {"view": actions::VIEW, "item": target.id()}}))
            }
            "open_run" if self.timelines => {
                let item = rpc::text(params, "item")?;
                let page = self
                    .runs
                    .page(item)
                    .with_context(|| format!("no run {item:?}"))?;
                self.peer.open(&page, ASKED_WITHIN)?;
                Ok(json!({"note": words.opened}))
            }
            other => bail!("no action {other:?}"),
        }
    }

    /// The sync woken for a round now; where nothing syncs, what was read is made old (read again
    /// when next asked for).
    fn wake(&self) {
        if !self.watches {
            *guard(&self.read_at) = None;
            return;
        }
        if let Some(wake) = guard(&self.wake).as_ref() {
            let _ = wake.send(());
        }
    }

    /// Reads GitHub every `poll`, or when woken, until the process ends.
    fn sync(&self, woken: &Receiver<()>) {
        if self.kept().notes.is_empty() {
            self.peer.status(self.words.reading, "waiting");
        }
        loop {
            self.round();
            match woken.recv_timeout(self.settings.poll) {
                Ok(()) | Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
            while woken.try_recv().is_ok() {}
        }
    }

    /// One round: the notifications and the pull requests, each kept when read.
    fn round(&self) {
        let gh = match self.gh() {
            Ok(gh) => gh.clone(),
            Err(error) => {
                if self.watches {
                    self.peer.status(&format!("{error:#}"), "wrong");
                }
                return;
            }
        };
        // Both at once: each takes seconds.
        let reading = {
            let gh = gh.clone();
            std::thread::spawn(move || gh.my_prs(SYNC_WITHIN))
        };
        let notes = gh.notifications(
            self.settings.participating,
            self.settings.notes,
            SYNC_WITHIN,
        );
        let prs = reading
            .join()
            .unwrap_or_else(|_| Err(anyhow::anyhow!("reading the pull requests stopped")));
        let mut failed: Option<anyhow::Error> = None;
        let mut new: Vec<Note> = Vec::new();
        let synced = self.synced.load(Ordering::Relaxed);
        let read_notes = notes.is_ok();
        // On the newest file: the read marks another run made meanwhile are kept.
        let kept = self.kept.change(|kept| {
            match notes {
                Ok(mut notes) => {
                    kept.keep_read_here(&mut notes);
                    if synced {
                        let before: HashSet<(&str, i64)> = kept
                            .notes
                            .iter()
                            .filter(|note| note.unread)
                            .map(|note| (note.id.as_str(), note.updated))
                            .collect();
                        new = notes
                            .iter()
                            .filter(|note| {
                                note.unread && !before.contains(&(note.id.as_str(), note.updated))
                            })
                            .take(NOTIFY_MOST)
                            .cloned()
                            .collect();
                    }
                    kept.notes = notes;
                }
                Err(error) => failed = Some(error),
            }
            match prs {
                Ok((login, prs)) => {
                    kept.prs = prs;
                    if login.is_some() {
                        kept.login = login;
                    }
                }
                Err(error) => {
                    failed.get_or_insert(error);
                }
            }
            kept.clone()
        });
        // News is what comes after the first notifications read in this run: a round that read
        // none leaves what came before the window opened as it is.
        if read_notes {
            self.synced.store(true, Ordering::Relaxed);
        }
        *guard(&self.read_at) = Some(Instant::now());
        match kept {
            Ok(kept) => self.badge(&kept),
            Err(error) => eprintln!("github: keeping what was read: {error:#}"),
        }
        if !self.watches {
            return;
        }
        self.peer.changed(INBOX, None);
        self.peer.changed(PRS, None);
        for note in new {
            self.peer.notify(
                "notify",
                &json!({"view": INBOX, "item": note.id, "title": one_line(&note.title),
                        "body": one_line(&note.repo)}),
            );
        }
        match failed {
            Some(error) if error.downcast_ref::<SignedOut>().is_some() => {
                self.peer.status(self.words.sign_in, "wrong");
            }
            Some(error) => self.peer.status(&format!("{error:#}"), "wrong"),
            None => {
                let now = chrono::Local::now().format("%H:%M");
                self.peer
                    .status(&format!("{} {now}", self.words.synced), "fine");
            }
        }
    }
}

impl rpc::Plugin for GitHub {
    fn manifest(&self) -> Value {
        self.manifest_of()
    }

    fn answer(&self, method: &str, params: &Value) -> std::result::Result<Value, Refusal> {
        match method {
            "items/list" => Ok(self.items(params)),
            "thread/get" => Ok(self.thread(params)?),
            "action/run" => Ok(self.action(params)?),
            "tool/call" => Ok(tools::call(self, params)),
            "spans/list" if self.timelines => Ok(self.spans(params)?),
            "rows/list" if self.board.is_some() => Ok(self.board_rows(params)?),
            "row/get" if self.board.is_some() => Ok(self.board_row(params)?),
            "stats/get" if self.board.is_some() && self.stats => Ok(self.board_stats(params)?),
            "file/get" => Err(Refusal::new(rpc::FAILED, "this version shows no files")),
            other => Err(Refusal::no_method(other)),
        }
    }

    /// For the web page: the lists read when asked (again when older than `poll`), nothing told,
    /// the read marks kept on the newest file.
    fn knows_web(&self) -> bool {
        true
    }

    fn start(self: Arc<Self>) {
        let (wake, woken) = std::sync::mpsc::channel();
        *guard(&self.wake) = Some(wake);
        {
            let kept = self.kept();
            if !kept.notes.is_empty() {
                self.badge(&kept);
            }
        }
        std::thread::spawn(move || self.sync(&woken));
    }
}

fn guard<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn main() {
    rpc::serve("github", GitHub::greeted);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_have_defaults_and_bounds() {
        let read = |settings: Value| Settings::read(&Hello::read(&json!({"settings": settings})));
        assert_eq!(
            read(json!({})),
            Settings {
                poll: Duration::from_secs(60),
                participating: false,
                mark_read: true,
                notes: 50
            }
        );
        let odd = read(json!({"poll_seconds": 0, "notifications": 500, "mark_read": "no"}));
        assert_eq!(
            (odd.poll.as_secs(), odd.notes, odd.mark_read),
            (1, 50, true)
        );
    }

    #[test]
    fn the_filters_take_the_notifications_they_name() {
        let words = Words::of(true);
        let note = |reason: &str, unread: bool| Note {
            id: "1".into(),
            unread,
            reason: reason.into(),
            updated: 0,
            title: String::new(),
            kind: "PullRequest".into(),
            repo: "o/r".into(),
            api_url: None,
        };
        assert_eq!(Filter::named(Some("等我审"), words), Filter::Review);
        assert_eq!(
            Filter::named(Some("Review"), words),
            Filter::All,
            "not this language's"
        );
        assert_eq!(Filter::named(None, words), Filter::All);
        assert!(Filter::Review.takes(&note("review_requested", false)));
        assert!(!Filter::Review.takes(&note("mention", true)));
        assert!(Filter::Mentioned.takes(&note("team_mention", false)));
        assert!(Filter::Assigned.takes(&note("assign", false)));
        assert!(Filter::Unread.takes(&note("subscribed", true)));
        assert!(!Filter::Unread.takes(&note("subscribed", false)));
    }

    #[test]
    fn a_read_here_stands_until_github_agrees_or_news_comes() {
        let note = |id: &str, updated: i64, unread: bool| Note {
            id: id.into(),
            unread,
            reason: "mention".into(),
            updated,
            title: String::new(),
            kind: "Issue".into(),
            repo: "o/r".into(),
            api_url: None,
        };
        let mut kept = Kept::default();
        kept.read_here.insert("1".into(), 10);
        kept.read_here.insert("2".into(), 10);
        kept.read_here.insert("3".into(), 10);
        let mut notes = vec![
            note("1", 10, true),
            note("2", 11, true),
            note("3", 10, false),
        ];
        kept.keep_read_here(&mut notes);
        assert!(!notes[0].unread, "nothing new: read here");
        assert!(notes[1].unread, "something new: unread");
        assert!(!notes[2].unread);
        let left: Vec<&str> = kept.read_here.keys().map(String::as_str).collect();
        assert_eq!(
            left,
            ["1"],
            "GitHub agreed on 3, news overtook 2, 4 is gone"
        );
    }
}
