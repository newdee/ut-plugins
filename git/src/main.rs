//! UnifyTerm's Git plugin: the Git repositories under the person's folders as a table, those with
//! work left in them first (files changed, commits not pushed, a stash, a merge or rebase half
//! done), each one's details beside it, its other branches under it, and its changes as a diff. It
//! needs UnifyTerm 0.15 (tables); with UnifyTerm 0.25 the branches are rows under their repository,
//! under a line of numbers, and the changes are drawn as a diff.
//!
//! It does all its work through the git command. The repositories are found again every few
//! minutes and read every half minute in the background, several at once; git is asked to take no
//! lock another git (an editor's, an agent's) may want, and never to ask for a password.

mod repo;
mod words;

use std::collections::HashMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{Result, bail};
use serde_json::{Value, json};
use ut_plugin_kit::command::Program;
use ut_plugin_kit::rpc::{self, ASKED_WITHIN, Hello, Peer, Refusal};
use ut_plugin_kit::text::one_line;

use crate::repo::{Branch, Doing, Found, Git, Repo, Status};
use crate::words::Words;

pub const REPOS: &str = "repos";
pub const CHANGES: &str = "changes";
/// How often the repositories are read, unless the settings say.
const REFRESH_DEFAULT: u64 = 30;
/// How often the folders are looked through for repositories.
const FIND_EVERY: Duration = Duration::from_secs(300);
const DEPTH_DEFAULT: u64 = 3;
/// How long a round may take.
const ROUND_WITHIN: Duration = Duration::from_secs(60);
/// The most of a diff given (cut at a file's start before it).
const DIFF_MOST: usize = 512 * 1024;
/// The most lines of `git status --short` given.
const STATUS_LINES_MOST: usize = 200;
/// The most commits listed in a row's details.
const COMMITS_MOST: &str = "20";
const RECENT_COMMITS: &str = "5";
/// The rest after a round, at least, in rounds' lengths: git runs a fifth of the time at most.
const PAUSE_PER_ROUND: u32 = 4;
/// How many repositories are fetched at once.
const FETCH_AT_ONCE: usize = 4;

/// What was found and read.
#[derive(Debug, Default)]
struct Kept {
    found: Vec<Found>,
    found_at: Option<Instant>,
    repos: Vec<Repo>,
    /// When the repositories were last read (a failure too).
    read_at: Option<Instant>,
    /// Why nothing could be read (no git).
    failed: Option<String>,
    /// When each repository's reading kept began (a round's start, or a fetch's read): the
    /// oldest read first, and never a reading over one begun later.
    read_in: HashMap<PathBuf, Instant>,
    /// Repositories found but never read (the rounds' time ran out before them).
    unread: usize,
}

impl Kept {
    /// Takes what a round begun at `began` read of `found` (in its order): each one read, unless
    /// one begun later (a fetch's) is kept; one not read keeps what was read before. Whether
    /// what is kept changed.
    fn take_round(
        &mut self,
        found: &[Found],
        mut fresh: HashMap<PathBuf, Repo>,
        began: Instant,
    ) -> bool {
        let mut unread = 0;
        let mut repos = Vec::new();
        for one in found {
            let later = self.read_in.get(&one.path).is_some_and(|at| *at > began);
            let repo = match fresh.remove(&one.path) {
                Some(repo) if !later => {
                    self.read_in.insert(one.path.clone(), began);
                    Some(repo)
                }
                _ => self
                    .repos
                    .iter()
                    .find(|repo| repo.path == one.path)
                    .cloned(),
            };
            unread += usize::from(repo.is_none());
            repos.extend(repo);
        }
        self.read_in
            .retain(|path, _| found.iter().any(|one| &one.path == path));
        let changed = self.repos != repos || self.failed.is_some() || self.unread != unread;
        self.repos = repos;
        self.unread = unread;
        self.failed = None;
        self.read_at = Some(Instant::now());
        changed
    }

    /// Takes `repo` read again after a fetch, the read begun at `began` (one no longer kept is
    /// not taken).
    fn take_fetched(&mut self, repo: Repo, began: Instant) {
        if let Some(slot) = self.repos.iter_mut().find(|kept| kept.path == repo.path) {
            self.read_in.insert(repo.path.clone(), began);
            *slot = repo;
        }
    }

    /// "Reading the repositories… (read/all)" while some found were never read.
    fn reading(&self, words: &Words) -> Option<String> {
        (self.unread > 0).then(|| {
            format!(
                "{} ({}/{})",
                words.reading,
                self.repos.len(),
                self.repos.len() + self.unread
            )
        })
    }
}

struct Plugin {
    peer: Peer,
    words: &'static Words,
    git: std::result::Result<Git, String>,
    roots: Vec<PathBuf>,
    depth: usize,
    refresh: Duration,
    kept: Mutex<Kept>,
    /// Told when a round has read the repositories.
    read: Condvar,
    /// One round at a time.
    reading: Mutex<()>,
    /// The rounds run (a window's run): what is kept is kept fresh by them.
    watching: AtomicBool,
    wake: Mutex<Option<Sender<()>>>,
    action_within: Duration,
    hello: Hello,
}

impl Plugin {
    fn greeted(hello: &Hello, peer: Peer) -> Self {
        let git = Program::from_setting(hello.settings.get("git"), "git", "git")
            .map(|program| Git { program })
            .map_err(|error| format!("{error:#}"));
        Self {
            peer,
            words: Words::of(hello.chinese()),
            git,
            roots: roots_of(hello.settings.get("roots")),
            depth: usize::try_from(hello.number("depth", DEPTH_DEFAULT, 0, 8)).unwrap_or(3),
            refresh: Duration::from_secs(hello.number(
                "refresh_seconds",
                REFRESH_DEFAULT,
                10,
                3600,
            )),
            kept: Mutex::new(Kept::default()),
            read: Condvar::new(),
            reading: Mutex::new(()),
            watching: AtomicBool::new(false),
            wake: Mutex::new(None),
            action_within: hello.action_within(),
            hello: hello.clone(),
        }
    }

