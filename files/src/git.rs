//! Each entry's git state in a folder: `git status` of the repository the folder is in, read
//! with a time limit and kept for a few seconds.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use ut_plugin_kit::command::Program;

const ASK_WITHIN: Duration = Duration::from_secs(3);
/// How long a folder's states are kept before git is asked again.
const KEPT_FOR: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum State {
    Ignored,
    Untracked,
    Changed,
    Added,
}

impl State {
    pub fn letter(self) -> &'static str {
        match self {
            Self::Ignored => "!",
            Self::Untracked => "?",
            Self::Changed => "M",
            Self::Added => "A",
        }
    }

    /// For agents.
    pub fn word(self) -> &'static str {
        match self {
            Self::Ignored => "ignored",
            Self::Untracked => "untracked",
            Self::Changed => "changed",
            Self::Added => "added",
        }
    }

    pub fn color(self) -> Option<&'static str> {
        match self {
            Self::Ignored => None,
            Self::Untracked | Self::Added => Some("green"),
            Self::Changed => Some("yellow"),
        }
    }
}

/// The states by entry name (the empty name: every entry, the folder being untracked or ignored
/// as a whole); empty outside a repository or when git is not there.
pub type States = BTreeMap<String, State>;

/// An entry's state.
pub fn of(states: &States, name: &str) -> Option<State> {
    states.get(name).or_else(|| states.get("")).copied()
}

pub struct Git {
    program: Option<Program>,
    kept: Mutex<Option<(PathBuf, Instant, States)>>,
}

impl Git {
    pub fn new(program: Option<Program>) -> Self {
        Self {
            program,
            kept: Mutex::new(None),
        }
    }

    pub fn states(&self, folder: &Path) -> States {
        let Some(program) = &self.program else {
            return States::new();
        };
        let mut kept = self
            .kept
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some((of, at, states)) = kept.as_ref()
            && of == folder
            && at.elapsed() < KEPT_FOR
        {
            return states.clone();
        }
        let states = read(program, folder).unwrap_or_default();
        *kept = Some((folder.to_path_buf(), Instant::now(), states.clone()));
        states
    }

    /// Forgets what was kept: something was changed here.
    pub fn forget(&self) {
        *self
            .kept
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
    }
}

fn read(program: &Program, folder: &Path) -> Option<States> {
    let at = folder.to_string_lossy();
    let prefix = program
        .run(
            &["-C", &at, "rev-parse", "--show-prefix"],
            None,
            &[],
            ASK_WITHIN,
        )
        .ok()
        .filter(|printed| printed.succeeded)?;
    let prefix = prefix.out.trim().to_owned();
    let status = program
        .run(
            &[
                // Asked in the background: never takes the index lock (a commit of yours at the
                // same time would fail) nor writes the index.
                "--no-optional-locks",
                "-C",
                &at,
                "status",
                "--porcelain=v1",
                "-z",
                "--ignored=matching",
                "--",
                ".",
            ],
            None,
            &[],
            ASK_WITHIN,
        )
        .ok()
        .filter(|printed| printed.succeeded)?;
    Some(parse(&status.out, &prefix))
}

