//! A folder edited as text, as mini.files does: the text made of a folder's entries, read back
//! into changes, and every change checked before any is done. Pure: nothing here touches a disk.
//!
//! The text: a first line `# FOLDER`, then one entry a line, `/NNN name` (`/` after a folder's
//! name). `/` is in no file's name, so a line starting with `/` and digits is an entry's, and
//! any other is new. A changed name is a rename (a `/` inside it moves the entry into a folder
//! under this one); a number gone is a deletion (to the trash); a line without a number is a new
//! file, or a folder when it ends with `/`.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use unicode_normalization::UnicodeNormalization as _;

/// The most entries a folder is edited with.
pub const EDIT_MOST: usize = 2000;
/// The longest name NTFS, APFS and ext4 take (in their own units).
pub const NAME_MOST: usize = 255;

/// An entry as the edit lists it: its name and whether it is a folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listed {
    pub name: String,
    pub folder: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Change {
    /// `from` (a name in the folder) to `to` (a path under it, `/` between parts).
    Rename {
        from: String,
        to: String,
    },
    /// A new file, or a folder (with the folders above it).
    Make {
        path: String,
        folder: bool,
    },
    Trash {
        name: String,
    },
}

/// Why an edit is refused: the line (from 1, as the person sees it) and what is wrong.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    /// The first line is not `# FOLDER` of the folder the edit was made for.
    OtherFolder,
    NumberTwice {
        line: usize,
    },
    NumberUnknown {
        line: usize,
    },
    EmptyName {
        line: usize,
    },
    /// `.` or `..` as a part, or a path that starts outside the folder.
    Leaves {
        line: usize,
    },
    /// A character the system refuses in a name, or a name it keeps for itself.
    BadName {
        line: usize,
        name: String,
    },
    /// Two entries would have this name.
    Twice {
        name: String,
    },
    /// It would go into a folder this same edit deletes or renames.
    IntoChanged {
        line: usize,
        name: String,
    },
    /// It would go under `file`, which is a file when the edit is done.
    UnderFile {
        line: usize,
        file: String,
    },
}

/// A name that reads back as itself from a line: no control character (a line break would split
/// it), no space at either end (a line is trimmed).
pub fn writable(name: &str) -> bool {
    !name.chars().any(char::is_control) && name.trim() == name
}

/// The text of a folder's edit.
pub fn text_of(folder: &str, entries: &[Listed]) -> String {
    let width = width(entries.len());
    let mut text = format!("# {folder}\n");
    for (at, entry) in entries.iter().enumerate() {
        let _ = writeln!(
            text,
            "/{:0width$} {}{}",
            at + 1,
            entry.name,
            if entry.folder { "/" } else { "" }
        );
    }
    text
}

fn width(count: usize) -> usize {
    count.to_string().len().max(3)
}

/// How names compare on this system: Windows and macOS (by default) do not tell case apart, and
/// macOS (APFS) does not tell the Unicode forms of one name apart (`é` as one character or two).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rules {
    pub windows: bool,
    pub case_blind: bool,
    pub form_blind: bool,
}

impl Rules {
    pub fn here() -> Self {
        Self {
            windows: cfg!(windows),
            case_blind: cfg!(any(windows, target_os = "macos")),
            form_blind: cfg!(target_os = "macos"),
        }
    }

    /// What two names that are one name on this system have alike.
    pub fn key(self, name: &str) -> String {
        let name: String = if self.form_blind {
            name.nfc().collect()
        } else {
            name.to_owned()
        };
        if self.case_blind {
            name.to_lowercase()
        } else {
            name
        }
    }

    /// Whether `a` and `b` are one name on this system.
    pub fn same(self, a: &str, b: &str) -> bool {
        self.key(a) == self.key(b)
    }
}

