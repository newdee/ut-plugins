//! Finding under a folder, by name (`*` and `?`) or by content, bounded: for the window's
//! `found` view and the agents' `files_search`.

use std::io::{BufRead as _, BufReader, Read as _};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::listing::{self, Bounds};

/// Files over this are not read for content.
const CONTENT_MOST: u64 = 2 * 1024 * 1024;
/// A line found is cut to this many characters.
pub const LINE_MOST: usize = 300;
pub const LOOKED_MOST: usize = 20_000;
pub const WITHIN: Duration = Duration::from_secs(10);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum By {
    Name,
    Content,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hit {
    pub path: PathBuf,
    /// The line (from 1) and its text; none for a name.
    pub line: Option<(usize, String)>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Found {
    pub hits: Vec<Hit>,
    /// The walk or the hits stopped before the end.
    pub cut: bool,
    pub looked: usize,
}

/// Finds `words` under `folder` (hidden files only with `hidden`), at most `most` hits.
pub fn find(folder: &Path, words: &str, by: By, hidden: bool, most: usize) -> Found {
    let words_low = words.to_lowercase();
    let began = Instant::now();
    let mut found = Found::default();
    let bounds = Bounds {
        looked: LOOKED_MOST,
        within: WITHIN,
    };
    let walked = listing::walk(folder, hidden, bounds, |entry| {
        found.looked += 1;
        if found.hits.len() >= most || began.elapsed() > WITHIN {
            found.cut = true;
            return false;
        }
        match by {
            By::Name => {
                if matches(&entry.name.to_lowercase(), &words_low) {
                    found.hits.push(Hit {
                        path: entry.path.clone(),
                        line: None,
                    });
                }
            }
            By::Content => {
                if entry.size <= CONTENT_MOST {
                    for (number, text) in lines_with(&entry.path, &words_low) {
                        if found.hits.len() >= most {
                            found.cut = true;
                            break;
                        }
                        found.hits.push(Hit {
                            path: entry.path.clone(),
                            line: Some((number, text)),
                        });
                    }
                }
            }
        }
        false
    });
    found.cut |= walked.cut;
    found
}

/// A name matched by a pattern: `*` any run, `?` any one character; with neither, the name
/// holds the words.
pub fn matches(name: &str, pattern: &str) -> bool {
    if !pattern.contains(['*', '?']) {
        return name.contains(pattern);
    }
    let name: Vec<char> = name.chars().collect();
    let pattern: Vec<char> = pattern.chars().collect();
    // Iterative glob with one place to come back to after a `*`.
    let (mut n, mut p) = (0, 0);
    let mut back: Option<(usize, usize)> = None;
    while n < name.len() {
        if p < pattern.len() && (pattern[p] == '?' || pattern[p] == name[n]) {
            n += 1;
            p += 1;
        } else if p < pattern.len() && pattern[p] == '*' {
            back = Some((p, n));
            p += 1;
        } else if let Some((star, at)) = back {
            p = star + 1;
            n = at + 1;
            back = Some((star, at + 1));
        } else {
            return false;
        }
    }
    pattern[p..].iter().all(|c| *c == '*')
}

/// The lines of a text file holding `words` (lower case); none for a binary file.
/// The lines of `path` from `line - side` to `line + side` (numbered from 1), read as a search
/// reads (the first [`CONTENT_MOST`] bytes), so every line a search found has them; made safe, each
/// cut to [`LINE_MOST`] characters, its indent kept.
pub fn around(path: &Path, line: usize, side: usize) -> Vec<(usize, String)> {
    let Ok(file) = std::fs::File::open(path) else {
        return Vec::new();
    };
    let first = line.saturating_sub(side).max(1);
    let mut reader = BufReader::new(file.take(CONTENT_MOST));
    let mut lines = Vec::new();
    let mut bytes = Vec::new();
    for number in 1..=line + side {
        bytes.clear();
        match reader.read_until(b'\n', &mut bytes) {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }
        if number >= first {
            let text = String::from_utf8_lossy(&bytes);
            let shown = crate::preview::safe(text.trim_end_matches(['\n', '\r']));
            lines.push((number, shown.chars().take(LINE_MOST).collect()));
        }
    }
    lines
}

fn lines_with(path: &Path, words: &str) -> Vec<(usize, String)> {
    let Ok(file) = std::fs::File::open(path) else {
        return Vec::new();
    };
    let mut reader = BufReader::new(file);
    let mut lines = Vec::new();
    let mut bytes = Vec::new();
    let mut number = 0;
    loop {
        bytes.clear();
        match reader.read_until(b'\n', &mut bytes) {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }
        if bytes.contains(&0) {
            return Vec::new();
        }
        number += 1;
        let line = String::from_utf8_lossy(&bytes);
        if line.to_lowercase().contains(words) {
            let shown = crate::preview::safe(line.trim_end_matches(['\n', '\r']).trim());
            lines.push((number, ut_plugin_kit::text::shortened(&shown, LINE_MOST)));
        }
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn patterns_match_as_globs_and_plain_words_as_parts() {
        assert!(matches("report-q3.pdf", "*.pdf"));
        assert!(matches("report-q3.pdf", "report-q?.*"));
        assert!(!matches("report-q3.pdf", "*.md"));
        assert!(matches("report-q3.pdf", "q3"));
        assert!(matches("abcabc", "a*c*c"));
        assert!(!matches("abc", "a?"));
        assert!(matches("", "*"));
    }

    #[test]
    fn content_is_found_by_line_and_binary_files_are_left() {
        let dir = tempfile::tempdir().expect("a folder");
        std::fs::create_dir(dir.path().join("src")).expect("made");
        std::fs::write(
            dir.path().join("src/main.rs"),
            "fn main() {\n    serve(8080);\n}\n",
        )
        .expect("made");
        std::fs::write(dir.path().join("README.md"), "Port 8080 by default.\n").expect("made");
        std::fs::write(dir.path().join("blob.bin"), b"8080\x00\x01").expect("made");
        let found = find(dir.path(), "8080", By::Content, false, 100);
        let mut hits: Vec<(String, usize)> = found
            .hits
            .iter()
            .map(|hit| {
                (
                    hit.path
                        .file_name()
                        .expect("a name")
                        .to_string_lossy()
                        .into_owned(),
                    hit.line.as_ref().expect("a line").0,
                )
            })
            .collect();
        hits.sort();
        assert_eq!(
            hits,
            [("README.md".to_owned(), 1), ("main.rs".to_owned(), 2)]
        );
        assert!(!found.cut);
        let named = find(dir.path(), "*.RS", By::Name, false, 100);
        assert_eq!(named.hits.len(), 1, "case left out");
        let one = find(dir.path(), "8080", By::Content, false, 1);
        assert!(one.cut && one.hits.len() == 1);
    }
}