    /// UnifyTerm draws a tree, a line of numbers and a diff (0.25): the branches are rows under
    /// their repository, and the changes are given as a diff.
    fn grouped(&self) -> bool {
        self.hello.host_at_least(0, 25)
    }

    fn kept(&self) -> MutexGuard<'_, Kept> {
        self.kept.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn git(&self) -> Result<&Git> {
        self.git.as_ref().map_err(|why| anyhow::anyhow!("{why}"))
    }

    fn manifest_of(&self) -> Value {
        let words = self.words;
        let mut repos = json!({
            "id": REPOS, "kind": "table", "title": words.repos, "filters": words.filters,
            "details": true, "place": "side",
            "columns": [
                {"id": "name", "title": words.name, "kind": "text", "grow": true},
                {"id": "branch", "title": words.branch, "kind": "text"},
                {"id": "state", "title": words.state, "kind": "tag"},
                {"id": "files", "title": words.files, "kind": "number"},
                {"id": "ahead", "title": words.ahead, "kind": "number"},
                {"id": "behind", "title": words.behind, "kind": "number"},
                {"id": "stash", "title": words.stash, "kind": "number"},
                {"id": "last", "title": words.last, "kind": "time"}
            ]
        });
        if self.hello.host_at_least(0, 22) {
            // Agents read the rows (names, branches, counts), never the changes.
            repos["agents"] = json!("read");
        }
        if self.grouped() {
            repos["components"] = json!([
                {"type": "stats"},
                {"type": "table", "tree": true},
                {"type": "detail"}
            ]);
        }
        json!({
            "protocol": rpc::PROTOCOL,
            "name": "git",
            "title": words.title,
            "version": env!("CARGO_PKG_VERSION"),
            "icon": "G",
            "accent": "red",
            "views": [
                repos,
                {"id": CHANGES, "kind": "inbox", "title": words.changes}
            ],
            "actions": [
                {"id": "changes", "title": words.open_changes, "key": "d", "on": "item", "views": [REPOS]},
                {"id": "web", "title": words.web, "key": "w", "on": "item", "views": [REPOS, CHANGES]},
                {"id": "fetch", "title": words.fetch, "key": "u", "on": "item", "views": [REPOS],
                 "many": true},
                {"id": "refresh", "title": words.refresh, "key": "R", "on": "view", "views": [REPOS, CHANGES]}
            ]
        })
    }

    /// Finds the repositories (again, when `find_again` or when it is time) and reads them, the
    /// oldest read first, all within `within`; those the time ran out on keep what was read
    /// before. Whether what is kept changed (git becoming unable to run too).
    fn round(&self, within: Duration, find_again: bool) -> bool {
        let _one = self.reading.lock().unwrap_or_else(PoisonError::into_inner);
        let until = Instant::now() + within;
        let left = || until.saturating_duration_since(Instant::now());
        // git that cannot be run is said once, not as each repository unreadable.
        let git = match self.git().and_then(|git| git.runs(left()).map(|()| git)) {
            Ok(git) => git,
            Err(error) => {
                let why = format!("{error:#}");
                let mut kept = self.kept();
                let changed = kept.failed.as_ref() != Some(&why);
                kept.failed = Some(why);
                kept.read_at = Some(Instant::now());
                drop(kept);
                self.read.notify_all();
                return changed;
            }
        };
        let known = {
            let kept = self.kept();
            let due = kept.found_at.is_none_or(|at| at.elapsed() >= FIND_EVERY);
            (!find_again && !due).then(|| kept.found.clone())
        };
        let refound = known.is_none();
        let found = known.unwrap_or_else(|| repo::find(&self.roots, self.depth));
        let order = oldest_first(&found, &self.kept().read_in);
        let began = Instant::now();
        let read = git.read_all(&order, left());
        let fresh: HashMap<PathBuf, Repo> = order
            .iter()
            .zip(read)
            .filter_map(|(one, repo)| Some((one.path.clone(), repo?)))
            .collect();
        let mut kept = self.kept();
        let changed = kept.take_round(&found, fresh, began);
        if refound {
            kept.found = found;
            kept.found_at = Some(Instant::now());
        }
        drop(kept);
        self.read.notify_all();
        changed
    }

    /// Tells both views to read again: the window's (a run that reads when asked tells nothing).
    fn tell(&self) {
        if !self.watching.load(Ordering::Relaxed) {
            return;
        }
        self.peer.changed(REPOS, None);
        self.peer.changed(CHANGES, None);
    }

    /// What is kept is fresh enough to answer from, within `within`: in a window's run, the
    /// rounds keep it (the first is waited for); in a run for tools, it is read now when old.
    fn fresh(&self, within: Duration) -> Result<()> {
        if self.watching.load(Ordering::Relaxed) {
            let kept = self.kept();
            let (kept, _) = self
                .read
                .wait_timeout_while(kept, within, |kept| kept.read_at.is_none())
                .unwrap_or_else(PoisonError::into_inner);
            if kept.read_at.is_none() {
                bail!("{}", self.words.reading);
            }
            return Ok(());
        }
        let stale = {
            let kept = self.kept();
            kept.unread > 0 || kept.read_at.is_none_or(|at| at.elapsed() >= self.refresh)
        };
        if stale {
            self.round(within, false);
        }
        // (A failure is kept, and said by `known`.)
        Ok(())
    }

