//! A JSON file in the plugin's folder: read back as it was written, or as nothing when it is
//! absent or unreadable (a plugin starts again from Feishu, GitHub or the feeds, not from an
//! error), and written whole or not at all. One that is there but cannot be read as what it should
//! hold is moved aside first, so the next write does not put an end to what it held.

use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result};
use serde::Serialize;
use serde::de::DeserializeOwned;

/// What `path` holds; the default when it is absent or not what `T` reads.
///
/// A file that is there but is not what `T` reads (damaged by a hand or the disk: [`save`] never
/// leaves half of one) is moved aside to `<name>.unreadable-<ms>-<process>` and said on standard
/// error, which UnifyTerm keeps in its log. One that cannot be read at all (held by another
/// program a moment, not allowed) stays where it is: it may be whole.
#[must_use]
pub fn load<T: DeserializeOwned + Default>(path: &Path) -> T {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == ErrorKind::NotFound => return T::default(),
        Err(error) => {
            eprintln!("reading {}: {error}; starting without it", path.display());
            return T::default();
        }
    };
    match serde_json::from_slice(&bytes) {
        Ok(value) => value,
        Err(error) => {
            set_aside(path, &error);
            T::default()
        }
    }
}

/// Moves an unreadable `path` aside, and says where.
fn set_aside(path: &Path, why: &serde_json::Error) {
    let aside = aside_of(path);
    match std::fs::rename(path, &aside) {
        Ok(()) => eprintln!(
            "{} could not be read ({why}); kept as {}, starting without it",
            path.display(),
            aside.display()
        ),
        // Another run of the plugin moved it first.
        Err(error) if error.kind() == ErrorKind::NotFound => {}
        Err(error) => eprintln!(
            "{} could not be read ({why}), nor moved aside ({error}); starting without it",
            path.display()
        ),
    }
}

/// `<name>.unreadable-<ms>-<process>`, beside `path`.
fn aside_of(path: &Path) -> PathBuf {
    let ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_millis());
    let mut name = path.as_os_str().to_owned();
    name.push(format!(".unreadable-{ms}-{}", std::process::id()));
    PathBuf::from(name)
}

/// Writes `value` to `path` as JSON, whole or not at all ([`write_whole`]).
pub fn save<T: Serialize>(path: &Path, value: &T) -> Result<()> {
    write_whole(path, &serde_json::to_vec(value)?)
}

