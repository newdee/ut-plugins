//! Doing changes on the disk: an edit's changes in their order, copies, moves, and the trash.
//! Each stops at the first failure and says what was done before it.

use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result, bail};

use crate::edit::{Change, Rules};

/// What a run of changes did: those done (as their index), and the first failure.
#[derive(Debug, Default)]
pub struct Done {
    pub done: usize,
    pub failed: Option<(usize, String)>,
}

/// Does an edit's changes in `folder`, in their order (the trash, renames, new entries).
/// Renames whose new name another rename frees are done through a temporary name first, so
/// names can swap; when one fails, those still under a temporary name get their names back.
pub fn apply(folder: &Path, changes: &[Change], trash: impl Fn(&[PathBuf]) -> Result<()>) -> Done {
    let mut done = Done::default();
    // A folder removed since the edit is not made again by a new entry's missing parents.
    if !changes.is_empty() && !folder.is_dir() {
        done.failed = Some((0, format!("{}: not a folder", folder.display())));
        return done;
    }
    let renames: Vec<(usize, &str, &str)> = changes
        .iter()
        .enumerate()
        .filter_map(|(at, change)| match change {
            Change::Rename { from, to } => Some((at, from.as_str(), to.as_str())),
            _ => None,
        })
        .collect();
    let freed: Vec<&str> = renames.iter().map(|(_, from, _)| *from).collect();
    let through_temporary = renames
        .iter()
        .any(|(_, _, to)| freed.iter().any(|from| same_name(from, to)));
    let mut renames_done = false;
    for (at, change) in changes.iter().enumerate() {
        let result = match change {
            Change::Rename { .. } if renames_done => continue,
            Change::Rename { .. } => {
                renames_done = true;
                match rename_all(folder, &renames, through_temporary) {
                    Ok(()) => {
                        done.done += renames.len();
                        continue;
                    }
                    Err((count, at, why)) => {
                        done.done += count;
                        done.failed = Some((at, why));
                        return done;
                    }
                }
            }
            Change::Make { path, folder: true } => {
                std::fs::create_dir_all(folder.join(path)).with_context(|| path.clone())
            }
            Change::Make {
                path,
                folder: false,
            } => make_file(&folder.join(path)).with_context(|| path.clone()),
            Change::Trash { name } => trash(&[folder.join(name)]).with_context(|| name.clone()),
        };
        if let Err(error) = result {
            done.failed = Some((at, format!("{error:#}")));
            return done;
        }
        done.done += 1;
    }
    done
}

/// Every rename; on a failure, how many were done, the change that failed and why.
fn rename_all(
    folder: &Path,
    renames: &[(usize, &str, &str)],
    through_temporary: bool,
) -> std::result::Result<(), (usize, usize, String)> {
    // (change, where it is now, its name before, its name to be)
    let mut moving: Vec<(usize, PathBuf, &str, &str)> = Vec::new();
    for (at, from, to) in renames {
        let source = folder.join(from);
        if !through_temporary {
            moving.push((*at, source, from, to));
            continue;
        }
        let temporary = folder.join(format!(".files-renaming-{}-{at}", std::process::id()));
        if let Err(error) = std::fs::rename(&source, &temporary) {
            give_back(folder, &moving);
            return Err((0, *at, format!("{from}: {error}")));
        }
        moving.push((*at, temporary, from, to));
    }
    for (done, (at, source, _, to)) in moving.iter().enumerate() {
        let target = folder.join(to);
        let result = (|| -> Result<()> {
            if let Some(parent) = target.parent() {
                std::fs::create_dir_all(parent)?;
            }
            if target.symlink_metadata().is_ok() && !same_file_case_changed(source, &target) {
                bail!("{to} is there already");
            }
            std::fs::rename(source, &target)?;
            Ok(())
        })();
        if let Err(error) = result {
            if through_temporary {
                give_back(folder, &moving[done..]);
            }
            return Err((done, *at, format!("{to}: {error:#}")));
        }
    }
    Ok(())
}

/// Entries still under a temporary name get their names back (as far as they can).
fn give_back(folder: &Path, moving: &[(usize, PathBuf, &str, &str)]) {
    for (_, temporary, from, _) in moving {
        let _ = std::fs::rename(temporary, folder.join(from));
    }
}
/// Names compared as the system compares them (one rule, the edit's).
fn same_name(a: &str, b: &str) -> bool {
    Rules::here().same(a, b)
}

