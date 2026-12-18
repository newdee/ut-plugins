//! A saved file two runs of a plugin share: the window's and the web page's (`ut plugin serve`),
//! or the window's and the agents' (`ut mcp`). Each run reads the file each time it looks, and
//! changes it item by item under a lock, so neither run's change is lost to the other's copy
//! (`docs/design-web-mode.md`).
//!
//! The file itself is a [`state`] file: written whole or not at all, a damaged one set aside.
//! Readers take no lock (a write is a rename). A change takes `<file>.lock` (created beside it
//! and left there), reads the newest file, changes it, writes it, and lets go.
//!
//! No copy is kept between reads: a file's time, length and number do not tell that it changed
//! (two writes of the same length within one tick of the file system's clock look the same, and
//! Windows gives no file number here), and the files are small.

use std::fs::{File, OpenOptions, TryLockError};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use anyhow::{Result, bail};
use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::state;

/// How long a change waits for the other run's change before it gives up and says why.
pub const LOCK_WITHIN: Duration = Duration::from_secs(5);

/// How often a change waiting for the lock tries again.
const LOCK_AGAIN: Duration = Duration::from_millis(20);

/// A saved value of `T` in a file of the plugin's folder (in memory only without a folder:
/// UnifyTerm 0.10).
#[derive(Debug)]
pub struct Kept<T> {
    path: Option<PathBuf>,
    /// Without a folder: the value itself. With one: unused but for one change at a time within
    /// this run (the lock file keeps out the other runs).
    memory: Mutex<T>,
}

fn guard<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl<T: Serialize + DeserializeOwned + Default + Clone> Kept<T> {
    /// The value kept in `path`; none: in memory only.
    #[must_use]
    pub fn new(path: Option<PathBuf>) -> Self {
        Self {
            path,
            memory: Mutex::new(T::default()),
        }
    }

    /// The newest value: the file as it is now.
    pub fn get(&self) -> T {
        self.read(Clone::clone)
    }

    /// `look` at the newest value.
    pub fn read<R>(&self, look: impl FnOnce(&T) -> R) -> R {
        match &self.path {
            Some(path) => look(&state::load(path)),
            None => look(&guard(&self.memory)),
        }
    }

    /// Changes the value: the newest file read under the lock, `change` made to it, and written,
    /// so what another run changed meanwhile stays. Fails when the file cannot be written or the
    /// lock is not had within [`LOCK_WITHIN`]; then nothing is changed.
    pub fn change<R>(&self, change: impl FnOnce(&mut T) -> R) -> Result<R> {
        self.change_within(LOCK_WITHIN, change)
    }

    fn change_within<R>(&self, within: Duration, change: impl FnOnce(&mut T) -> R) -> Result<R> {
        let mut memory = guard(&self.memory);
        let Some(path) = &self.path else {
            return Ok(change(&mut memory));
        };
        let _lock = take_lock(path, within)?;
        let mut value: T = state::load(path);
        let made = change(&mut value);
        state::save(path, &value)?;
        Ok(made)
    }
}