/// Reads an edit back into changes, in the order they are done: deletions (so a name trashed is
/// free for a rename), renames, then new entries. `folder` is the header the edit was made with;
/// `entries` what it listed, in order; `unlisted` the names in the folder it did not list (hidden
/// ones), which no change may take.
pub fn plan(
    text: &str,
    folder: &str,
    entries: &[Listed],
    unlisted: &[String],
    rules: Rules,
) -> Result<Vec<Change>, Refusal> {
    let mut lines = text.lines().enumerate();
    match lines.next() {
        Some((_, first)) if first.trim_end().strip_prefix("# ") == Some(folder) => {}
        _ => return Err(Refusal::OtherFolder),
    }
    let mut seen: BTreeMap<usize, (usize, String)> = BTreeMap::new();
    let mut made: Vec<(usize, String, bool)> = Vec::new();
    for (at, raw) in lines {
        let line = at + 1;
        let trimmed = raw.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if let Some((number, name)) = numbered(trimmed) {
            if number == 0 || number > entries.len() {
                return Err(Refusal::NumberUnknown { line });
            }
            if seen.contains_key(&number) {
                return Err(Refusal::NumberTwice { line });
            }
            let name = name.trim().trim_end_matches('/').to_owned();
            check_path(&name, line, rules)?;
            seen.insert(number, (line, name));
        } else {
            let folder = trimmed.ends_with('/');
            let name = trimmed.trim_end_matches('/').to_owned();
            check_path(&name, line, rules)?;
            made.push((line, name, folder));
        }
    }

    let mut renames = Vec::new();
    let mut trashed = Vec::new();
    // Where each entry ends: its old name kept, its new path, or nowhere.
    let mut ends: Vec<(usize, String)> = Vec::new();
    let mut moved_away = BTreeSet::new();
    for (at, entry) in entries.iter().enumerate() {
        match seen.get(&(at + 1)) {
            Some((line, name)) if *name == entry.name => ends.push((*line, name.clone())),
            Some((line, name)) => {
                renames.push((*line, entry.name.clone(), name.clone()));
                moved_away.insert(rules.key(&entry.name));
                ends.push((*line, name.clone()));
            }
            None => {
                trashed.push(entry.name.clone());
                moved_away.insert(rules.key(&entry.name));
            }
        }
    }
    for (line, path, _) in &made {
        ends.push((*line, path.clone()));
    }

    // Nothing goes into a folder this edit deletes or renames (it would go with it, or into a
    // new folder of the old name, by the order the changes are done in).
    for (line, path) in renames
        .iter()
        .map(|(line, _, to)| (*line, to))
        .chain(made.iter().map(|(line, path, _)| (*line, path)))
    {
        if let Some((first, _)) = path.split_once('/')
            && moved_away.contains(&rules.key(first))
        {
            return Err(Refusal::IntoChanged {
                line,
                name: path.clone(),
            });
        }
    }

    // Nothing goes under a name that is a file when the edit is done: a listed file kept or
    // renamed, or a new file.
    let files: BTreeSet<String> = entries
        .iter()
        .enumerate()
        .filter(|(_, entry)| !entry.folder)
        .filter_map(|(at, _)| seen.get(&(at + 1)).map(|(_, name)| rules.key(name)))
        .chain(
            made.iter()
                .filter(|(_, _, folder)| !folder)
                .map(|(_, path, _)| rules.key(path)),
        )
        .collect();
    under_no_file(&ends, &files, rules)?;

    // No two entries end with one name; a new folder's parents count once.
    let mut taken: BTreeMap<String, String> = unlisted
        .iter()
        .map(|name| (rules.key(name), name.clone()))
        .collect();
    for (_, path) in &ends {
        if taken.insert(rules.key(path), path.clone()).is_some() {
            return Err(Refusal::Twice { name: path.clone() });
        }
    }

    let mut changes: Vec<Change> = trashed
        .into_iter()
        .map(|name| Change::Trash { name })
        .collect();
    changes.extend(
        renames
            .into_iter()
            .map(|(_, from, to)| Change::Rename { from, to }),
    );
    changes.extend(
        made.into_iter()
            .map(|(_, path, folder)| Change::Make { path, folder }),
    );
    Ok(changes)
}