/// `target` exists only because it is `source` written another way (case on Windows and macOS,
/// the Unicode form on macOS).
fn same_file_case_changed(source: &Path, target: &Path) -> bool {
    source.parent() == target.parent()
        && source
            .file_name()
            .zip(target.file_name())
            .is_some_and(|(a, b)| same_name(&a.to_string_lossy(), &b.to_string_lossy()))
}

/// A new empty file; never over one there.
fn make_file(path: &Path) -> Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)?;
    Ok(())
}

/// What to do when a copy's or a move's name is taken in the folder it goes to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Taken {
    Skip,
    /// Keep both: `name 2.ext`, `name 3.ext`, …
    Both,
    /// The one there goes to the trash first.
    Replace,
}

/// What a copy or move of many did: done, skipped, and the first failure.
#[derive(Debug, Default)]
pub struct Moved {
    pub done: Vec<PathBuf>,
    pub skipped: Vec<PathBuf>,
    pub failed: Option<String>,
}

/// Copies (or moves) `sources` into `into`.
pub fn copy_or_move(
    sources: &[PathBuf],
    into: &Path,
    taken: Taken,
    moving: bool,
    trash: impl Fn(&[PathBuf]) -> Result<()>,
) -> Moved {
    let mut moved = Moved::default();
    if !into.is_dir() {
        moved.failed = Some(format!("{}: not a folder", into.display()));
        return moved;
    }
    // Compared as the entries they name, not as written: `x/..`, another case, a linked folder.
    let into_real = real(into);
    for source in sources {
        let Some(name) = source.file_name() else {
            continue;
        };
        let mut target = into.join(name);
        let source_real = source
            .parent()
            .map_or_else(|| source.clone(), |parent| real(parent).join(name));
        if into_real.starts_with(&source_real) {
            moved.failed = Some(format!("{}: into itself", source.display()));
            return moved;
        }
        if into_real.join(name) == source_real && taken != Taken::Both {
            moved.skipped.push(source.clone());
            continue;
        }
        if target.symlink_metadata().is_ok() {
            match taken {
                Taken::Skip => {
                    moved.skipped.push(source.clone());
                    continue;
                }
                Taken::Both => target = free_name(into, &name.to_string_lossy()),
                Taken::Replace => {
                    if let Err(error) = trash(std::slice::from_ref(&target)) {
                        moved.failed = Some(format!("{}: {error:#}", target.display()));
                        return moved;
                    }
                }
            }
        }
        let result = if moving {
            move_one(source, &target)
        } else {
            copy_one(source, &target)
        };
        if let Err(error) = result {
            moved.failed = Some(format!("{}: {error:#}", source.display()));
            return moved;
        }
        moved.done.push(target);
    }
    moved
}

/// The folder `path` is, as the system names it (`..` gone, its case, links followed); as written
/// when it cannot be read.
fn real(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

/// `name 2.ext`, `name 3.ext`, … the first not there.
pub fn free_name(folder: &Path, name: &str) -> PathBuf {
    let (stem, ext) = match name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() => (stem, format!(".{ext}")),
        _ => (name, String::new()),
    };
    (2..=u32::MAX)
        .map(|n| folder.join(format!("{stem} {n}{ext}")))
        .find(|path| path.symlink_metadata().is_err())
        .unwrap_or_else(|| folder.join(name))
}

fn move_one(source: &Path, target: &Path) -> Result<()> {
    match std::fs::rename(source, target) {
        Ok(()) => return Ok(()),
        // Another disk: copied whole below, then the source removed (it was copied, so not
        // trashed).
        Err(error) if error.kind() == std::io::ErrorKind::CrossesDevices => {}
        // Anything else (a file another program holds, no right): nothing done, said.
        Err(error) => return Err(error.into()),
    }
    copy_one(source, target)?;
    let meta = std::fs::symlink_metadata(source)?;
    if meta.is_dir() {
        std::fs::remove_dir_all(source)?;
    } else {
        std::fs::remove_file(source)?;
    }
    Ok(())
}

