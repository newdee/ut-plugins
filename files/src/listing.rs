//! Reading a folder: its entries, which are hidden, and walking under it for the newest and the
//! largest files, bounded by count and time.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

/// The most entries a folder is shown with; the rest are counted.
pub const ROWS_MOST: usize = 5000;
/// Folders a walk under a folder never goes into.
const SKIPPED: [&str; 3] = [".git", "node_modules", "target"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Folder,
    File,
    /// A link whose target is gone or cannot be read.
    Broken,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    pub path: PathBuf,
    pub kind: Kind,
    /// A link (to a folder or a file, or broken).
    pub link: bool,
    pub size: u64,
    /// When it changed, in milliseconds.
    pub changed: Option<i64>,
    pub hidden: bool,
}

impl Entry {
    pub fn folder(&self) -> bool {
        self.kind == Kind::Folder
    }
}

/// A folder's entries: folders first, then the rest, each by name (case left out); hidden ones
/// only with `hidden`. At most [`ROWS_MOST`]; how many there were in all.
pub fn read(folder: &Path, hidden: bool) -> std::io::Result<(Vec<Entry>, usize)> {
    let mut entries: Vec<Entry> = std::fs::read_dir(folder)?
        .filter_map(Result::ok)
        .filter_map(|found| entry_of(&found.path(), found.file_name().to_string_lossy().as_ref()))
        .filter(|entry| hidden || !entry.hidden)
        .collect();
    sort(&mut entries);
    let all = entries.len();
    entries.truncate(ROWS_MOST);
    Ok((entries, all))
}

pub fn sort(entries: &mut [Entry]) {
    entries.sort_by(|a, b| {
        b.folder()
            .cmp(&a.folder())
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            .then_with(|| a.name.cmp(&b.name))
    });
}

/// One entry, as a link's target says (a broken link is still one); none when it cannot be
/// looked at at all.
pub fn entry_of(path: &Path, name: &str) -> Option<Entry> {
    let own = std::fs::symlink_metadata(path).ok()?;
    let link = own.file_type().is_symlink();
    let (kind, meta) = if link {
        match std::fs::metadata(path) {
            Ok(target) if target.is_dir() => (Kind::Folder, target),
            Ok(target) => (Kind::File, target),
            Err(_) => (Kind::Broken, own.clone()),
        }
    } else if own.is_dir() {
        (Kind::Folder, own.clone())
    } else {
        (Kind::File, own.clone())
    };
    Some(Entry {
        name: name.to_owned(),
        path: path.to_path_buf(),
        kind,
        link,
        size: if kind == Kind::File { meta.len() } else { 0 },
        changed: meta.modified().ok().and_then(millis),
        hidden: is_hidden(name, &own),
    })
}

pub fn millis(at: SystemTime) -> Option<i64> {
    let since = at.duration_since(SystemTime::UNIX_EPOCH).ok()?;
    i64::try_from(since.as_millis()).ok()
}

/// Hidden: a name starting with `.`, or (Windows) the hidden or system attribute, as Explorer.
#[cfg(windows)]
fn is_hidden(name: &str, meta: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt as _;
    const HIDDEN: u32 = 0x2;
    const SYSTEM: u32 = 0x4;
    name.starts_with('.') || meta.file_attributes() & (HIDDEN | SYSTEM) != 0
}

#[cfg(not(windows))]
fn is_hidden(name: &str, _meta: &std::fs::Metadata) -> bool {
    name.starts_with('.')
}

/// What a walk under a folder found, and whether it stopped before the end.
#[derive(Debug, Default)]
pub struct Walked {
    pub files: Vec<Entry>,
    pub cut: bool,
}

/// The bounds of a walk.
#[derive(Debug, Clone, Copy)]
pub struct Bounds {
    /// Files looked at, at most.
    pub looked: usize,
    pub within: Duration,
}

/// Every file under `folder` (links not followed; hidden folders and [`SKIPPED`] left out;
/// hidden files only with `hidden`), within `bounds`; `keep` says which are kept.
pub fn walk(
    folder: &Path,
    hidden: bool,
    bounds: Bounds,
    mut keep: impl FnMut(&Entry) -> bool,
) -> Walked {
    let began = Instant::now();
    let mut walked = Walked::default();
    let mut looked = 0;
    let mut waiting = vec![folder.to_path_buf()];
    while let Some(next) = waiting.pop() {
        let Ok(found) = std::fs::read_dir(&next) else {
            continue;
        };
        for found in found.filter_map(Result::ok) {
            if looked >= bounds.looked || began.elapsed() > bounds.within {
                walked.cut = true;
                return walked;
            }
            let name = found.file_name().to_string_lossy().into_owned();
            let Ok(kind) = found.file_type() else {
                continue;
            };
            if kind.is_dir() {
                let own = std::fs::symlink_metadata(found.path());
                let hidden_folder = own.as_ref().is_ok_and(|own| is_hidden(&name, own));
                if !hidden_folder && !SKIPPED.contains(&name.as_str()) {
                    waiting.push(found.path());
                }
                continue;
            }
            if !kind.is_file() {
                continue;
            }
            looked += 1;
            if let Some(entry) = entry_of(&found.path(), &name)
                && (hidden || !entry.hidden)
                && keep(&entry)
            {
                walked.files.push(entry);
            }
        }
    }
    walked
}