/// `<path>.lock`, held until the file returned is dropped (also on a panic).
fn take_lock(path: &Path, within: Duration) -> Result<File> {
    let mut name = path.as_os_str().to_owned();
    name.push(".lock");
    let lock_path = PathBuf::from(name);
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder)?;
    }
    let file = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(&lock_path)?;
    let until = Instant::now() + within;
    loop {
        match file.try_lock() {
            Ok(()) => return Ok(file),
            Err(TryLockError::WouldBlock) if Instant::now() < until => {
                std::thread::sleep(LOCK_AGAIN);
            }
            Err(TryLockError::WouldBlock) => bail!(
                "{} is being changed by another run of the plugin for over {} s",
                path.display(),
                within.as_secs()
            ),
            Err(TryLockError::Error(error)) => {
                return Err(
                    anyhow::Error::new(error).context(format!("locking {}", lock_path.display()))
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::sync::Arc;

    use super::*;

    type Counts = BTreeMap<String, u32>;

    fn bump(kept: &Kept<Counts>, name: &str) {
        kept.change(|counts| *counts.entry(name.to_owned()).or_default() += 1)
            .expect("changed");
    }

    /// Two runs (two `Kept`, each with its own copy) change different items in turn: each sees the
    /// other's, and neither's is lost.
    #[test]
    fn two_runs_changing_in_turn_keep_both_changes() {
        let dir = tempfile::tempdir().expect("a folder");
        let path = dir.path().join("counts.json");
        let window = Kept::<Counts>::new(Some(path.clone()));
        let web = Kept::<Counts>::new(Some(path));
        assert_eq!(window.get(), Counts::new(), "nothing kept yet");
        bump(&window, "window");
        assert_eq!(web.get().get("window"), Some(&1), "the other's change read");
        bump(&web, "web");
        bump(&window, "window");
        let both = Counts::from([("web".to_owned(), 1), ("window".to_owned(), 2)]);
        assert_eq!(window.get(), both);
        assert_eq!(web.get(), both);
    }

    /// Two runs changing at once (threads, each with its own `Kept` and lock handle): every change
    /// of each is kept. Whole copies written back would lose some.
    #[test]
    fn two_runs_changing_at_once_lose_nothing() {
        const EACH: u32 = 60;
        let dir = tempfile::tempdir().expect("a folder");
        let path = dir.path().join("counts.json");
        let runs: Vec<_> = ["a", "b"]
            .into_iter()
            .map(|name| {
                let kept = Arc::new(Kept::<Counts>::new(Some(path.clone())));
                std::thread::spawn(move || {
                    for _ in 0..EACH {
                        bump(&kept, name);
                    }
                })
            })
            .collect();
        for run in runs {
            run.join().expect("ran");
        }
        let counts = Kept::<Counts>::new(Some(path)).get();
        assert_eq!(counts.get("a"), Some(&EACH), "{counts:?}");
        assert_eq!(counts.get("b"), Some(&EACH), "{counts:?}");
    }

    /// A file written beside the `Kept` (another run, a hand) is read again.
    #[test]
    fn a_file_changed_beside_is_read_again() {
        let dir = tempfile::tempdir().expect("a folder");
        let path = dir.path().join("counts.json");
        let kept = Kept::<Counts>::new(Some(path.clone()));
        bump(&kept, "a");
        state::save(&path, &Counts::from([("b".to_owned(), 7)])).expect("written");
        assert_eq!(kept.get(), Counts::from([("b".to_owned(), 7)]));
        assert_eq!(kept.read(Counts::len), 1);
        std::fs::remove_file(&path).expect("removed");
        assert_eq!(kept.get(), Counts::new(), "gone: nothing");
    }

    /// A change that leaves the file's time, length and number as they were (written in place
    /// within one tick of the clock) is still read: what was read before is not trusted.
    #[test]
    fn a_change_of_the_same_length_and_time_is_read() {
        let dir = tempfile::tempdir().expect("a folder");
        let path = dir.path().join("counts.json");
        let kept = Kept::<Counts>::new(Some(path.clone()));
        bump(&kept, "a");
        let modified = std::fs::metadata(&path)
            .and_then(|meta| meta.modified())
            .expect("a time");
        let before = std::fs::read(&path).expect("read");
        let after = serde_json::to_vec(&Counts::from([("a".to_owned(), 2)])).expect("JSON");
        assert_eq!(before.len(), after.len(), "the same length");
        let file = OpenOptions::new().write(true).open(&path).expect("opened");
        std::io::Write::write_all(&mut &file, &after).expect("written in place");
        file.set_modified(modified).expect("the time put back");
        drop(file);
        assert_eq!(kept.get(), Counts::from([("a".to_owned(), 2)]));
    }

    /// A change waits for the other run's lock, and gives up with a reason when it is held too
    /// long; nothing is changed then.
    #[test]
    fn a_held_lock_is_waited_for_then_given_up_with_a_reason() {
        let dir = tempfile::tempdir().expect("a folder");
        let path = dir.path().join("counts.json");
        let kept = Kept::<Counts>::new(Some(path.clone()));
        bump(&kept, "a");
        let held = take_lock(&path, LOCK_WITHIN).expect("held");
        let began = Instant::now();
        let refused = kept
            .change_within(Duration::from_millis(300), |counts| {
                counts.insert("b".to_owned(), 1);
            })
            .expect_err("held");
        assert!(began.elapsed() >= Duration::from_millis(300), "waited");
        assert!(
            refused.to_string().contains("being changed by another run"),
            "{refused}"
        );
        assert_eq!(kept.get(), Counts::from([("a".to_owned(), 1)]), "unchanged");
        // Let go meanwhile: the change waits for it, then goes on.
        let letting = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(200));
            drop(held);
        });
        bump(&kept, "b");
        letting.join().expect("let go");
        assert_eq!(kept.get().get("b"), Some(&1));
    }

    /// A change that panics lets go of the lock and writes nothing.
    #[test]
    fn a_change_that_panics_lets_go_and_writes_nothing() {
        let dir = tempfile::tempdir().expect("a folder");
        let path = dir.path().join("counts.json");
        let kept = Kept::<Counts>::new(Some(path.clone()));
        bump(&kept, "a");
        let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _ = kept.change(|counts| {
                counts.insert("b".to_owned(), 1);
                panic!("made up");
            });
        }));
        assert!(panicked.is_err());
        let began = Instant::now();
        bump(&kept, "c");
        assert!(began.elapsed() < Duration::from_secs(1), "not waited for");
        assert_eq!(
            Kept::<Counts>::new(Some(path)).get(),
            Counts::from([("a".to_owned(), 1), ("c".to_owned(), 1)])
        );
    }

    /// Without a folder: kept in memory, changed and read as with one.
    #[test]
    fn without_a_folder_it_is_kept_in_memory() {
        let kept = Kept::<Counts>::new(None);
        bump(&kept, "a");
        bump(&kept, "a");
        assert_eq!(kept.get(), Counts::from([("a".to_owned(), 2)]));
    }

    /// A damaged file is set aside as a [`state`] file is, and the change starts from nothing.
    #[test]
    fn a_damaged_file_is_set_aside_and_changed_from_nothing() {
        let dir = tempfile::tempdir().expect("a folder");
        let path = dir.path().join("counts.json");
        std::fs::write(&path, "{damaged").expect("written");
        let kept = Kept::<Counts>::new(Some(path.clone()));
        bump(&kept, "a");
        assert_eq!(kept.get(), Counts::from([("a".to_owned(), 1)]));
        let aside = std::fs::read_dir(dir.path())
            .expect("listed")
            .filter_map(Result::ok)
            .any(|entry| entry.file_name().to_string_lossy().contains(".unreadable-"));
        assert!(aside, "kept aside");
    }

    const CHILD: &str = "UT_KEPT_CHILD_FILE";
    const BY_PROCESS: u32 = 80;

    /// Run as a child by the next test only.
    #[test]
    #[ignore = "a child process of two_processes_changing_at_once_lose_nothing"]
    fn child_bumps() {
        let Some(path) = std::env::var_os(CHILD) else {
            return;
        };
        let kept = Kept::<Counts>::new(Some(PathBuf::from(path)));
        for _ in 0..BY_PROCESS {
            bump(&kept, "child");
        }
    }

    /// Two processes (this test and itself run again) change one file at once: both keep all.
    #[test]
    fn two_processes_changing_at_once_lose_nothing() {
        let dir = tempfile::tempdir().expect("a folder");
        let path = dir.path().join("counts.json");
        let mut child = std::process::Command::new(std::env::current_exe().expect("this test"))
            .args(["--ignored", "--exact", "kept::tests::child_bumps"])
            .env(CHILD, &path)
            .stdout(std::process::Stdio::null())
            .spawn()
            .expect("the child");
        let kept = Kept::<Counts>::new(Some(path.clone()));
        for _ in 0..BY_PROCESS {
            bump(&kept, "parent");
        }
        assert!(child.wait().expect("ended").success());
        let counts = Kept::<Counts>::new(Some(path)).get();
        assert_eq!(counts.get("parent"), Some(&BY_PROCESS), "{counts:?}");
        assert_eq!(counts.get("child"), Some(&BY_PROCESS), "{counts:?}");
    }
}