    /// What is kept, after [`Self::fresh`]; refused when nothing could be read or nothing is found.
    fn known(&self) -> Result<MutexGuard<'_, Kept>> {
        self.fresh(ASKED_WITHIN)?;
        let kept = self.kept();
        if let Some(failed) = &kept.failed {
            bail!("{failed}");
        }
        if let Some(reading) = kept.reading(self.words) {
            bail!("{reading}");
        }
        if kept.repos.is_empty() {
            let roots: Vec<String> = self
                .roots
                .iter()
                .map(|root| root.to_string_lossy().into_owned())
                .collect();
            bail!("{}: {}", self.words.none_found, roots.join(", "));
        }
        Ok(kept)
    }

    fn rows(&self, params: &Value) -> Result<Value> {
        let view = rpc::text(params, "view")?;
        if view != REPOS {
            bail!("no table {view:?}");
        }
        let words = self.words;
        let filter = params.get("filter").and_then(Value::as_str);
        let query = params
            .get("query")
            .and_then(Value::as_str)
            .map(|query| query.trim().to_lowercase())
            .filter(|query| !query.is_empty());
        let wanted = Wanted::of(filter, words);
        let kept = self.known()?;
        let mut rows = Vec::new();
        for repo in &kept.repos {
            let Some(branches) = self.shown(repo, wanted, query.as_deref()) else {
                continue;
            };
            rows.push(self.repo_row(repo));
            for branch in branches {
                rows.push(self.branch_row(repo, branch));
            }
        }
        // How many repositories each filter keeps of those the query finds (UnifyTerm 0.32 shows
        // them beside the filters); the branch rows under them are not counted.
        let counts: serde_json::Map<String, Value> = words
            .filters
            .iter()
            .map(|name| {
                let wanted = Wanted::of(Some(name), words);
                let shown = kept
                    .repos
                    .iter()
                    .filter(|repo| self.shown(repo, wanted, query.as_deref()).is_some())
                    .count();
                ((*name).to_owned(), json!(shown))
            })
            .collect();
        Ok(json!({ "rows": rows, "counts": counts }))
    }

    /// Whether `repo` is shown with `wanted` and `query` (lowercased), and the branch rows under
    /// it: those the filter keeps (when grouped); with a query that finds a branch's name but not
    /// the repository's, those it finds.
    fn shown<'r>(
        &self,
        repo: &'r Repo,
        wanted: Wanted,
        query: Option<&str>,
    ) -> Option<Vec<&'r Branch>> {
        if !wanted.keeps(repo) {
            return None;
        }
        let branches: Vec<&Branch> = match (self.grouped(), repo.status()) {
            (true, Some(status)) => status
                .branches
                .iter()
                .filter(|branch| wanted.keeps_branch(branch))
                .collect(),
            _ => Vec::new(),
        };
        let Some(query) = query else {
            return Some(branches);
        };
        let found = repo.name.to_lowercase().contains(query)
            || repo
                .status()
                .and_then(|status| status.branch.as_deref())
                .is_some_and(|branch| branch.to_lowercase().contains(query));
        if found {
            return Some(branches);
        }
        // A branch's name found: the branch, under its repository.
        let found: Vec<&Branch> = branches
            .into_iter()
            .filter(|branch| branch.name.to_lowercase().contains(query))
            .collect();
        (!found.is_empty()).then_some(found)
    }

    fn repo_row(&self, repo: &Repo) -> Value {
        let words = self.words;
        let (state, color, tone) = repo_state(repo, words);
        let mut row = json!({
            "id": repo.id(),
            "cells": {"name": repo.name, "state": tag(&state, color)}
        });
        if let Some(status) = repo.status() {
            let cells = &mut row["cells"];
            cells["branch"] = json!(branch_shown(status, words));
            cells["files"] = count(status.files);
            // None with no upstream (or one gone): git counts nothing then.
            cells["ahead"] = count(status.ahead);
            cells["behind"] = count(status.behind);
            cells["stash"] = count(status.stashes);
            if let Some(last) = status.last {
                cells["last"] = json!(last);
            }
        }
        if let Some(tone) = tone {
            row["tone"] = json!(tone);
        }
        row
    }

    fn branch_row(&self, repo: &Repo, branch: &Branch) -> Value {
        let words = self.words;
        let (state, color, tone) = branch_state(branch, words);
        let mut row = json!({
            "id": branch_id(repo, &branch.name),
            "parent": repo.id(),
            "cells": {
                "name": branch.name,
                "branch": branch.upstream.as_deref().unwrap_or_default(),
                "state": tag(state, color)
            }
        });
        row["cells"]["ahead"] = count(branch.ahead);
        row["cells"]["behind"] = count(branch.behind);
        if let Some(last) = branch.last {
            row["cells"]["last"] = json!(last);
        }
        if let Some(tone) = tone {
            row["tone"] = json!(tone);
        }
        row
    }

    /// `stats/get` (0.25): the repositories', whatever the filter.
    fn stats(&self, params: &Value) -> Result<Value> {
        let view = rpc::text(params, "view")?;
        if !self.grouped() || view != REPOS {
            bail!("no numbers for {view:?}");
        }
        let words = self.words;
        let kept = self.known()?;
        let statuses: Vec<&Status> = kept.repos.iter().filter_map(Repo::status).collect();
        let changed = statuses.iter().filter(|status| status.files > 0).count();
        let unpushed = statuses.iter().filter(|status| status.unpushed()).count();
        let behind = statuses.iter().filter(|status| status.behind_any()).count();
        let stashes: u32 = statuses.iter().map(|status| status.stashes).sum();
        let toned = |label: &str, value: usize, tone: &str| {
            let mut stat = json!({"label": label, "value": value, "kind": "number"});
            if value > 0 {
                stat["tone"] = json!(tone);
            }
            stat
        };
        Ok(json!({"stats": [
            {"label": words.repos_count, "value": kept.repos.len(), "kind": "number"},
            toned(words.changed_count, changed, "yellow"),
            toned(words.unpushed_count, unpushed, "blue"),
            toned(words.behind_count, behind, "cyan"),
            toned(words.stash_count, usize::try_from(stashes).unwrap_or(usize::MAX), "magenta")
        ]}))
    }

    /// The repository a row (or an item) names, and the branch when it is a branch's row.
    fn named(&self, id: &str) -> Result<(Repo, Option<Branch>)> {
        // Asked before the first round is in (a row's details, an action): it is waited for, half
        // the answer's time at most (the rest is the row's or the thread's own git's).
        self.fresh(ASKED_WITHIN / 2)?;
        let kept = self.kept();
        for repo in &kept.repos {
            if repo.id() == id {
                return Ok((repo.clone(), None));
            }
            if let Some(status) = repo.status()
                && let Some(branch) = status
                    .branches
                    .iter()
                    .find(|branch| branch_id(repo, &branch.name) == id)
            {
                return Ok((repo.clone(), Some(branch.clone())));
            }
        }
        if let Some(reading) = kept.reading(self.words) {
            bail!("{reading}");
        }
        bail!("{}: {id}", self.words.no_repo)
    }

    /// `row/get`: a repository's state and its files, or a branch's commits not pushed.
    fn row(&self, params: &Value) -> Result<Value> {
        let view = rpc::text(params, "view")?;
        if view != REPOS {
            bail!("no table {view:?}");
        }
        // The first round and every git asked for the details within one wait, as UnifyTerm
        // waits once.
        let until = Instant::now() + ASKED_WITHIN;
        let left = || until.saturating_duration_since(Instant::now());
        let (repo, branch) = self.named(rpc::text(params, "id")?)?;
        let git = self.git()?;
        let words = self.words;
        let mut fields = vec![field(words.path, &repo.id())];
        let mut text = String::new();
        let Some(status) = repo.status() else {
            let why = repo.read.as_ref().err().cloned().unwrap_or_default();
            return Ok(json!({"title": repo.name, "fields": fields, "text": why}));
        };
        if let Some(branch) = branch {
            fields.push(field(words.branch, &branch.name));
            fields.push(field(
                words.upstream,
                &upstream_shown(
                    branch.upstream.as_deref(),
                    branch.ahead,
                    branch.behind,
                    branch.gone,
                    words,
                ),
            ));
            fields.push(field(words.last_commit, &one_line(&branch.subject)));
            let (heading, args) = match (&branch.upstream, branch.ahead, branch.gone) {
                (Some(upstream), ahead, false) if ahead > 0 => (
                    words.unpushed_commits,
                    vec![
                        "log".to_owned(),
                        "--oneline".into(),
                        "--no-decorate".into(),
                        format!("-{COMMITS_MOST}"),
                        "--end-of-options".into(),
                        format!("{upstream}..refs/heads/{}", branch.name),
                    ],
                ),
                _ => (
                    words.recent_commits,
                    vec![
                        "log".to_owned(),
                        "--oneline".into(),
                        "--no-decorate".into(),
                        format!("-{RECENT_COMMITS}"),
                        "--end-of-options".into(),
                        format!("refs/heads/{}", branch.name),
                    ],
                ),
            };
            let args: Vec<&str> = args.iter().map(String::as_str).collect();
            let commits = git.run(&repo.path, &args, left())?;
            let _ = write!(text, "{heading}\n{}", commits.trim_end());
            let title = format!("{} · {}", repo.name, branch.name);
            return Ok(json!({"title": title, "fields": fields, "text": text}));
        }
        fields.push(field(words.branch, &branch_shown(status, words)));
        fields.push(field(
            words.upstream,
            &upstream_shown(
                status.upstream.as_deref(),
                status.ahead,
                status.behind,
                status.gone,
                words,
            ),
        ));
        if !status.subject.is_empty() {
            fields.push(field(words.last_commit, &one_line(&status.subject)));
        }
        fields.push(field(words.staged, &status.staged.to_string()));
        fields.push(field(words.unstaged, &status.unstaged.to_string()));
        fields.push(field(words.untracked, &status.untracked.to_string()));
        if status.conflicted > 0 {
            fields.push(field(words.conflicts, &status.conflicted.to_string()));
        }
        fields.push(field(words.stash_count, &status.stashes.to_string()));
        if let Some(doing) = status.doing {
            fields.push(field(words.in_progress, doing_word(doing, words)));
        }
        text.push_str(&short_status(git, &repo.path, left())?);
        if !status.unborn {
            let commits = git.run(
                &repo.path,
                &[
                    "log",
                    "--oneline",
                    "--no-decorate",
                    &format!("-{RECENT_COMMITS}"),
                ],
                left(),
            )?;
            let _ = write!(text, "\n\n{}\n{}", words.recent_commits, commits.trim_end());
        }
        Ok(json!({"title": repo.name, "fields": fields, "text": text}))
    }

    /// `items/list` of the changes: the repositories with files changed.
    fn items(&self, params: &Value) -> Result<Value> {
        let view = rpc::text(params, "view")?;
        if view != CHANGES {
            bail!("no list {view:?}");
        }
        let query = params
            .get("query")
            .and_then(Value::as_str)
            .map(|query| query.trim().to_lowercase())
            .filter(|query| !query.is_empty());
        let words = self.words;
        let kept = self.known()?;
        let items: Vec<Value> = kept
            .repos
            .iter()
            .filter(|repo| repo.status().is_some_and(|status| status.files > 0))
            .filter(|repo| {
                query
                    .as_ref()
                    .is_none_or(|query| repo.name.to_lowercase().contains(query))
            })
            .filter_map(|repo| {
                let status = repo.status()?;
                let (state, color, _) = repo_state(repo, words);
                Some(json!({
                    "id": repo.id(),
                    "title": repo.name,
                    "subtitle": format!("{} · {}", branch_shown(status, words), files_shown(status, words)),
                    "time": status.last.unwrap_or(0),
                    "tags": [tag(&state, color)]
                }))
            })
            .collect();
        Ok(json!({ "items": items }))
    }

    /// `thread/get` of the changes: what changed, then the staged and the unstaged diff.
    fn thread(&self, params: &Value) -> Result<Value> {
        let view = rpc::text(params, "view")?;
        if view != CHANGES {
            bail!("no list {view:?}");
        }
        let id = rpc::text(params, "id")?;
        // As the details: one wait for all.
        let until = Instant::now() + ASKED_WITHIN;
        let left = || until.saturating_duration_since(Instant::now());
        let (repo, _) = self.named(id)?;
        let words = self.words;
        let git = self.git()?;
        let Some(status) = repo.status() else {
            bail!(
                "{}: {}",
                words.cannot_read,
                repo.read.as_ref().err().cloned().unwrap_or_default()
            );
        };
        let now = now_millis();
        let mut summary = format!(
            "{}: {}\n{}: {}\n{}",
            words.branch,
            branch_shown(status, words),
            words.upstream,
            upstream_shown(
                status.upstream.as_deref(),
                status.ahead,
                status.behind,
                status.gone,
                words
            ),
            files_shown(status, words)
        );
        let _ = write!(summary, "\n\n{}", short_status(git, &repo.path, left())?);
        let mut messages = vec![json!({
            "id": "summary", "author": words.summary_author, "time": now, "text": summary
        })];
        let diff_args: [&[&str]; 2] = [
            &[
                "diff",
                "--cached",
                "--no-ext-diff",
                "--no-textconv",
                "--no-color",
            ],
            &["diff", "--no-ext-diff", "--no-textconv", "--no-color"],
        ];
        for (index, (args, author)) in diff_args
            .into_iter()
            .zip([words.staged_changes, words.unstaged_changes])
            .enumerate()
        {
            let (diff, _) = git.printed_up_to(&repo.path, args, DIFF_MOST, left())?;
            let (diff, cut) = cut_diff(&diff);
            let mut message = json!({
                "id": format!("diff-{index}"), "author": author, "time": now,
                "text": if diff.is_empty() { words.no_diff } else { diff }
            });
            if !diff.is_empty() && self.grouped() {
                message["format"] = json!("diff");
            }
            messages.push(message);
            if let Some(size) = cut {
                messages.push(json!({
                    "id": format!("cut-{index}"), "author": author, "time": now,
                    "text": format!("{}{}{}", words.cut.0, size, words.cut.1)
                }));
            }
        }
        Ok(json!({
            "id": id,
            "title": format!("{} · {}", repo.name, branch_shown(status, words)),
            "messages": messages
        }))
    }

    fn act(&self, params: &Value) -> Result<Value> {
        let action = rpc::text(params, "action")?;
        let words = self.words;
        match action {
            "refresh" => {
                self.round(self.action_within, true);
                self.tell();
                if self.kept().unread > 0 {
                    // The rest is read by the rounds, at once.
                    if let Some(wake) = &*self.wake.lock().unwrap_or_else(PoisonError::into_inner) {
                        let _ = wake.send(());
                    }
                }
                if let Some(failed) = &self.kept().failed {
                    bail!("{failed}");
                }
                Ok(json!({"note": words.refreshed}))
            }
            "changes" => {
                let (repo, _) = self.named(rpc::text(params, "item")?)?;
                if repo.status().is_none_or(|status| status.files == 0) {
                    return Ok(json!({"note": words.no_changes}));
                }
                Ok(json!({"open": {"view": CHANGES, "item": repo.id()}}))
            }
            "web" => {
                let (repo, branch) = self.named(rpc::text(params, "item")?)?;
                let branch = branch
                    .map(|branch| branch.name)
                    .or_else(|| repo.status().and_then(|status| status.branch.clone()));
                let Some(page) = self.page_of(&repo.path, branch.as_deref()) else {
                    return Ok(json!({"note": words.no_web_page}));
                };
                self.peer.open(&page, self.action_within)?;
                Ok(json!({}))
            }
            "fetch" => self.fetch(params),
            other => bail!("no action {other}"),
        }
    }

    /// The web page of the repository at `path` (its `origin`, else its first remote).
    fn page_of(&self, path: &Path, branch: Option<&str>) -> Option<String> {
        let git = self.git().ok()?;
        let remotes = git.run(path, &["remote"], ASKED_WITHIN).ok()?;
        let names: Vec<&str> = remotes
            .lines()
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .collect();
        let remote = names
            .iter()
            .find(|&&name| name == "origin")
            .or_else(|| names.first())?;
        let url = git
            // The name is the repository's config's word: after `--`, never read as an option.
            .run(path, &["remote", "get-url", "--", remote], ASKED_WITHIN)
            .ok()?;
        repo::web_page(&url, branch)
    }

    /// Fetches the repositories marked (or the one at the cursor), several at once, and reads them
    /// again.
    fn fetch(&self, params: &Value) -> Result<Value> {
        let words = self.words;
        let git = self.git()?.clone();
        let mut ids: Vec<String> = params
            .get("items")
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default();
        if ids.is_empty() {
            ids.push(rpc::text(params, "item")?.to_owned());
        }
        let mut repos: Vec<Repo> = Vec::new();
        for id in &ids {
            let (repo, _) = self.named(id)?;
            if !repos.iter().any(|kept| kept.path == repo.path) {
                repos.push(repo);
            }
        }
        let until = Instant::now() + self.action_within.saturating_sub(Duration::from_secs(5));
        let next = AtomicUsize::new(0);
        let results: Mutex<Vec<Fetched>> = Mutex::new(Vec::new());
        std::thread::scope(|scope| {
            for _ in 0..FETCH_AT_ONCE.min(repos.len()) {
                scope.spawn(|| {
                    loop {
                        let at = next.fetch_add(1, Ordering::Relaxed);
                        let Some(repo) = repos.get(at) else { return };
                        let left = until.saturating_duration_since(Instant::now());
                        let fetched = git
                            .run(&repo.path, &["fetch", "--all", "--prune", "--quiet"], left)
                            .map(drop)
                            .map_err(|error| {
                                format!("{}: {}", repo.name, one_line(&format!("{error:#}")))
                            });
                        let found = Found {
                            path: repo.path.clone(),
                            name: repo.name.clone(),
                        };
                        let left = until
                            .saturating_duration_since(Instant::now())
                            .max(Duration::from_secs(2));
                        let began = Instant::now();
                        let again = git.read_by(&found, began + left);
                        results
                            .lock()
                            .unwrap_or_else(PoisonError::into_inner)
                            .push((at, fetched, again.map(|repo| (repo, began))));
                    }
                });
            }
        });
        let mut results = results.into_inner().unwrap_or_else(PoisonError::into_inner);
        results.sort_by_key(|(at, _, _)| *at);
        let mut failed = Vec::new();
        {
            let mut kept = self.kept();
            for (_, fetched, again) in results {
                if let Err(why) = fetched {
                    failed.push(why);
                }
                // (One the time ran out on keeps what was read before.)
                if let Some((again, began)) = again {
                    kept.take_fetched(again, began);
                }
            }
        }
        self.tell();
        if failed.is_empty() {
            Ok(json!({"note": format!("{} {}", words.fetched, repos.len())}))
        } else {
            Ok(json!({"note": format!("{}: {}", words.fetch_failed, failed.join("; "))}))
        }
    }

    /// Reads the repositories every [`Self::refresh`] (or [`PAUSE_PER_ROUND`] times as long as
    /// a round took, when longer: many repositories are not read without rest), or at once when
    /// woken; tells the views when what is kept changed.
    fn watch(&self, woken: &Receiver<()>) {
        loop {
            let began = Instant::now();
            if self.round(ROUND_WITHIN, false) {
                self.tell();
            }
            // Some never read: read on after the usual pause, not a long one.
            let pause = if self.kept().unread > 0 {
                self.refresh
            } else {
                pause_after(self.refresh, began.elapsed())
            };
            // Many wakes while the round ran (`R` pressed again and again) are one.
            if !rpc::rest(woken, pause) {
                return;
            }
        }
    }
}

