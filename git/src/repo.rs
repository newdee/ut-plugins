//! The repositories: found under the roots (a folder holding `.git` is one, and what is under it is
//! not looked into), and each read with git: `status` for its files and its branch, `for-each-ref`
//! for its other branches and its stash.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use anyhow::{Result, bail};
use ut_plugin_kit::command::{Output, Printed, Program};

/// Git never waits for a lock another git holds for optional work (an editor's, an agent's), never
/// asks for a password, and speaks English (its words are read). ssh (a fetch) asks nothing on the
/// terminal either, where it would write over UnifyTerm's screen and wait: it asks a program
/// (`SSH_ASKPASS_REQUIRE=force`, OpenSSH 8.4) that says no (`false`). A key in ssh-agent works.
const ENV: [(&str, &str); 7] = [
    ("GIT_OPTIONAL_LOCKS", "0"),
    ("GIT_TERMINAL_PROMPT", "0"),
    ("GCM_INTERACTIVE", "never"),
    ("SSH_ASKPASS_REQUIRE", "force"),
    ("SSH_ASKPASS", "false"),
    ("LC_ALL", "C"),
    ("LANGUAGE", "C"),
];
/// Folders never looked into: hidden ones, and those that hold what tools made or fetched.
const SKIPPED: [&str; 9] = [
    "node_modules",
    "target",
    "vendor",
    "AppData",
    "Library",
    "Applications",
    "$RECYCLE.BIN",
    "System Volume Information",
    "__pycache__",
];
/// The most repositories found, and folders looked into, in one search.
pub const FOUND_MOST: usize = 500;
const LOOKED_MOST: usize = 20_000;
/// The most of a repository's other branches kept (the lately changed first).
pub const BRANCHES_MOST: usize = 50;
/// How many repositories are read at once.
const READ_AT_ONCE: usize = 8;
/// A read the time ran out on is the repository's state (slow, said so) only when it was given
/// this long; given less, what it said is the cut's, and it is read again next time.
const READ_FAIR: Duration = Duration::from_secs(4);

/// A repository found: where, and its name (its folder under the root, `/` between).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub path: PathBuf,
    pub name: String,
}

/// A git operation left half done.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Doing {
    Rebasing,
    Merging,
    CherryPicking,
    Reverting,
    Bisecting,
}

/// A local branch other than the one checked out.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Branch {
    pub name: String,
    /// Its upstream (`origin/main`); none: it has none.
    pub upstream: Option<String>,
    pub ahead: u32,
    pub behind: u32,
    /// Its upstream is gone (deleted on the remote, and pruned here).
    pub gone: bool,
    /// Its last commit's time, in milliseconds.
    pub last: Option<i64>,
    pub subject: String,
}

/// What a repository holds now.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Status {
    /// The branch checked out; none: HEAD is detached.
    pub branch: Option<String>,
    /// The branch has no commit yet.
    pub unborn: bool,
    /// HEAD's commit, in full (empty when unborn).
    pub oid: String,
    pub upstream: Option<String>,
    pub ahead: u32,
    pub behind: u32,
    pub gone: bool,
    pub staged: u32,
    pub unstaged: u32,
    pub untracked: u32,
    pub conflicted: u32,
    /// Files changed in any way (each once).
    pub files: u32,
    pub stashes: u32,
    pub last: Option<i64>,
    pub subject: String,
    pub doing: Option<Doing>,
    /// The other local branches, the lately changed first.
    pub branches: Vec<Branch>,
}

impl Status {
    /// A branch of it has commits its upstream does not.
    pub fn unpushed(&self) -> bool {
        self.ahead > 0 || self.branches.iter().any(|branch| branch.ahead > 0)
    }

    pub fn behind_any(&self) -> bool {
        self.behind > 0 || self.branches.iter().any(|branch| branch.behind > 0)
    }

    /// Work left in it: files changed, commits not pushed, a stash, an operation half done.
    pub fn unfinished(&self) -> bool {
        self.files > 0 || self.unpushed() || self.stashes > 0 || self.doing.is_some()
    }
}

/// A repository, as last read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Repo {
    pub path: PathBuf,
    pub name: String,
    /// What it holds, or why it could not be read.
    pub read: std::result::Result<Status, String>,
}