/// A file, or a folder with all under it. A link is copied as a link (as `cp -R` does), so a link
/// to a folder is never walked into; where the system will not make one (Windows without the
/// right), a link to a file is copied as the file, and a link to a folder stops the copy.
fn copy_one(source: &Path, target: &Path) -> Result<()> {
    if target.symlink_metadata().is_ok() {
        bail!("{} is there already", target.display());
    }
    let meta = std::fs::symlink_metadata(source)?;
    if meta.file_type().is_symlink() {
        return copy_link(source, target);
    }
    if meta.is_dir() {
        std::fs::create_dir(target)?;
        for entry in std::fs::read_dir(source)? {
            let entry = entry?;
            copy_one(&entry.path(), &target.join(entry.file_name()))?;
        }
        return Ok(());
    }
    std::fs::copy(source, target)?;
    Ok(())
}

#[cfg(unix)]
fn copy_link(source: &Path, target: &Path) -> Result<()> {
    std::os::unix::fs::symlink(std::fs::read_link(source)?, target)?;
    Ok(())
}

#[cfg(windows)]
fn copy_link(source: &Path, target: &Path) -> Result<()> {
    let points_to = std::fs::read_link(source)?;
    let to_folder = std::fs::metadata(source).is_ok_and(|meta| meta.is_dir());
    let made = if to_folder {
        std::os::windows::fs::symlink_dir(&points_to, target)
    } else {
        std::os::windows::fs::symlink_file(&points_to, target)
    };
    match made {
        Ok(()) => Ok(()),
        Err(_) if !to_folder => {
            std::fs::copy(source, target)?;
            Ok(())
        }
        Err(error) => bail!(
            "{}: a link to a folder could not be made: {error}",
            source.display()
        ),
    }
}
/// The system's trash. trash's words for a system's refusal carry its inner fields
/// (`Os { code: …, description: … }`): the system's description is said instead.
pub fn to_trash(paths: &[PathBuf]) -> Result<()> {
    trash::delete_all(paths).map_err(|error| match error {
        trash::Error::Os { description, .. } => anyhow::anyhow!("{description}"),
        other => anyhow::anyhow!("{other}"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A trash for tests: a folder the files are moved into.
    fn test_trash(bin: &Path) -> impl Fn(&[PathBuf]) -> Result<()> + '_ {
        move |paths: &[PathBuf]| {
            for path in paths {
                let name = path.file_name().context("a name")?;
                std::fs::rename(path, bin.join(name))?;
            }
            Ok(())
        }
    }

    fn names(folder: &Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(folder)
            .expect("read")
            .map(|e| e.expect("entry").file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    /// A move to another disk copies, then removes the source. Runs where `FILES_TEST_OTHER_DISK`
    /// names a folder on a disk other than the temporary folder's.
    #[test]
    fn a_move_to_another_disk_copies_then_removes() {
        let Some(other) = std::env::var_os("FILES_TEST_OTHER_DISK") else {
            return;
        };
        let dir = tempfile::tempdir().expect("a folder");
        let into = tempfile::tempdir_in(other).expect("a folder on the other disk");
        let bin = tempfile::tempdir().expect("a bin");
        std::fs::create_dir_all(dir.path().join("tree/sub")).expect("made");
        std::fs::write(dir.path().join("tree/sub/a.txt"), "A").expect("made");
        std::fs::write(dir.path().join("b.txt"), "B").expect("made");
        let sources = [dir.path().join("tree"), dir.path().join("b.txt")];
        let moved = copy_or_move(
            &sources,
            into.path(),
            Taken::Skip,
            true,
            test_trash(bin.path()),
        );
        assert!(moved.failed.is_none(), "{moved:?}");
        assert_eq!(
            std::fs::read_to_string(into.path().join("tree/sub/a.txt")).expect("read"),
            "A"
        );
        assert_eq!(
            std::fs::read_to_string(into.path().join("b.txt")).expect("read"),
            "B"
        );
        assert_eq!(
            names(dir.path()),
            Vec::<String>::new(),
            "the sources removed"
        );
    }

    /// A file another program holds (shared for reading only): the move fails and leaves no copy.
    #[cfg(windows)]
    #[test]
    fn a_move_that_cannot_rename_on_one_disk_leaves_no_copy() {
        use std::os::windows::fs::OpenOptionsExt as _;
        const SHARE_READ: u32 = 1;
        let dir = tempfile::tempdir().expect("a folder");
        let bin = tempfile::tempdir().expect("a bin");
        let root = dir.path();
        std::fs::create_dir(root.join("into")).expect("made");
        std::fs::write(root.join("held.txt"), "x").expect("made");
        let held = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(SHARE_READ)
            .open(root.join("held.txt"))
            .expect("held");
        let moved = copy_or_move(
            &[root.join("held.txt")],
            &root.join("into"),
            Taken::Skip,
            true,
            test_trash(bin.path()),
        );
        drop(held);
        assert!(moved.failed.is_some(), "{moved:?}");
        assert_eq!(
            names(&root.join("into")),
            Vec::<String>::new(),
            "no copy left"
        );
        assert!(root.join("held.txt").is_file());
    }

    #[test]
    fn a_trash_that_fails_stops_everything_after_it() {
        let dir = tempfile::tempdir().expect("a folder");
        let root = dir.path();
        std::fs::write(root.join("gone.txt"), "x").expect("made");
        std::fs::write(root.join("a.txt"), "A").expect("made");
        let failing = |_: &[PathBuf]| -> Result<()> { anyhow::bail!("the trash said no") };
        let changes = vec![
            Change::Trash {
                name: "gone.txt".into(),
            },
            Change::Rename {
                from: "a.txt".into(),
                to: "b.txt".into(),
            },
            Change::Make {
                path: "new.txt".into(),
                folder: false,
            },
        ];
        let done = apply(root, &changes, failing);
        assert_eq!(done.done, 0);
        let (at, why) = done.failed.expect("failed");
        assert_eq!(at, 0);
        assert!(why.contains("the trash said no"), "{why}");
        assert_eq!(names(root), ["a.txt", "gone.txt"], "nothing after it done");
        // The folder removed: nothing done, the folder not made again.
        let removed = root.join("removed");
        let done = apply(&removed, &changes[2..], failing);
        assert_eq!((done.done, done.failed.map(|(at, _)| at)), (0, Some(0)));
        assert!(!removed.exists());
        // Replace with a trash that fails: the file there and the one copied both stay.
        std::fs::create_dir(root.join("into")).expect("made");
        std::fs::write(root.join("into/a.txt"), "old").expect("made");
        let moved = copy_or_move(
            &[root.join("a.txt")],
            &root.join("into"),
            Taken::Replace,
            true,
            failing,
        );
        assert!(moved.failed.expect("failed").contains("the trash said no"));
        assert_eq!(
            std::fs::read_to_string(root.join("into/a.txt")).expect("read"),
            "old"
        );
        assert_eq!(
            std::fs::read_to_string(root.join("a.txt")).expect("read"),
            "A"
        );
    }

    #[test]
    fn an_edit_renames_swaps_makes_and_trashes() {
        let dir = tempfile::tempdir().expect("a folder");
        let bin = tempfile::tempdir().expect("a bin");
        let root = dir.path();
        std::fs::write(root.join("a.txt"), "A").expect("made");
        std::fs::write(root.join("b.txt"), "B").expect("made");
        std::fs::write(root.join("old.md"), "old").expect("made");
        let changes = vec![
            Change::Rename {
                from: "a.txt".into(),
                to: "b.txt".into(),
            },
            Change::Rename {
                from: "b.txt".into(),
                to: "a.txt".into(),
            },
            Change::Make {
                path: "new/inner".into(),
                folder: true,
            },
            Change::Make {
                path: "note.txt".into(),
                folder: false,
            },
            Change::Trash {
                name: "old.md".into(),
            },
        ];
        let done = apply(root, &changes, test_trash(bin.path()));
        assert_eq!((done.done, done.failed), (5, None));
        assert_eq!(names(root), ["a.txt", "b.txt", "new", "note.txt"]);
        assert_eq!(
            std::fs::read_to_string(root.join("a.txt")).expect("read"),
            "B",
            "swapped"
        );
        assert!(root.join("new/inner").is_dir());
        assert_eq!(names(bin.path()), ["old.md"], "to the trash, not removed");
    }

    #[test]
    fn a_rename_into_a_new_folder_and_a_failure_stops_the_rest() {
        let dir = tempfile::tempdir().expect("a folder");
        let bin = tempfile::tempdir().expect("a bin");
        let root = dir.path();
        std::fs::write(root.join("n.md"), "n").expect("made");
        std::fs::write(root.join("taken.txt"), "t").expect("made");
        let done = apply(
            root,
            &[Change::Rename {
                from: "n.md".into(),
                to: "notes/2026.md".into(),
            }],
            test_trash(bin.path()),
        );
        assert_eq!((done.done, done.failed), (1, None));
        assert!(root.join("notes/2026.md").is_file());
        let done = apply(
            root,
            &[
                Change::Make {
                    path: "taken.txt".into(),
                    folder: false,
                },
                Change::Make {
                    path: "never.txt".into(),
                    folder: false,
                },
            ],
            test_trash(bin.path()),
        );
        assert_eq!(done.done, 0);
        assert!(done.failed.is_some_and(|(at, _)| at == 0));
        assert!(
            !root.join("never.txt").exists(),
            "nothing after the failure"
        );
        assert_eq!(
            std::fs::read_to_string(root.join("taken.txt")).expect("read"),
            "t",
            "never over a file"
        );
    }

    #[test]
    fn a_name_trashed_is_free_for_a_rename_and_a_failed_rename_gives_names_back() {
        let dir = tempfile::tempdir().expect("a folder");
        let bin = tempfile::tempdir().expect("a bin");
        let root = dir.path();
        for name in ["a.txt", "b.txt", "c.txt", "plain", "solid"] {
            std::fs::write(root.join(name), name).expect("made");
        }
        let done = apply(
            root,
            &[
                Change::Trash {
                    name: "b.txt".into(),
                },
                Change::Rename {
                    from: "a.txt".into(),
                    to: "b.txt".into(),
                },
            ],
            test_trash(bin.path()),
        );
        assert_eq!((done.done, done.failed), (2, None));
        assert_eq!(
            std::fs::read_to_string(root.join("b.txt")).expect("read"),
            "a.txt"
        );
        // A swap, then a rename into a "folder" that is a file not in the edit: the last fails.
        let done = apply(
            root,
            &[
                Change::Rename {
                    from: "b.txt".into(),
                    to: "c.txt".into(),
                },
                Change::Rename {
                    from: "c.txt".into(),
                    to: "b.txt".into(),
                },
                Change::Rename {
                    from: "plain".into(),
                    to: "solid/inner".into(),
                },
            ],
            test_trash(bin.path()),
        );
        assert_eq!(done.done, 2);
        assert_eq!(done.failed.map(|(at, _)| at), Some(2));
        assert_eq!(
            names(root),
            ["b.txt", "c.txt", "plain", "solid"],
            "no temporary name left"
        );
        assert_eq!(
            std::fs::read_to_string(root.join("plain")).expect("read"),
            "plain"
        );
    }
    #[test]
    fn the_same_folder_written_another_way_is_the_same() {
        let dir = tempfile::tempdir().expect("a folder");
        let bin = tempfile::tempdir().expect("a bin");
        let root = dir.path();
        std::fs::create_dir_all(root.join("docs/inner")).expect("made");
        std::fs::create_dir_all(root.join("other")).expect("made");
        std::fs::write(root.join("a.txt"), "keep me").expect("made");
        // The folder `a.txt` is in, written through `..`: nothing to do, nothing trashed.
        for moving in [false, true] {
            let moved = copy_or_move(
                &[root.join("a.txt")],
                &root.join("other").join(".."),
                Taken::Replace,
                moving,
                test_trash(bin.path()),
            );
            assert_eq!(moved.skipped, [root.join("a.txt")], "moving {moving}");
            assert!(moved.failed.is_none());
        }
        if cfg!(any(windows, target_os = "macos")) {
            let moved = copy_or_move(
                &[root.join("docs")],
                &root.join("DOCS").join("INNER"),
                Taken::Skip,
                false,
                test_trash(bin.path()),
            );
            assert!(
                moved.failed.expect("refused").ends_with("into itself"),
                "another case"
            );
        }
        assert_eq!(
            std::fs::read_to_string(root.join("a.txt")).expect("read"),
            "keep me"
        );
        assert_eq!(names(bin.path()), Vec::<String>::new(), "nothing trashed");
        // A folder into a folder under it, written through `..`: refused, nothing made.
        let refused = copy_or_move(
            &[root.join("docs")],
            &root.join("other").join("..").join("docs").join("inner"),
            Taken::Skip,
            false,
            test_trash(bin.path()),
        );
        assert!(refused.failed.expect("refused").ends_with("into itself"));
        assert_eq!(names(&root.join("docs/inner")), Vec::<String>::new());
    }

    #[test]
    fn copies_and_moves_skip_keep_both_or_replace() {
        let dir = tempfile::tempdir().expect("a folder");
        let bin = tempfile::tempdir().expect("a bin");
        let root = dir.path();
        std::fs::create_dir_all(root.join("src/sub")).expect("made");
        std::fs::create_dir_all(root.join("dst")).expect("made");
        std::fs::write(root.join("src/a.txt"), "new").expect("made");
        std::fs::write(root.join("src/sub/x"), "x").expect("made");
        std::fs::write(root.join("dst/a.txt"), "old").expect("made");
        let sources = [root.join("src/a.txt"), root.join("src/sub")];
        let copied = copy_or_move(
            &sources,
            &root.join("dst"),
            Taken::Skip,
            false,
            test_trash(bin.path()),
        );
        assert_eq!(
            (copied.done.len(), copied.skipped.len(), copied.failed),
            (1, 1, None)
        );
        assert!(root.join("dst/sub/x").is_file(), "a folder copied whole");
        let both = copy_or_move(
            &sources[..1],
            &root.join("dst"),
            Taken::Both,
            false,
            test_trash(bin.path()),
        );
        assert_eq!(both.done, [root.join("dst/a 2.txt")]);
        let replaced = copy_or_move(
            &sources[..1],
            &root.join("dst"),
            Taken::Replace,
            true,
            test_trash(bin.path()),
        );
        assert!(replaced.failed.is_none());
        assert_eq!(
            std::fs::read_to_string(root.join("dst/a.txt")).expect("read"),
            "new"
        );
        assert!(!root.join("src/a.txt").exists(), "moved");
        assert_eq!(names(bin.path()), ["a.txt"], "the old one to the trash");
        let into_itself = copy_or_move(
            &[root.join("dst")],
            &root.join("dst/sub"),
            Taken::Skip,
            true,
            test_trash(bin.path()),
        );
        assert!(
            into_itself
                .failed
                .is_some_and(|why| why.contains("into itself"))
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_link_is_copied_as_a_link_never_walked_into() {
        let dir = tempfile::tempdir().expect("a folder");
        let bin = tempfile::tempdir().expect("a bin");
        let root = dir.path();
        std::fs::create_dir_all(root.join("tree/real")).expect("made");
        std::fs::write(root.join("tree/real/x"), "x").expect("made");
        std::os::unix::fs::symlink("real", root.join("tree/link")).expect("linked");
        std::os::unix::fs::symlink("..", root.join("tree/real/loop")).expect("linked");
        std::fs::create_dir(root.join("into")).expect("made");
        let copied = copy_or_move(
            &[root.join("tree")],
            &root.join("into"),
            Taken::Skip,
            false,
            test_trash(bin.path()),
        );
        assert!(copied.failed.is_none(), "{:?}", copied.failed);
        let link = root.join("into/tree/link");
        assert!(
            link.symlink_metadata()
                .expect("there")
                .file_type()
                .is_symlink()
        );
        assert_eq!(
            std::fs::read_link(&link).expect("a link"),
            PathBuf::from("real")
        );
        assert!(
            root.join("into/tree/real/loop")
                .symlink_metadata()
                .expect("there")
                .file_type()
                .is_symlink()
        );
    }
    #[test]
    fn free_names_count_up() {
        let dir = tempfile::tempdir().expect("a folder");
        std::fs::write(dir.path().join("r.tar.gz"), "").expect("made");
        std::fs::write(dir.path().join("r.tar 2.gz"), "").expect("made");
        assert_eq!(
            free_name(dir.path(), "r.tar.gz"),
            dir.path().join("r.tar 3.gz")
        );
        assert_eq!(free_name(dir.path(), ".env"), dir.path().join(".env 2"));
        assert_eq!(
            free_name(dir.path(), "Makefile"),
            dir.path().join("Makefile 2")
        );
    }
}