impl rpc::Plugin for Plugin {
    fn manifest(&self) -> Value {
        self.manifest_of()
    }

    fn answer(&self, method: &str, params: &Value) -> std::result::Result<Value, Refusal> {
        match method {
            "rows/list" => Ok(self.rows(params)?),
            "row/get" => Ok(self.row(params)?),
            "stats/get" if self.grouped() => Ok(self.stats(params)?),
            "items/list" => Ok(self.items(params)?),
            "thread/get" => Ok(self.thread(params)?),
            "action/run" => Ok(self.act(params)?),
            other => Err(Refusal::no_method(other)),
        }
    }

    /// For the web page: repositories read when asked (and on refresh), nothing told, actions as
    /// in the window.
    fn knows_web(&self) -> bool {
        true
    }

    fn start(self: Arc<Self>) {
        self.watching.store(true, Ordering::Relaxed);
        let (wake, woken) = std::sync::mpsc::channel();
        *self.wake.lock().unwrap_or_else(PoisonError::into_inner) = Some(wake);
        std::thread::spawn(move || self.watch(&woken));
    }

    fn stop(&self) {
        // Ends the rounds' wait (each git run ends by its own time limit).
        self.wake
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
    }
}

/// A repository fetched: its place among those asked for, whether the fetch went (else why
/// not), and the repository read again with when that began (`None`: the time ran out on it).
type Fetched = (
    usize,
    std::result::Result<(), String>,
    Option<(Repo, Instant)>,
);

