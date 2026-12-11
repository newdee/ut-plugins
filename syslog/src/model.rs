//! What every system's reader gives: the sources of its log, the errors and warnings of the last
//! hours, and the lines asked for. A line is the log search plugins' [`Hit`].

use std::time::Instant;

use anyhow::Result;
use ut_logwin::{Hit, Level};

/// The most errors and warnings a read groups; more are cut, and said.
pub const TROUBLES_MOST: usize = 20_000;
/// The most sources listed.
pub const SOURCES_MOST: usize = 500;
/// The most lines one read gives.
pub const LINES_MOST: usize = 5000;
/// A message's characters at most.
pub const MESSAGE_MOST: usize = 16 * 1024;

/// A source of the log: a channel, a unit, an identifier, a process.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Source {
    /// What its lines' [`Hit::source`] holds.
    pub id: String,
    /// The row it is under (a Windows product); none: a top row.
    pub parent: Option<String>,
    /// What tells it apart in the system's own words (`channel`, `unit`, `identifier`, `process`).
    pub kind: &'static str,
    /// It cannot be read, and what would give the right.
    pub note: Option<String>,
    /// What the system says of it besides (a channel's size).
    pub fields: Vec<(String, String)>,
}

/// One read of a system: its sources, and its errors and warnings of the last `hours`, newest
/// first.
#[derive(Debug, Clone, Default)]
pub struct Read {
    pub sources: Vec<Source>,
    pub troubles: Vec<Hit>,
    /// There were more errors and warnings than [`TROUBLES_MOST`], or more sources than
    /// [`SOURCES_MOST`].
    pub cut: bool,
    /// What the system said of the whole read (the journal of others not readable).
    pub note: Option<String>,
}

/// Lines asked for: of `sources` (none: all), holding `text` (any case), from `from` to `to`
/// (milliseconds, both within), at least `least`, at most `most`, newest first.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Ask {
    /// The sources as listed; one named in a search but not listed has an empty `kind`.
    pub sources: Vec<Source>,
    pub text: String,
    pub from: i64,
    pub to: i64,
    pub least: Option<Level>,
    pub most: usize,
}

impl Ask {
    /// Whether `hit` holds the text asked for (any case) and is of the level asked for at least.
    #[must_use]
    pub fn keeps(&self, hit: &Hit) -> bool {
        let level_kept = match self.least {
            None => true,
            Some(least) => hit.level.is_some_and(|level| level >= least),
        };
        level_kept
            && (self.text.is_empty()
                || hit
                    .message
                    .to_lowercase()
                    .contains(&self.text.to_lowercase()))
            && hit.time >= self.from
            && hit.time <= self.to
    }
}

/// How one system's log is read.
pub trait System: Send + Sync {
    /// The hours a read looks back for errors and warnings.
    fn hours(&self) -> u32 {
        24
    }
    /// The sources, and the errors and warnings since `since` (milliseconds).
    fn read(&self, since: i64, until: Instant) -> Result<Read>;
    /// The lines `ask` asks for, newest first.
    fn lines(&self, ask: &Ask, until: Instant) -> Result<Vec<Hit>>;
    /// What the system says of a source when asked (a unit's state).
    fn details(&self, _source: &Source, _until: Instant) -> Vec<(String, String)> {
        Vec::new()
    }
}

/// `text` cut to [`MESSAGE_MOST`] characters, said with `…` when cut.
#[must_use]
pub fn capped_message(text: &str) -> String {
    if text.chars().count() <= MESSAGE_MOST {
        return text.to_owned();
    }
    let mut cut: String = text.chars().take(MESSAGE_MOST).collect();
    cut.push('…');
    cut
}

/// Keeps the newest `most` of `hits` (each newest first) merged.
#[must_use]
pub fn newest(mut hits: Vec<Hit>, most: usize) -> Vec<Hit> {
    hits.sort_by(|a, b| b.time.cmp(&a.time).then_with(|| b.id.cmp(&a.id)));
    hits.dedup_by(|a, b| a.id == b.id);
    hits.truncate(most);
    hits
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    fn hit(id: &str, time: i64, level: Option<Level>, message: &str) -> Hit {
        Hit {
            id: id.into(),
            time,
            level,
            source: "s".into(),
            source_field: String::new(),
            message: message.into(),
            origin: String::new(),
            fields: Value::Null,
        }
    }

    #[test]
    fn an_ask_keeps_its_text_level_and_time() {
        let ask = Ask {
            text: "DISK".into(),
            from: 10,
            to: 20,
            least: Some(Level::Warn),
            ..Ask::default()
        };
        assert!(ask.keeps(&hit("1", 15, Some(Level::Error), "the disk is full")));
        assert!(!ask.keeps(&hit("2", 15, Some(Level::Info), "the disk is full")));
        assert!(!ask.keeps(&hit("3", 15, None, "the disk is full")));
        assert!(!ask.keeps(&hit("4", 21, Some(Level::Error), "the disk is full")));
        assert!(!ask.keeps(&hit("5", 15, Some(Level::Error), "all fine")));
    }

    #[test]
    fn the_newest_are_kept_once() {
        let kept = newest(
            vec![
                hit("a", 1, None, ""),
                hit("b", 3, None, ""),
                hit("b", 3, None, ""),
                hit("c", 2, None, ""),
            ],
            2,
        );
        assert_eq!(
            kept.iter().map(|hit| hit.id.as_str()).collect::<Vec<_>>(),
            ["b", "c"]
        );
        assert_eq!(
            capped_message(&"x".repeat(MESSAGE_MOST + 1))
                .chars()
                .count(),
            MESSAGE_MOST + 1
        );
    }
}