impl Repo {
    pub fn id(&self) -> String {
        self.path.to_string_lossy().into_owned()
    }

    pub fn status(&self) -> Option<&Status> {
        self.read.as_ref().ok()
    }
}

/// git, as this plugin runs it.
#[derive(Debug, Clone)]
pub struct Git {
    pub program: Program,
}

impl Git {
    /// Runs git in `repo` with `args`; what it printed when it succeeded.
    pub fn run(&self, repo: &Path, args: &[&str], within: Duration) -> Result<String> {
        let output = self.output(repo, args, within)?;
        if !output.succeeded {
            bail!(
                "git {} failed: {}",
                args.first().copied().unwrap_or_default(),
                output.err.trim()
            );
        }
        Ok(output.out)
    }

    pub fn output(&self, repo: &Path, args: &[&str], within: Duration) -> Result<Output> {
        let folder = repo.to_string_lossy();
        let all = with_options(&folder, args);
        self.program.run(&all, None, &ENV, within)
    }

    /// What git prints with `args` in `repo`, read as it comes: once more than `most` bytes came,
    /// git is ended (a diff of tens of thousands of files is not made whole to be cut). Whether it
    /// was ended so.
    pub fn printed_up_to(
        &self,
        repo: &Path,
        args: &[&str],
        most: usize,
        within: Duration,
    ) -> Result<(String, bool)> {
        let folder = repo.to_string_lossy();
        let following = self.program.follow(&with_options(&folder, args), &ENV)?;
        let until = Instant::now() + within;
        let mut out = String::new();
        let mut err = String::new();
        loop {
            match following
                .lines
                .recv_timeout(until.saturating_duration_since(Instant::now()))
            {
                Ok(Printed::Out(line)) => {
                    out.push_str(&line);
                    out.push('\n');
                    if out.len() > most {
                        following.stop();
                        return Ok((out, true));
                    }
                }
                Ok(Printed::Err(line)) => {
                    err.push_str(&line);
                    err.push('\n');
                }
                Ok(Printed::Ended(Some(0))) => return Ok((out, false)),
                Ok(Printed::Ended(_)) => bail!(
                    "git {} failed: {}",
                    args.first().copied().unwrap_or_default(),
                    err.trim()
                ),
                Err(_) => {
                    following.stop();
                    bail!(
                        "git {} took more than {}s",
                        args.first().copied().unwrap_or_default(),
                        within.as_secs()
                    );
                }
            }
        }
    }

    /// git runs (its version, which is not read).
    pub fn runs(&self, within: Duration) -> Result<()> {
        let output = self.program.run(&["--version"], None, &ENV, within)?;
        if !output.succeeded {
            bail!("git --version failed: {}", output.err.trim());
        }
        Ok(())
    }

    /// Reads what `found` holds, within `within`.
    pub fn read(&self, found: &Found, within: Duration) -> Repo {
        let until = Instant::now() + within;
        let left = || until.saturating_duration_since(Instant::now());
        let read = (|| {
            let status = self.run(
                &found.path,
                &[
                    "status",
                    "--porcelain=v2",
                    "--branch",
                    "-z",
                    "--untracked-files=normal",
                ],
                left(),
            )?;
            let mut status = parse_status(&status);
            let refs = self.run(
                &found.path,
                &[
                    "for-each-ref",
                    "--format=%(HEAD)%00%(refname)%00%(upstream:short)%00%(upstream:track)%00%(committerdate:unix)%00%(contents:subject)%00%00",
                    "refs/heads",
                    "refs/stash",
                ],
                left(),
            )?;
            let (current, branches, stashed) = parse_refs(&refs);
            status.branches = branches;
            if let Some(current) = current {
                status.gone = current.gone;
                status.last = current.last;
                status.subject = current.subject;
            } else if !status.unborn {
                // Detached: HEAD's commit is no branch's.
                let head = self.run(&found.path, &["log", "-1", "--format=%ct%x00%s"], left())?;
                let (time, subject) = head.trim_end().split_once('\0').unwrap_or_default();
                status.last = time.parse::<i64>().ok().map(|seconds| seconds * 1000);
                subject.clone_into(&mut status.subject);
            }
            if stashed {
                let count = self.run(
                    &found.path,
                    &["rev-list", "--walk-reflogs", "--count", "refs/stash"],
                    left(),
                )?;
                status.stashes = count.trim().parse().unwrap_or(0);
            }
            status.doing = doing(&found.path);
            Ok::<_, anyhow::Error>(status)
        })();
        Repo {
            path: found.path.clone(),
            name: found.name.clone(),
            read: read.map_err(|error| format!("{error:#}")),
        }
    }