/// Refuses the first path (with its line) that has a parent in `files` (names as `Rules::key`).
fn under_no_file(
    ends: &[(usize, String)],
    files: &BTreeSet<String>,
    rules: Rules,
) -> Result<(), Refusal> {
    for (line, path) in ends {
        let mut parents = path.match_indices('/').map(|(at, _)| &path[..at]);
        if let Some(file) = parents.find(|parent| files.contains(&rules.key(parent))) {
            return Err(Refusal::UnderFile {
                line: *line,
                file: file.to_owned(),
            });
        }
    }
    Ok(())
}

/// `/NNN name`: the number and the rest.
fn numbered(line: &str) -> Option<(usize, &str)> {
    let rest = line.strip_prefix('/')?;
    let digits = rest.len() - rest.trim_start_matches(|c: char| c.is_ascii_digit()).len();
    if digits == 0 {
        return None;
    }
    let (number, name) = rest.split_at(digits);
    // `/002` alone is entry 2 with its name taken away (a name never starts with `/`).
    if !name.is_empty() && !name.starts_with([' ', '\t']) {
        return None;
    }
    Some((number.parse().ok()?, name))
}

/// A path under the folder: parts between `/`, none empty, `.`, `..` or refused by the system.
fn check_path(path: &str, line: usize, rules: Rules) -> Result<(), Refusal> {
    if path.is_empty() {
        return Err(Refusal::EmptyName { line });
    }
    if path.starts_with('/') || (rules.windows && looks_absolute(path)) {
        return Err(Refusal::Leaves { line });
    }
    for part in path.split('/') {
        if part.is_empty() {
            return Err(Refusal::EmptyName { line });
        }
        if part == "." || part == ".." {
            return Err(Refusal::Leaves { line });
        }
        if !allowed(part, rules) {
            return Err(Refusal::BadName {
                line,
                name: part.to_owned(),
            });
        }
    }
    Ok(())
}

fn looks_absolute(path: &str) -> bool {
    let bytes = path.as_bytes();
    path.starts_with('\\')
        || (bytes.len() >= 2 && bytes[1] == b':' && bytes[0].is_ascii_alphabetic())
}