/// Which repositories and branches a filter keeps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Wanted {
    Unfinished,
    All,
    Unpushed,
    Behind,
}

impl Wanted {
    fn of(filter: Option<&str>, words: &Words) -> Self {
        match filter {
            Some(name) if name == words.filters[1] => Self::All,
            Some(name) if name == words.filters[2] => Self::Unpushed,
            Some(name) if name == words.filters[3] => Self::Behind,
            _ => Self::Unfinished,
        }
    }

    fn keeps(self, repo: &Repo) -> bool {
        match (self, repo.status()) {
            // One that could not be read is shown where work is looked for.
            (Self::All, _) | (Self::Unfinished, None) => true,
            (_, None) => false,
            (Self::Unfinished, Some(status)) => status.unfinished(),
            (Self::Unpushed, Some(status)) => status.unpushed(),
            (Self::Behind, Some(status)) => status.behind_any(),
        }
    }

    fn keeps_branch(self, branch: &Branch) -> bool {
        match self {
            Self::All => true,
            Self::Unfinished | Self::Unpushed => branch.ahead > 0,
            Self::Behind => branch.behind > 0,
        }
    }
}

/// `found`, those never read first, then those read the longest ago (a round the time ran out on
/// is made up by the next).
fn oldest_first(found: &[Found], read_in: &HashMap<PathBuf, Instant>) -> Vec<Found> {
    let mut order = found.to_vec();
    order.sort_by_key(|one| read_in.get(&one.path).copied());
    order
}