    /// Reads what `found` holds by `until`; `None` when the time ran out on it before it was
    /// given [`READ_FAIR`].
    pub fn read_by(&self, found: &Found, until: Instant) -> Option<Repo> {
        let given = until.saturating_duration_since(Instant::now());
        if given.is_zero() {
            return None;
        }
        let repo = self.read(found, given);
        trusted(repo.read.is_ok(), Instant::now() >= until, given).then_some(repo)
    }

    /// Reads the repositories in `found`'s order, several at once, all within `within`: each one
    /// read, or `None` when the time ran out first ([`Self::read_by`]).
    pub fn read_all(&self, found: &[Found], within: Duration) -> Vec<Option<Repo>> {
        let until = Instant::now() + within;
        let next = AtomicUsize::new(0);
        let mut read: Vec<Option<Repo>> = vec![None; found.len()];
        let slots: Vec<std::sync::Mutex<&mut Option<Repo>>> =
            read.iter_mut().map(std::sync::Mutex::new).collect();
        std::thread::scope(|scope| {
            for _ in 0..READ_AT_ONCE.min(found.len()) {
                scope.spawn(|| {
                    loop {
                        let at = next.fetch_add(1, Ordering::Relaxed);
                        let Some(one) = found.get(at) else { return };
                        let repo = self.read_by(one, until);
                        if let Some(slot) = slots.get(at) {
                            **slot
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner) = repo;
                        }
                    }
                });
            }
        });
        drop(slots);
        read
    }
}

/// A read is the repository's state when it succeeded, ended in time, or was given
/// [`READ_FAIR`] before the time ran out.
fn trusted(succeeded: bool, ran_out: bool, given: Duration) -> bool {
    succeeded || !ran_out || given >= READ_FAIR
}