/// The newest (`by_size` false) or the largest files under `folder`, at most `most`.
pub fn ranked(folder: &Path, hidden: bool, by_size: bool, most: usize, bounds: Bounds) -> Walked {
    let mut walked = walk(folder, hidden, bounds, |_| true);
    if by_size {
        walked
            .files
            .sort_by(|a, b| b.size.cmp(&a.size).then_with(|| a.path.cmp(&b.path)));
    } else {
        walked
            .files
            .sort_by(|a, b| b.changed.cmp(&a.changed).then_with(|| a.path.cmp(&b.path)));
    }
    walked.files.truncate(most);
    walked
}

#[cfg(test)]
mod tests {
    use super::*;

    fn made() -> tempfile::TempDir {
        let dir = tempfile::tempdir().expect("a folder");
        let root = dir.path();
        std::fs::create_dir_all(root.join("b-folder/inner")).expect("made");
        std::fs::create_dir_all(root.join(".hidden-folder")).expect("made");
        std::fs::create_dir_all(root.join("node_modules/x")).expect("made");
        std::fs::write(root.join("a.txt"), "aaaa").expect("made");
        std::fs::write(root.join("C.md"), "c").expect("made");
        std::fs::write(root.join(".env"), "SECRET=1").expect("made");
        std::fs::write(root.join("b-folder/inner/deep.bin"), vec![0_u8; 100]).expect("made");
        std::fs::write(root.join(".hidden-folder/in.txt"), "x").expect("made");
        std::fs::write(root.join("node_modules/x/big.js"), vec![b'x'; 5000]).expect("made");
        dir
    }

    #[test]
    fn folders_come_first_then_names_case_left_out_and_hidden_only_when_asked() {
        let dir = made();
        let (shown, all) = read(dir.path(), false).expect("read");
        let names: Vec<&str> = shown.iter().map(|entry| entry.name.as_str()).collect();
        assert_eq!(names, ["b-folder", "node_modules", "a.txt", "C.md"]);
        assert_eq!(all, 4);
        assert_eq!(shown[2].size, 4);
        assert!(shown[0].folder() && shown[0].size == 0);
        let (with_hidden, _) = read(dir.path(), true).expect("read");
        let names: Vec<&str> = with_hidden
            .iter()
            .map(|entry| entry.name.as_str())
            .collect();
        assert_eq!(
            names,
            [
                ".hidden-folder",
                "b-folder",
                "node_modules",
                ".env",
                "a.txt",
                "C.md"
            ],
            "a dot sorts first, as ls -a"
        );
        assert!(
            with_hidden
                .iter()
                .find(|e| e.name == ".env")
                .expect("there")
                .hidden
        );
    }

    #[test]
    fn a_walk_skips_hidden_and_build_folders_and_ranks() {
        let dir = made();
        let bounds = Bounds {
            looked: 100,
            within: Duration::from_secs(5),
        };
        let largest = ranked(dir.path(), false, true, 10, bounds);
        let names: Vec<&str> = largest
            .files
            .iter()
            .map(|entry| entry.name.as_str())
            .collect();
        assert_eq!(
            names,
            ["deep.bin", "a.txt", "C.md"],
            "node_modules and hidden ones left"
        );
        assert!(!largest.cut);
        let with_hidden = ranked(dir.path(), true, true, 10, bounds);
        assert!(with_hidden.files.iter().any(|entry| entry.name == ".env"));
        assert!(
            !with_hidden.files.iter().any(|entry| entry.name == "in.txt"),
            "a hidden folder is never walked into"
        );
        let cut = ranked(
            dir.path(),
            false,
            true,
            10,
            Bounds {
                looked: 1,
                ..bounds
            },
        );
        assert!(cut.cut && cut.files.len() <= 1);
    }

    #[test]
    fn a_missing_folder_is_an_error() {
        let dir = made();
        assert!(read(&dir.path().join("gone"), false).is_err());
    }
}