/// The rest after a round that took `took`: `refresh`, or [`PAUSE_PER_ROUND`] times `took`.
fn pause_after(refresh: Duration, took: Duration) -> Duration {
    refresh.max(took * PAUSE_PER_ROUND)
}

/// The folders looked through: the settings' `roots` (a folder or a list; `~` is the home
/// folder), else the home folder.
fn roots_of(setting: Option<&Value>) -> Vec<PathBuf> {
    let home =
        std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from);
    let named: Vec<String> = match setting {
        Some(Value::String(one)) => vec![one.clone()],
        Some(Value::Array(many)) => many
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect(),
        _ => Vec::new(),
    };
    let roots: Vec<PathBuf> = named
        .iter()
        .map(|name| name.trim())
        .filter(|name| !name.is_empty())
        .filter_map(|name| match (name.strip_prefix('~'), &home) {
            (Some(""), Some(home)) => Some(home.clone()),
            (Some(rest), Some(home)) if rest.starts_with(['/', '\\']) => {
                Some(home.join(rest.trim_start_matches(['/', '\\'])))
            }
            (Some(_), _) => None,
            (None, _) => Some(PathBuf::from(name)),
        })
        .collect();
    if roots.is_empty() {
        home.into_iter().collect()
    } else {
        roots
    }
}