/// The options every git call is given, before its own `args`.
fn with_options<'a>(folder: &'a str, args: &[&'a str]) -> Vec<&'a str> {
    let mut all = vec![
        "-C",
        folder,
        "--no-pager",
        "-c",
        "core.quotepath=off",
        "-c",
        "color.ui=never",
    ];
    all.extend_from_slice(args);
    all
}

/// The repositories under `roots`, `depth` folders down at most, by name.
pub fn find(roots: &[PathBuf], depth: usize) -> Vec<Found> {
    let mut found = Vec::new();
    let mut looked = 0;
    for root in roots {
        let mut level = vec![root.clone()];
        for down in 0..=depth {
            let mut below = Vec::new();
            for folder in level {
                looked += 1;
                if looked > LOOKED_MOST || found.len() >= FOUND_MOST {
                    return sorted(found);
                }
                if folder.join(".git").exists() {
                    found.push(Found {
                        name: name_under(root, &folder),
                        path: folder,
                    });
                    continue;
                }
                if down == depth {
                    continue;
                }
                let Ok(entries) = std::fs::read_dir(&folder) else {
                    continue;
                };
                for entry in entries.flatten() {
                    // Links are not followed: a folder is found once, and a loop never.
                    let is_folder = entry.file_type().is_ok_and(|kind| kind.is_dir());
                    let name = entry.file_name();
                    let name = name.to_string_lossy();
                    if is_folder && !name.starts_with('.') && !SKIPPED.contains(&name.as_ref()) {
                        below.push(entry.path());
                    }
                }
            }
            below.sort();
            level = below;
        }
    }
    sorted(found)
}

fn sorted(mut found: Vec<Found>) -> Vec<Found> {
    found.sort_by(|a, b| {
        a.name
            .to_lowercase()
            .cmp(&b.name.to_lowercase())
            .then_with(|| a.path.cmp(&b.path))
    });
    found.dedup_by(|a, b| a.path == b.path);
    found
}

/// `folder`'s name under `root`, `/` between its parts; the root's own name when it is the root.
fn name_under(root: &Path, folder: &Path) -> String {
    let under: Vec<String> = folder
        .strip_prefix(root)
        .map(|under| {
            under
                .components()
                .map(|part| part.as_os_str().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    if under.is_empty() {
        folder.file_name().map_or_else(
            || folder.to_string_lossy().into_owned(),
            |name| name.to_string_lossy().into_owned(),
        )
    } else {
        under.join("/")
    }
}

/// `git status --porcelain=v2 --branch -z`: the branch and the files changed.
pub fn parse_status(printed: &str) -> Status {
    let mut status = Status::default();
    let mut tracked_upstream = false;
    let mut parts = printed.split('\0');
    while let Some(part) = parts.next() {
        if let Some(header) = part.strip_prefix("# ") {
            let (key, value) = header.split_once(' ').unwrap_or((header, ""));
            match key {
                "branch.oid" => {
                    status.unborn = value == "(initial)";
                    if !status.unborn {
                        value.clone_into(&mut status.oid);
                    }
                }
                "branch.head" if value != "(detached)" => status.branch = Some(value.to_owned()),
                "branch.upstream" => status.upstream = Some(value.to_owned()),
                "branch.ab" => {
                    tracked_upstream = true;
                    for count in value.split(' ') {
                        if let Some(ahead) = count.strip_prefix('+') {
                            status.ahead = ahead.parse().unwrap_or(0);
                        } else if let Some(behind) = count.strip_prefix('-') {
                            status.behind = behind.parse().unwrap_or(0);
                        }
                    }
                }
                _ => {}
            }
            continue;
        }
        let mut kind = part.chars();
        match kind.next() {
            Some(entry @ ('1' | '2')) => {
                let xy: Vec<char> = part.chars().skip(2).take(2).collect();
                if xy.first().is_some_and(|&x| x != '.') {
                    status.staged += 1;
                }
                if xy.get(1).is_some_and(|&y| y != '.') {
                    status.unstaged += 1;
                }
                status.files += 1;
                if entry == '2' {
                    // A rename's or copy's old path follows, as a part of its own.
                    parts.next();
                }
            }
            Some('u') => {
                status.conflicted += 1;
                status.files += 1;
            }
            Some('?') => {
                status.untracked += 1;
                status.files += 1;
            }
            _ => {}
        }
    }
    // An upstream named but not tracked: it is gone.
    status.gone = status.upstream.is_some() && !tracked_upstream;
    status
}

/// `git for-each-ref` of `refs/heads` and `refs/stash` (fields apart by NUL, each ending with two):
/// the branch checked out, the others (the lately changed first, [`BRANCHES_MOST`] at most), and
/// whether there is a stash.
pub fn parse_refs(printed: &str) -> (Option<Branch>, Vec<Branch>, bool) {
    let mut current = None;
    let mut others = Vec::new();
    let mut stashed = false;
    for record in printed.split("\0\0\n") {
        let fields: Vec<&str> = record.trim_start_matches('\n').split('\0').collect();
        let [head, refname, upstream, track, time, subject, ..] = fields.as_slice() else {
            continue;
        };
        if *refname == "refs/stash" {
            stashed = true;
            continue;
        }
        let Some(name) = refname.strip_prefix("refs/heads/") else {
            continue;
        };
        let (ahead, behind, gone) = parse_track(track);
        let branch = Branch {
            name: name.to_owned(),
            upstream: Some((*upstream).to_owned()).filter(|upstream| !upstream.is_empty()),
            ahead,
            behind,
            gone,
            last: time.parse::<i64>().ok().map(|seconds| seconds * 1000),
            subject: (*subject).to_owned(),
        };
        if *head == "*" {
            current = Some(branch);
        } else {
            others.push(branch);
        }
    }
    others.sort_by(|a, b| b.last.cmp(&a.last).then_with(|| a.name.cmp(&b.name)));
    others.truncate(BRANCHES_MOST);
    (current, others, stashed)
}

/// `%(upstream:track)`: `[ahead 2, behind 1]`, `[gone]`, or nothing (in step, or no upstream).
fn parse_track(track: &str) -> (u32, u32, bool) {
    let inside = track.trim().trim_start_matches('[').trim_end_matches(']');
    let mut ahead = 0;
    let mut behind = 0;
    let mut gone = false;
    for part in inside.split(',').map(str::trim) {
        if let Some(count) = part.strip_prefix("ahead ") {
            ahead = count.parse().unwrap_or(0);
        } else if let Some(count) = part.strip_prefix("behind ") {
            behind = count.parse().unwrap_or(0);
        } else if part == "gone" {
            gone = true;
        }
    }
    (ahead, behind, gone)
}

/// The operation left half done in the repository at `path`, from its git folder's files.
pub fn doing(path: &Path) -> Option<Doing> {
    let dot_git = path.join(".git");
    let folder = if dot_git.is_dir() {
        dot_git
    } else {
        // A worktree's or a submodule's: `gitdir: <path>`, maybe under the repository.
        let pointer = std::fs::read_to_string(&dot_git).ok()?;
        let named = pointer.trim().strip_prefix("gitdir:")?.trim();
        path.join(named)
    };
    let has = |name: &str| folder.join(name).exists();
    if has("rebase-merge") || has("rebase-apply") {
        Some(Doing::Rebasing)
    } else if has("MERGE_HEAD") {
        Some(Doing::Merging)
    } else if has("CHERRY_PICK_HEAD") {
        Some(Doing::CherryPicking)
    } else if has("REVERT_HEAD") {
        Some(Doing::Reverting)
    } else if has("BISECT_LOG") {
        Some(Doing::Bisecting)
    } else {
        None
    }
}

/// The web page of a remote's address (`git@github.com:o/r.git`, `ssh://…`, `https://…`), at
/// `branch` on the hosts whose pages for a branch are known; none for a folder or an odd address.
pub fn web_page(remote: &str, branch: Option<&str>) -> Option<String> {
    let remote = remote.trim();
    let (host, path) = if let Some(rest) = remote
        .strip_prefix("https://")
        .or_else(|| remote.strip_prefix("http://"))
        .or_else(|| remote.strip_prefix("ssh://"))
        .or_else(|| remote.strip_prefix("git://"))
    {
        let (authority, path) = rest.split_once('/')?;
        // No name or password, no port (an SSH port is not the web's).
        let host = authority.rsplit('@').next()?;
        let host = host.split(':').next()?;
        (host, path)
    } else {
        // `user@host:path` (scp's form); a Windows path (`C:\…`) has no `@` before its colon.
        let (before, path) = remote.split_once(':')?;
        let host = before.rsplit_once('@')?.1;
        (host, path)
    };
    let path = path
        .trim_matches('/')
        .trim_end_matches(".git")
        .trim_matches('/');
    // A part of only dots is none (`..` would climb out of the address).
    let fine = |part: &str| {
        part.chars().any(|c| c != '.')
            && part
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | '~'))
    };
    if !fine(host) || path.is_empty() || !path.split('/').all(fine) {
        return None;
    }
    let mut page = format!("https://{host}/{path}");
    match (host, branch) {
        ("github.com", Some(branch)) => {
            let _ = write!(page, "/tree/{}", escaped(branch));
        }
        ("gitlab.com", Some(branch)) => {
            let _ = write!(page, "/-/tree/{}", escaped(branch));
        }
        _ => {}
    }
    Some(page)
}

/// A branch's name in an address: what would end or change the address escaped.
fn escaped(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    for c in name.chars() {
        match c {
            '%' => out.push_str("%25"),
            '#' => out.push_str("%23"),
            '?' => out.push_str("%3F"),
            ' ' => out.push_str("%20"),
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_status_gives_the_branch_and_counts_each_file_once() {
        let printed = [
            "# branch.oid 1111111111111111111111111111111111111111",
            "# branch.head main",
            "# branch.upstream origin/main",
            "# branch.ab +2 -1",
            "1 M. N... 100644 100644 100644 a a src/a.rs",
            "1 .M N... 100644 100644 100644 b b src/b.rs",
            "1 MM N... 100644 100644 100644 c c src/c.rs",
            "2 R. N... 100644 100644 100644 d d R100 new name.rs",
            // The old path: begins as an entry would, and is none.
            "2024 old name.rs",
            "u UU N... 100644 100644 100644 100644 e e e both.rs",
            "? notes.txt",
            "! ignored.log",
            "",
        ]
        .join("\0");
        let status = parse_status(&printed);
        assert_eq!(status.branch.as_deref(), Some("main"));
        assert_eq!(status.upstream.as_deref(), Some("origin/main"));
        assert_eq!((status.ahead, status.behind, status.gone), (2, 1, false));
        assert_eq!(
            (
                status.staged,
                status.unstaged,
                status.untracked,
                status.conflicted,
                status.files
            ),
            (3, 2, 1, 1, 6),
            "the rename's old path is no file of its own; the ignored one is none"
        );
        assert!(!status.unborn);
    }

    #[test]
    fn detached_unborn_and_gone_are_told() {
        let detached = parse_status(
            "# branch.oid 2222222222222222222222222222222222222222\0# branch.head (detached)\0",
        );
        assert_eq!(detached.branch, None);
        assert_eq!(detached.oid.len(), 40);
        let unborn = parse_status("# branch.oid (initial)\0# branch.head main\0");
        assert!(unborn.unborn);
        assert_eq!(unborn.oid, "");
        let gone = parse_status(
            "# branch.oid 3333333333333333333333333333333333333333\0# branch.head f\0# branch.upstream origin/f\0",
        );
        assert!(gone.gone, "an upstream with no counts is gone");
        let none = parse_status(
            "# branch.oid 3333333333333333333333333333333333333333\0# branch.head f\0",
        );
        assert!(!none.gone && none.upstream.is_none());
    }

    #[test]
    fn the_refs_give_the_branch_checked_out_the_others_and_a_stash() {
        let printed = [
            "*\0refs/heads/main\0origin/main\0[ahead 1]\u{0}1700000000\0Fix it\0\0\n",
            " \0refs/heads/old\0origin/old\0[gone]\u{0}1600000000\0Old work\0\0\n",
            " \0refs/heads/wip\0\0\u{0}1700000500\0A subject\nover two lines\0\0\n",
            " \0refs/heads/both\0origin/both\0[ahead 3, behind 2]\u{0}1700000100\0\0\0\n",
            " \0refs/stash\0\0\u{0}1700000200\0WIP on main\0\0\n",
        ]
        .concat();
        let (current, others, stashed) = parse_refs(&printed);
        let current = current.expect("main");
        assert_eq!((current.name.as_str(), current.ahead), ("main", 1));
        assert_eq!(current.last, Some(1_700_000_000_000));
        assert!(stashed);
        let names: Vec<&str> = others.iter().map(|branch| branch.name.as_str()).collect();
        assert_eq!(names, ["wip", "both", "old"], "the lately changed first");
        assert_eq!(others[0].upstream, None);
        assert_eq!(others[0].subject, "A subject\nover two lines");
        assert_eq!((others[1].ahead, others[1].behind), (3, 2));
        assert!(others[2].gone);
    }

    #[test]
    fn a_remote_s_address_becomes_its_page() {
        let cases = [
            (
                "git@github.com:acme/app.git",
                Some("main"),
                Some("https://github.com/acme/app/tree/main"),
            ),
            (
                "https://github.com/acme/app",
                Some("fix/a #1"),
                Some("https://github.com/acme/app/tree/fix/a%20%231"),
            ),
            (
                "https://name:secret@gitlab.com/g/s/app.git",
                Some("dev"),
                Some("https://gitlab.com/g/s/app/-/tree/dev"),
            ),
            (
                "ssh://git@example.org:2222/team/app.git",
                Some("main"),
                Some("https://example.org/team/app"),
            ),
            (
                "http://example.org/app/",
                None,
                Some("https://example.org/app"),
            ),
            ("C:\\work\\app", None, None),
            ("/srv/git/app.git", None, None),
            ("../app", None, None),
            ("git@host:../../etc", None, None),
            ("https://evil.example/a b", None, None),
        ];
        for (remote, branch, page) in cases {
            assert_eq!(web_page(remote, branch).as_deref(), page, "{remote}");
        }
    }

    #[test]
    fn repositories_are_found_under_the_roots_not_under_one_another_nor_in_skipped_folders() {
        let folder = tempfile::tempdir().expect("a folder");
        let root = folder.path();
        for repo in [
            "a",
            "work/b",
            "work/b/inner",
            "deep/x/y/z",
            "node_modules/m",
            ".hidden/h",
            "work/c",
        ] {
            std::fs::create_dir_all(root.join(repo).join(".git")).expect("made");
        }
        // A worktree's `.git` is a file.
        std::fs::create_dir_all(root.join("tree")).expect("made");
        std::fs::write(root.join("tree/.git"), "gitdir: ../a/.git/worktrees/tree")
            .expect("written");
        let names: Vec<String> = find(&[root.to_path_buf()], 2)
            .into_iter()
            .map(|found| found.name)
            .collect();
        assert_eq!(names, ["a", "tree", "work/b", "work/c"]);
        let deeper: Vec<String> = find(&[root.to_path_buf()], 4)
            .into_iter()
            .map(|found| found.name)
            .collect();
        assert!(deeper.contains(&"deep/x/y/z".to_owned()));
        assert!(
            !deeper.contains(&"work/b/inner".to_owned()),
            "nothing under a repository is looked into: {deeper:?}"
        );
        let itself = find(&[root.join("a")], 3);
        assert_eq!(itself.len(), 1);
        assert_eq!(
            itself[0].name, "a",
            "a root that is a repository is named by its folder"
        );
    }

    #[test]
    fn a_half_done_operation_is_read_from_the_git_folder() {
        let folder = tempfile::tempdir().expect("a folder");
        let repo = folder.path();
        std::fs::create_dir_all(repo.join(".git")).expect("made");
        assert_eq!(doing(repo), None);
        std::fs::write(repo.join(".git/MERGE_HEAD"), "x").expect("written");
        assert_eq!(doing(repo), Some(Doing::Merging));
        std::fs::create_dir_all(repo.join(".git/rebase-merge")).expect("made");
        assert_eq!(
            doing(repo),
            Some(Doing::Rebasing),
            "a rebase over a merge's file"
        );
        let tree = folder.path().join("tree");
        std::fs::create_dir_all(repo.join(".git/worktrees/tree")).expect("made");
        std::fs::create_dir_all(&tree).expect("made");
        std::fs::write(tree.join(".git"), "gitdir: ../.git/worktrees/tree\n").expect("written");
        std::fs::write(repo.join(".git/worktrees/tree/CHERRY_PICK_HEAD"), "x").expect("written");
        assert_eq!(doing(&tree), Some(Doing::CherryPicking));
    }

    #[test]
    fn a_read_cut_by_the_round_s_end_is_not_the_repository_s_state() {
        let fair = READ_FAIR;
        let less = READ_FAIR.saturating_sub(Duration::from_millis(1));
        assert!(trusted(true, true, less), "read, though late");
        assert!(
            trusted(false, false, less),
            "failed in time: git's own failure"
        );
        assert!(!trusted(false, true, less), "cut short: read again");
        assert!(trusted(false, true, fair), "slow with time enough: said");
    }

    #[test]
    fn a_long_output_is_read_only_up_to_its_most() {
        let folder = tempfile::tempdir().expect("a folder");
        let repo = folder.path();
        let run = |args: &[&str]| {
            let done = std::process::Command::new("git")
                .arg("-C")
                .arg(repo)
                .args(args)
                .output()
                .expect("git runs");
            assert!(done.status.success(), "{args:?}");
        };
        run(&["init", "-q"]);
        let line = "x".repeat(99);
        std::fs::write(repo.join("big.txt"), format!("{line}\n").repeat(20_000)).expect("written");
        run(&["add", "big.txt"]);
        let git = Git {
            program: Program::from_setting(None, "git", "git").expect("git"),
        };
        let (out, cut) = git
            .printed_up_to(repo, &["diff", "--cached"], 10_000, Duration::from_secs(20))
            .expect("read");
        assert!(cut, "cut at its most");
        assert!(out.len() <= 10_000 + 101, "{}", out.len());
        let (whole, cut) = git
            .printed_up_to(
                repo,
                &["diff", "--cached"],
                4_000_000,
                Duration::from_secs(20),
            )
            .expect("read");
        assert!(!cut);
        assert!(whole.len() > 2_000_000);
    }
}