/// `git status --porcelain=v1 -z` read into states of the entries of the folder at `prefix`
/// (relative to the repository, `/` after it, empty at the top). An entry holding changes
/// shows the strongest of them.
pub fn parse(out: &str, prefix: &str) -> States {
    let mut states = States::new();
    let mut parts = out.split('\0');
    while let Some(part) = parts.next() {
        if part.len() < 4 {
            continue;
        }
        let (code, path) = part.split_at(3);
        let mut code = code.chars();
        let (x, y) = (code.next().unwrap_or(' '), code.next().unwrap_or(' '));
        if matches!(x, 'R' | 'C') {
            // The name it came from follows.
            parts.next();
        }
        let state = match (x, y) {
            ('?', '?') => State::Untracked,
            ('!', '!') => State::Ignored,
            ('A', _) => State::Added,
            _ => State::Changed,
        };
        // The folder itself, or one above it, untracked or ignored as a whole: so is each entry.
        if path.ends_with('/') && prefix.starts_with(path) {
            if matches!(state, State::Untracked | State::Ignored) {
                states.insert(String::new(), state);
            }
            continue;
        }
        let Some(rest) = path.strip_prefix(prefix) else {
            continue;
        };
        let (name, below) = match rest.split_once('/') {
            Some((name, below)) => (name, !below.is_empty()),
            None => (rest, false),
        };
        if name.is_empty() {
            continue;
        }
        // Inside a folder: something added or untracked makes the folder changed; something
        // ignored says nothing of the folder.
        let state = match (below, state) {
            (true, State::Ignored) => continue,
            (true, State::Added | State::Untracked) => State::Changed,
            (_, state) => state,
        };
        let entry = states.entry(name.to_owned()).or_insert(state);
        if state > *entry {
            *entry = state;
        }
    }
    states
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn states_are_read_for_the_entries_of_the_folder() {
        let out = " M src/main.rs\0A  README.md\0?? notes/\0!! target/\0R  src/new.rs\0src/old.rs\0 M docs/a.md\0";
        let top = parse(out, "");
        assert_eq!(top.get("src"), Some(&State::Changed));
        assert_eq!(top.get("README.md"), Some(&State::Added));
        assert_eq!(top.get("notes"), Some(&State::Untracked));
        assert_eq!(top.get("target"), Some(&State::Ignored));
        assert_eq!(top.get("docs"), Some(&State::Changed));
        let src = parse(out, "src/");
        assert_eq!(src.get("main.rs"), Some(&State::Changed));
        assert_eq!(
            src.get("new.rs"),
            Some(&State::Changed),
            "a rename's new name"
        );
        assert!(!src.contains_key("old.rs"), "its old name is not an entry");
        assert_eq!(src.len(), 2);
        let deep = parse("!! src/target/\0?? src/new.rs\0", "");
        assert_eq!(
            deep.get("src"),
            Some(&State::Changed),
            "an ignored folder inside says nothing of src"
        );
        let whole = parse("?? notes/\0", "notes/deep/");
        assert_eq!(
            of(&whole, "anything"),
            Some(State::Untracked),
            "inside a folder untracked whole"
        );
    }

    #[test]
    fn a_real_repository_is_read_when_git_is_there() {
        let Ok(git) = Program::from_setting(None, "git", "git") else {
            return;
        };
        let dir = tempfile::tempdir().expect("a folder");
        let root = dir.path();
        let run = |args: &[&str]| {
            let mut all = vec!["-C", root.to_str().expect("utf-8")];
            all.extend_from_slice(args);
            git.run(&all, None, &[], Duration::from_secs(20))
                .expect("ran")
        };
        run(&["init", "-q"]);
        std::fs::create_dir(root.join("sub")).expect("made");
        std::fs::write(root.join("sub/new.txt"), "x").expect("made");
        std::fs::write(root.join(".gitignore"), "out/\n").expect("made");
        std::fs::create_dir(root.join("out")).expect("made");
        std::fs::write(root.join("out/x"), "x").expect("made");
        let states = Git::new(Some(git.clone())).states(root);
        assert_eq!(states.get("sub"), Some(&State::Untracked), "{states:?}");
        assert_eq!(states.get("out"), Some(&State::Ignored), "{states:?}");
        let inside = Git::new(Some(git)).states(&root.join("sub"));
        assert_eq!(of(&inside, "new.txt"), Some(State::Untracked), "{inside:?}");
        let outside = tempfile::tempdir().expect("a folder");
        let none = Git::new(Program::from_setting(None, "git", "git").ok()).states(outside.path());
        assert!(none.is_empty() || std::env::var_os("GIT_DIR").is_some());
    }
}