/// A repository's state word, its tag's color and its row's tone: the most pressing first.
fn repo_state(repo: &Repo, words: &Words) -> (String, Option<&'static str>, Option<&'static str>) {
    let Some(status) = repo.status() else {
        return (words.unreadable.into(), Some("red"), Some("red"));
    };
    if let Some(doing) = status.doing {
        return (doing_word(doing, words).into(), Some("red"), Some("red"));
    }
    if status.conflicted > 0 {
        return (words.conflicts.into(), Some("red"), Some("red"));
    }
    if status.files > 0 {
        return (words.changed.into(), Some("yellow"), Some("yellow"));
    }
    if status.unpushed() {
        return (words.unpushed.into(), Some("blue"), None);
    }
    if status.stashes > 0 {
        return (words.stashed.into(), Some("magenta"), None);
    }
    if status.behind_any() {
        return (words.behind_word.into(), Some("cyan"), None);
    }
    (words.clean.into(), Some("green"), Some("faint"))
}

fn branch_state(
    branch: &Branch,
    words: &Words,
) -> (&'static str, Option<&'static str>, Option<&'static str>) {
    if branch.gone {
        (words.gone, None, Some("faint"))
    } else if branch.ahead > 0 {
        (words.unpushed, Some("blue"), None)
    } else if branch.behind > 0 {
        (words.behind_word, Some("cyan"), None)
    } else if branch.upstream.is_none() {
        (words.local_only, None, Some("faint"))
    } else {
        (words.in_step, Some("green"), Some("faint"))
    }
}

fn doing_word(doing: Doing, words: &Words) -> &'static str {
    match doing {
        Doing::Rebasing => words.rebasing,
        Doing::Merging => words.merging,
        Doing::CherryPicking => words.cherry_picking,
        Doing::Reverting => words.reverting,
        Doing::Bisecting => words.bisecting,
    }
}

/// The branch checked out, or what HEAD is when it is none.
fn branch_shown(status: &Status, words: &Words) -> String {
    match (&status.branch, status.unborn) {
        (Some(branch), false) => branch.clone(),
        (Some(branch), true) => format!("{branch} ({})", words.no_commits),
        (None, _) => format!(
            "{} {}",
            words.detached,
            status.oid.chars().take(7).collect::<String>()
        ),
    }
}

fn upstream_shown(
    upstream: Option<&str>,
    ahead: u32,
    behind: u32,
    gone: bool,
    words: &Words,
) -> String {
    match upstream {
        None => words.local_only.to_owned(),
        Some(upstream) if gone => format!("{upstream} ({})", words.gone),
        Some(upstream) => format!("{upstream} (↑{ahead} ↓{behind})"),
    }
}

fn files_shown(status: &Status, words: &Words) -> String {
    let mut parts = vec![
        format!("{} {}", words.staged, status.staged),
        format!("{} {}", words.unstaged, status.unstaged),
        format!("{} {}", words.untracked, status.untracked),
    ];
    if status.conflicted > 0 {
        parts.push(format!("{} {}", words.conflicts, status.conflicted));
    }
    parts.join(" · ")
}

/// `git status --short`, [`STATUS_LINES_MOST`] lines at most.
fn short_status(git: &Git, path: &Path, within: Duration) -> Result<String> {
    let printed = git.run(path, &["status", "--short", "--branch"], within)?;
    let lines: Vec<&str> = printed.lines().collect();
    let mut shown = lines
        .iter()
        .take(STATUS_LINES_MOST)
        .copied()
        .collect::<Vec<_>>()
        .join("\n");
    if lines.len() > STATUS_LINES_MOST {
        let _ = write!(shown, "\n… (+{})", lines.len() - STATUS_LINES_MOST);
    }
    Ok(shown)
}

/// A diff of at most [`DIFF_MOST`] bytes, cut at the start of a file; and the size shown, when cut.
fn cut_diff(diff: &str) -> (&str, Option<String>) {
    if diff.len() <= DIFF_MOST {
        return (diff, None);
    }
    let mut end = DIFF_MOST;
    while !diff.is_char_boundary(end) {
        end -= 1;
    }
    let head = &diff[..end];
    let at = head.rfind("\ndiff --git ").map_or(end, |at| at + 1);
    (&diff[..at], Some(format!("{} KiB", at / 1024)))
}

fn branch_id(repo: &Repo, branch: &str) -> String {
    format!("{}#{branch}", repo.id())
}

fn tag(text: &str, color: Option<&str>) -> Value {
    match color {
        Some(color) => json!({"text": text, "color": color}),
        None => json!(text),
    }
}

/// A count shown only when it is not nothing.
fn count(value: u32) -> Value {
    if value == 0 {
        Value::Null
    } else {
        json!(value)
    }
}

fn field(label: &str, value: &str) -> Value {
    json!({"label": label, "value": value})
}

fn now_millis() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| {
            i64::try_from(since.as_millis()).unwrap_or(i64::MAX)
        })
}