/// A name the system takes: no control character anywhere; at most [`NAME_MOST`] units, as the
/// system counts them (UTF-16 on Windows, bytes elsewhere); on Windows none of `<>:"\|?*`, no
/// trailing dot or space, and none of the device names.
pub fn allowed(name: &str, rules: Rules) -> bool {
    if name.chars().any(char::is_control) {
        return false;
    }
    let units = if rules.windows {
        name.encode_utf16().count()
    } else {
        name.len()
    };
    if units > NAME_MOST {
        return false;
    }
    if !rules.windows {
        return true;
    }
    if name.chars().any(|c| "<>:\"\\|?*".contains(c)) || name.ends_with(['.', ' ']) {
        return false;
    }
    let stem = name
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_uppercase();
    let device = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || ((stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.len() == 4
            && stem.as_bytes()[3].is_ascii_digit()
            && stem.as_bytes()[3] != b'0');
    !device
}

/// The changes in words, one a line, for the question asked before they are done.
pub fn listed(changes: &[Change], words: (&str, &str, &str)) -> Vec<String> {
    let (rename, make, trash) = words;
    changes
        .iter()
        .map(|change| match change {
            Change::Rename { from, to } => format!("{rename} {from} → {to}"),
            Change::Make { path, folder } => {
                format!("{make} {path}{}", if *folder { "/" } else { "" })
            }
            Change::Trash { name } => format!("{trash} {name}"),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const UNIX: Rules = Rules {
        windows: false,
        case_blind: false,
        form_blind: false,
    };
    const MACOS: Rules = Rules {
        windows: false,
        case_blind: true,
        form_blind: true,
    };
    const WINDOWS: Rules = Rules {
        windows: true,
        case_blind: true,
        form_blind: false,
    };

    fn listed_entries() -> Vec<Listed> {
        [
            ("docs", true),
            ("a.txt", false),
            ("b.txt", false),
            ("notes.md", false),
        ]
        .iter()
        .map(|(name, folder)| Listed {
            name: (*name).into(),
            folder: *folder,
        })
        .collect()
    }

    fn base() -> String {
        text_of("~/p", &listed_entries())
    }

    #[test]
    fn nothing_goes_under_a_file() {
        for (added, line) in [
            ("x\nx/y.txt\n", 7),
            ("x/y.txt\nx\n", 6),
            ("notes.md/y.txt\n", 6),
            ("new/a\nnew/a/b\n", 7),
        ] {
            let text = format!("{}{added}", base());
            assert!(
                matches!(
                    plan(&text, "~/p", &listed_entries(), &[], UNIX),
                    Err(Refusal::UnderFile { line: at, .. }) if at == line
                ),
                "{added:?}: {:?}",
                plan(&text, "~/p", &listed_entries(), &[], UNIX)
            );
        }
        let renamed = base().replace("/003 b.txt", "/003 a.txt/b.txt");
        assert!(matches!(
            plan(&renamed, "~/p", &listed_entries(), &[], UNIX),
            Err(Refusal::UnderFile { .. })
        ));
        // Into a listed folder, a new folder, or one a new path makes: fine.
        let fine = format!("{}docs/new.md\nnew/\nnew/a.md\nmore/deep/c.md\n", base());
        assert!(plan(&fine, "~/p", &listed_entries(), &[], UNIX).is_ok());
    }

    #[test]
    fn the_text_lists_each_entry_with_its_number_and_reads_back_to_nothing() {
        assert_eq!(
            base(),
            "# ~/p\n/001 docs/\n/002 a.txt\n/003 b.txt\n/004 notes.md\n"
        );
        assert_eq!(
            plan(&base(), "~/p", &listed_entries(), &[], UNIX),
            Ok(vec![])
        );
        let many: Vec<Listed> = (0..1200)
            .map(|n| Listed {
                name: format!("f{n}"),
                folder: false,
            })
            .collect();
        assert!(
            text_of("x", &many).contains("\n/0001 f0\n"),
            "the width holds them all"
        );
    }

    #[test]
    fn a_changed_name_renames_a_gone_line_trashes_and_a_new_line_makes() {
        let text = "# ~/p\n/001 docs/\n/002 renamed.txt\n/004 notes/2026.md\n\nnew.txt\narchive/old/\n2026 report.txt\n";
        let changes = plan(text, "~/p", &listed_entries(), &[], UNIX).expect("planned");
        assert_eq!(
            changes,
            vec![
                Change::Trash {
                    name: "b.txt".into()
                },
                Change::Rename {
                    from: "a.txt".into(),
                    to: "renamed.txt".into()
                },
                Change::Rename {
                    from: "notes.md".into(),
                    to: "notes/2026.md".into()
                },
                Change::Make {
                    path: "new.txt".into(),
                    folder: false
                },
                Change::Make {
                    path: "archive/old".into(),
                    folder: true
                },
                Change::Make {
                    path: "2026 report.txt".into(),
                    folder: false
                },
            ],
            "the trash, renames, then new entries; a name starting with digits is new"
        );
        let words = listed(&changes, ("rename", "new", "trash"));
        assert_eq!(words[1], "rename a.txt → renamed.txt");
        assert_eq!(words[4], "new archive/old/");
        let freed = plan(
            "# ~/p\n/001 docs/\n/002 b.txt\n/004 notes.md\n",
            "~/p",
            &listed_entries(),
            &[],
            UNIX,
        )
        .expect("a trashed name is free for a rename");
        assert_eq!(
            freed,
            vec![
                Change::Trash {
                    name: "b.txt".into()
                },
                Change::Rename {
                    from: "a.txt".into(),
                    to: "b.txt".into()
                },
            ]
        );
    }

    #[test]
    fn names_may_swap_and_a_folder_keeps_its_kind() {
        let text = "# ~/p\n/001 docs\n/002 b.txt\n/003 a.txt\n/004 notes.md\n";
        assert_eq!(
            plan(text, "~/p", &listed_entries(), &[], UNIX),
            Ok(vec![
                Change::Rename {
                    from: "a.txt".into(),
                    to: "b.txt".into()
                },
                Change::Rename {
                    from: "b.txt".into(),
                    to: "a.txt".into()
                },
            ]),
            "a swap is two renames (done through a temporary name); docs without / is kept"
        );
    }

    #[test]
    fn every_wrong_edit_is_refused_with_its_line() {
        let entries = listed_entries();
        let refused =
            |text: &str, rules| plan(text, "~/p", &entries, &[], rules).expect_err("refused");
        assert_eq!(refused("# ~/q\n", UNIX), Refusal::OtherFolder);
        assert_eq!(
            refused("/001 docs/\n", UNIX),
            Refusal::OtherFolder,
            "no header"
        );
        assert_eq!(
            refused("# ~/p\n/002 a\n/002 b\n", UNIX),
            Refusal::NumberTwice { line: 3 }
        );
        assert_eq!(
            refused("# ~/p\n/009 x\n", UNIX),
            Refusal::NumberUnknown { line: 2 }
        );
        assert_eq!(
            refused("# ~/p\n/000 x\n", UNIX),
            Refusal::NumberUnknown { line: 2 }
        );
        assert_eq!(
            refused("# ~/p\n/002 \n", UNIX),
            Refusal::EmptyName { line: 2 }
        );
        assert_eq!(
            refused("# ~/p\n/002x\n", UNIX),
            Refusal::Leaves { line: 2 },
            "not a number: a new name starting with /"
        );
        assert_eq!(
            refused("# ~/p\n/002 ../up\n", UNIX),
            Refusal::Leaves { line: 2 }
        );
        assert_eq!(refused("# ~/p\nx/./y\n", UNIX), Refusal::Leaves { line: 2 });
        assert_eq!(
            refused("# ~/p\na//b\n", UNIX),
            Refusal::EmptyName { line: 2 }
        );
        assert_eq!(
            refused("# ~/p\nC:\\x\n", WINDOWS),
            Refusal::Leaves { line: 2 }
        );
        assert_eq!(
            refused("# ~/p\nwhat?.txt\n", WINDOWS),
            Refusal::BadName {
                line: 2,
                name: "what?.txt".into()
            }
        );
        assert_eq!(
            refused("# ~/p\nnul.txt\n", WINDOWS),
            Refusal::BadName {
                line: 2,
                name: "nul.txt".into()
            }
        );
        assert_eq!(
            refused("# ~/p\ntrailing.\n", WINDOWS),
            Refusal::BadName {
                line: 2,
                name: "trailing.".into()
            }
        );
        assert!(
            plan(
                "# ~/p\n/001 docs/\n/002 a.txt\n/003 b.txt\n/004 notes.md\nwhat?.txt\n",
                "~/p",
                &entries,
                &[],
                UNIX
            )
            .is_ok(),
            "? is fine on Unix"
        );
    }

    #[test]
    fn names_that_meet_or_go_into_changed_folders_are_refused() {
        let entries = listed_entries();
        let refused =
            |text: &str, rules| plan(text, "~/p", &entries, &[], rules).expect_err("refused");
        assert_eq!(
            refused(
                "# ~/p\n/001 docs/\n/002 a.txt\n/003 b.txt\n/004 notes.md\na.txt\n",
                UNIX
            ),
            Refusal::Twice {
                name: "a.txt".into()
            },
            "a new name taken by an entry kept"
        );
        assert_eq!(
            refused(
                "# ~/p\n/001 docs/\n/002 A.TXT\n/003 a.txt\n/004 notes.md\n",
                WINDOWS
            ),
            Refusal::Twice {
                name: "a.txt".into()
            },
            "case left out where the system leaves it out"
        );
        assert!(
            plan(
                "# ~/p\n/001 docs/\n/002 A.TXT\n/003 a.txt\n/004 notes.md\n",
                "~/p",
                &entries,
                &[],
                UNIX
            )
            .is_ok(),
            "case counts on Linux"
        );
        assert_eq!(
            refused("# ~/p\n/002 a.txt\n/003 docs/b.txt\n/004 notes.md\n", UNIX),
            Refusal::IntoChanged {
                line: 3,
                name: "docs/b.txt".into()
            },
            "into a folder this edit trashes"
        );
        assert_eq!(
            refused(
                "# ~/p\n/001 papers/\n/002 a.txt\n/003 b.txt\n/004 notes.md\ndocs/x/\n",
                UNIX
            ),
            Refusal::IntoChanged {
                line: 6,
                name: "docs/x".into()
            },
            "into a folder this edit renames"
        );
    }

    #[test]
    fn macos_takes_either_unicode_form_of_a_name_as_one() {
        let entries = [Listed {
            name: "cafe\u{301}.txt".into(),
            folder: false,
        }];
        let text = "# ~/p\n/001 cafe\u{301}.txt\ncaf\u{e9}.txt\n";
        assert_eq!(
            plan(text, "~/p", &entries, &[], MACOS),
            Err(Refusal::Twice {
                name: "caf\u{e9}.txt".into()
            })
        );
        assert!(
            plan(text, "~/p", &entries, &[], UNIX).is_ok(),
            "two names on Linux"
        );
        assert!(MACOS.same("CAFE\u{301}", "caf\u{e9}"));
        assert!(
            !WINDOWS.same("cafe\u{301}", "caf\u{e9}"),
            "NTFS keeps the forms apart"
        );
        // A rename to the other form alone is a rename (as a case change is).
        let renamed = "# ~/p\n/001 caf\u{e9}.txt\n";
        assert_eq!(
            plan(renamed, "~/p", &entries, &[], MACOS),
            Ok(vec![Change::Rename {
                from: "cafe\u{301}.txt".into(),
                to: "caf\u{e9}.txt".into()
            }])
        );
    }

    #[test]
    fn a_name_not_listed_is_taken_all_the_same() {
        let hidden = [".env".to_owned()];
        let text = format!("{}.env\n", base());
        assert_eq!(
            plan(&text, "~/p", &listed_entries(), &hidden, UNIX),
            Err(Refusal::Twice {
                name: ".env".into()
            })
        );
        let renamed = base().replace("/002 a.txt", "/002 .ENV");
        assert!(
            plan(&renamed, "~/p", &listed_entries(), &hidden, UNIX).is_ok(),
            "case counts on Linux"
        );
        assert_eq!(
            plan(&renamed, "~/p", &listed_entries(), &hidden, WINDOWS),
            Err(Refusal::Twice {
                name: ".ENV".into()
            })
        );
    }

    #[test]
    fn names_that_cannot_be_a_line_are_told() {
        assert!(writable("report 2026.txt") && writable("#notes"));
        assert!(
            !writable("two\nlines")
                && !writable(" lead")
                && !writable("trail ")
                && !writable("tab\t")
        );
    }

    #[test]
    fn device_names_and_controls() {
        for bad in ["CON", "com1.txt", "LPT9", "a\u{7}b"] {
            assert!(!allowed(bad, WINDOWS), "{bad}");
        }
        for fine in ["COM0", "console", "com10", "a b.txt"] {
            assert!(allowed(fine, WINDOWS), "{fine}");
        }
        assert!(!allowed("a\nb", UNIX));
    }

    #[test]
    fn a_name_longer_than_the_system_takes_is_refused_before_anything_is_done() {
        let longest = "a".repeat(NAME_MOST);
        assert!(allowed(&longest, UNIX) && allowed(&longest, WINDOWS));
        let over = "a".repeat(NAME_MOST + 1);
        assert!(!allowed(&over, UNIX) && !allowed(&over, WINDOWS));
        // 200 `é`: 400 bytes (too long for ext4 and APFS), 200 UTF-16 units (fine for NTFS).
        let accented = "\u{e9}".repeat(200);
        assert!(!allowed(&accented, UNIX) && allowed(&accented, WINDOWS));
        let text = format!("{}{over}\n", base());
        let refused = plan(&text, "~/p", &listed_entries(), &[], UNIX).expect_err("too long");
        assert!(matches!(refused, Refusal::BadName { .. }), "{refused:?}");
        let nested = format!("{}new/{over}/x.txt\n", base());
        assert!(matches!(
            plan(&nested, "~/p", &listed_entries(), &[], UNIX),
            Err(Refusal::BadName { .. })
        ));
    }
}