/// Writes `bytes` to `path`: to a file beside it first, then put in its place, so a reader never
/// sees half of it. The file beside is named for this run and this write, so two runs, or two
/// threads of one run, writing the same file never share it: the last one put in place stays.
pub fn write_whole(path: &Path, bytes: &[u8]) -> Result<()> {
    static WRITES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder).with_context(|| format!("making {}", folder.display()))?;
    }
    let write = WRITES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let mut beside = path.as_os_str().to_owned();
    beside.push(format!(".{}.{write}.new", std::process::id()));
    let beside = std::path::PathBuf::from(beside);
    let written = std::fs::write(&beside, bytes)
        .with_context(|| format!("writing {}", beside.display()))
        .and_then(|()| {
            std::fs::rename(&beside, path).with_context(|| format!("replacing {}", path.display()))
        });
    if written.is_err() {
        // Not left behind: the file in place is as it was.
        let _ = std::fs::remove_file(&beside);
    }
    written
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    fn names_in(folder: &Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(folder)
            .expect("listed")
            .map(|entry| {
                entry
                    .expect("entry")
                    .file_name()
                    .to_string_lossy()
                    .into_owned()
            })
            .collect();
        names.sort();
        names
    }

    #[test]
    fn what_is_written_is_read_back_and_nothing_else_breaks_it() {
        let folder = tempfile::tempdir().expect("a folder");
        let path = folder.path().join("deep").join("state.json");
        let absent: BTreeMap<String, u32> = load(&path);
        assert!(absent.is_empty());
        assert!(
            !path.parent().expect("folder").exists(),
            "absent: nothing made"
        );
        let mut kept = BTreeMap::new();
        kept.insert("a".to_owned(), 1_u32);
        save(&path, &kept).expect("written");
        assert_eq!(load::<BTreeMap<String, u32>>(&path), kept);
        assert_eq!(
            names_in(path.parent().expect("folder")),
            ["state.json"],
            "nothing left beside it"
        );
    }

    #[test]
    fn a_file_that_cannot_be_read_is_kept_aside_not_written_over() {
        let folder = tempfile::tempdir().expect("a folder");
        let path = folder.path().join("state.json");
        for damaged in [&b"{half"[..], b"", br#"{"a": "not a number"}"#] {
            std::fs::write(&path, damaged).expect("damaged");
            assert!(
                load::<BTreeMap<String, u32>>(&path).is_empty(),
                "unreadable: nothing"
            );
            assert!(!path.exists(), "moved, so a save does not write over it");
            let aside: Vec<String> = names_in(folder.path());
            assert_eq!(aside.len(), 1, "{aside:?}");
            let name = &aside[0];
            assert!(
                name.starts_with("state.json.unreadable-")
                    && name.ends_with(&format!("-{}", std::process::id())),
                "{name}"
            );
            assert_eq!(
                std::fs::read(folder.path().join(name)).expect("kept"),
                damaged,
                "kept as it was"
            );
            std::fs::remove_file(folder.path().join(name)).expect("removed");
        }

        // Saved again and read: as before, and nothing moved.
        let mut kept = BTreeMap::new();
        kept.insert("b".to_owned(), 2_u32);
        save(&path, &kept).expect("written");
        assert_eq!(load::<BTreeMap<String, u32>>(&path), kept);
        assert_eq!(names_in(folder.path()), ["state.json"]);
    }

    #[test]
    fn a_write_that_cannot_be_put_in_place_leaves_nothing_beside() {
        // A folder holding a file where the file should be: no rename onto it, on any system.
        let folder = tempfile::tempdir().expect("a folder");
        let path = folder.path().join("state.json");
        std::fs::create_dir(&path).expect("a folder in its place");
        std::fs::write(path.join("inside"), b"x").expect("written");
        assert!(save(&path, &BTreeMap::from([("a".to_owned(), 1_u32)])).is_err());
        assert_eq!(names_in(folder.path()), ["state.json"], "no .new left");
        assert!(path.join("inside").exists(), "what was there, as it was");
    }

    #[test]
    fn threads_of_one_run_writing_the_same_file_leave_it_whole() {
        // Each thread writes its own map, many times: what is in place is always one whole map.
        let folder = tempfile::tempdir().expect("a folder");
        let path = folder.path().join("state.json");
        let threads: Vec<_> = (0..8_u32)
            .map(|thread| {
                let path = path.clone();
                std::thread::spawn(move || {
                    let kept: BTreeMap<String, String> = (0..200)
                        .map(|n| (format!("{thread}-{n}"), "x".repeat(64)))
                        .collect();
                    (0..50).filter(|_| save(&path, &kept).is_err()).count()
                })
            })
            .collect();
        let failed: usize = threads
            .into_iter()
            .map(|thread| thread.join().expect("joined"))
            .sum();
        assert_eq!(failed, 0, "every write put in place");
        let read: BTreeMap<String, String> =
            serde_json::from_slice(&std::fs::read(&path).expect("read")).expect("whole JSON");
        assert_eq!(read.len(), 200);
        let first = read
            .keys()
            .next()
            .expect("a key")
            .split('-')
            .next()
            .map(str::to_owned);
        assert!(
            read.keys()
                .all(|key| key.split('-').next().map(str::to_owned) == first),
            "one thread's map"
        );
        assert_eq!(names_in(folder.path()), ["state.json"], "no .new left");
    }

    #[test]
    fn a_folder_where_the_file_should_be_is_left_as_it_is() {
        // Not a file the plugin can read at all (as one held by another program): not moved.
        let folder = tempfile::tempdir().expect("a folder");
        let path = folder.path().join("state.json");
        std::fs::create_dir(&path).expect("a folder in its place");
        assert!(load::<BTreeMap<String, u32>>(&path).is_empty());
        assert!(path.is_dir(), "left where it is");
        assert_eq!(names_in(folder.path()), ["state.json"]);
    }
}