fn main() {
    rpc::serve("unifyterm-git", Plugin::greeted)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_big_diff_is_cut_at_a_file_s_start() {
        let file = |n: usize| {
            format!(
                "diff --git a/f{n} b/f{n}\n@@ -1 +1 @@\n-{}\n+x\n",
                "y".repeat(100_000)
            )
        };
        let diff: String = (0..8).map(file).collect();
        let (shown, cut) = cut_diff(&diff);
        assert!(shown.len() <= DIFF_MOST);
        assert!(shown.ends_with("+x\n"), "whole files only");
        assert_eq!(shown.matches("diff --git").count(), 5);
        assert!(cut.is_some());
        let small = file(1);
        assert_eq!(cut_diff(&small), (small.as_str(), None));
    }

    #[test]
    fn a_repository_the_time_ran_out_on_keeps_what_was_read_before() {
        let repo = |name: &str, said: &str| Repo {
            path: PathBuf::from(name),
            name: name.into(),
            read: Err(said.into()),
        };
        let found: Vec<Found> = ["a", "b", "c", "d"]
            .iter()
            .map(|name| Found {
                path: PathBuf::from(name),
                name: (*name).into(),
            })
            .collect();
        let start = Instant::now();
        let at = |seconds: u64| start + Duration::from_secs(seconds);
        let mut kept = Kept {
            repos: vec![
                repo("a", "before"),
                repo("b", "before"),
                repo("d", "before"),
                repo("gone", "before"),
            ],
            read_in: HashMap::from([
                (PathBuf::from("a"), at(2)),
                (PathBuf::from("b"), at(1)),
                (PathBuf::from("d"), at(0)),
                (PathBuf::from("gone"), at(1)),
            ]),
            ..Kept::default()
        };
        kept.take_fetched(repo("d", "fetched"), at(5));
        kept.take_fetched(repo("unknown", "fetched"), at(5));
        assert_eq!(kept.repos.len(), 4, "one no longer kept not taken");
        let order = oldest_first(&found, &kept.read_in);
        let names: Vec<&str> = order.iter().map(|one| one.name.as_str()).collect();
        assert_eq!(
            names,
            ["c", "b", "a", "d"],
            "never read, then the oldest read"
        );
        // A round begun at 3 s read b and d; the time ran out on a and c; d was read again by a
        // fetch at 5 s, while the round ran.
        let fresh = HashMap::from([
            (PathBuf::from("b"), repo("b", "now")),
            (PathBuf::from("d"), repo("d", "round")),
        ]);
        assert!(kept.take_round(&found, fresh, at(3)));
        assert_eq!(
            kept.repos,
            [repo("a", "before"), repo("b", "now"), repo("d", "fetched")]
        );
        assert_eq!(kept.unread, 1, "c never read");
        assert_eq!(kept.read_in.get(Path::new("b")), Some(&at(3)));
        assert_eq!(
            kept.read_in.get(Path::new("d")),
            Some(&at(5)),
            "the later kept"
        );
        assert!(
            !kept.read_in.contains_key(Path::new("gone")),
            "no longer found"
        );
        assert_eq!(
            kept.reading(Words::of(false)).as_deref(),
            Some("Reading the repositories… (3/4)")
        );
        assert_eq!(Kept::default().reading(Words::of(false)), None);
    }
    #[test]
    fn many_repositories_are_read_with_rest_between() {
        let refresh = Duration::from_secs(30);
        assert_eq!(pause_after(refresh, Duration::from_secs(3)), refresh);
        assert_eq!(
            pause_after(refresh, Duration::from_secs(17)),
            Duration::from_secs(68)
        );
    }

    #[test]
    fn the_roots_are_the_settings_folders_else_home() {
        let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
            .map(PathBuf::from)
            .expect("a home");
        assert_eq!(roots_of(None), std::slice::from_ref(&home));
        assert_eq!(roots_of(Some(&json!([]))), std::slice::from_ref(&home));
        assert_eq!(roots_of(Some(&json!("~"))), std::slice::from_ref(&home));
        assert_eq!(
            roots_of(Some(&json!(["~/work", "/srv/x", " "]))),
            [home.join("work"), PathBuf::from("/srv/x")]
        );
        assert_eq!(
            roots_of(Some(&json!("~other/x"))),
            [home],
            "another's home is not guessed"
        );
    }

    #[test]
    fn the_most_pressing_state_names_a_repository() {
        let words = Words::of(false);
        let repo = |status: Status| Repo {
            path: PathBuf::from("/r"),
            name: "r".into(),
            read: Ok(status),
        };
        let clean = Status {
            branch: Some("main".into()),
            ..Status::default()
        };
        assert_eq!(repo_state(&repo(clean.clone()), words).0, "clean");
        let behind = Status {
            behind: 2,
            ..clean.clone()
        };
        assert_eq!(repo_state(&repo(behind.clone()), words).0, "behind");
        let stashed = Status {
            stashes: 1,
            ..behind.clone()
        };
        assert_eq!(repo_state(&repo(stashed.clone()), words).0, "stashed");
        let branch_ahead = Status {
            branches: vec![Branch {
                name: "f".into(),
                ahead: 1,
                ..Branch::default()
            }],
            ..stashed.clone()
        };
        assert_eq!(
            repo_state(&repo(branch_ahead.clone()), words).0,
            "not pushed"
        );
        let changed = Status {
            files: 3,
            ..branch_ahead.clone()
        };
        assert_eq!(
            repo_state(&repo(changed.clone()), words),
            ("changes".into(), Some("yellow"), Some("yellow"))
        );
        let conflict = Status {
            conflicted: 1,
            ..changed.clone()
        };
        assert_eq!(repo_state(&repo(conflict.clone()), words).0, "conflicts");
        let rebasing = Status {
            doing: Some(Doing::Rebasing),
            ..conflict
        };
        assert_eq!(repo_state(&repo(rebasing), words).0, "rebasing");
        let failed = Repo {
            path: PathBuf::from("/r"),
            name: "r".into(),
            read: Err("no".into()),
        };
        assert_eq!(repo_state(&failed, words).0, "unreadable");
        assert!(Wanted::Unfinished.keeps(&failed) && !Wanted::Unpushed.keeps(&failed));
        let branch_behind = Status {
            branches: vec![Branch {
                name: "f".into(),
                behind: 1,
                ..Branch::default()
            }],
            ..clean.clone()
        };
        assert_eq!(
            repo_state(&repo(branch_behind.clone()), words).0,
            "behind",
            "another branch behind"
        );
        assert!(Wanted::Behind.keeps(&repo(branch_behind)));
        assert!(
            !Wanted::Unfinished.keeps(&repo(behind)),
            "behind alone is no work left here"
        );
    }
}
