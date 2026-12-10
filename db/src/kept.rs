//! What the plugin keeps in its folder: the connections added in the window (`added.json`, names
//! of secrets, never values), which connections have writes on and as what (`writes.json`), and
//! the statements run (`history.jsonl`, a line each, appended).

use std::collections::BTreeMap;
use std::io::{BufRead as _, Write as _};
use std::path::Path;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

pub const ADDED_FILE: &str = "added.json";
pub const WRITES_FILE: &str = "writes.json";
pub const HISTORY_FILE: &str = "history.jsonl";
/// Statements kept in the history.
pub const HISTORY_MOST: usize = 1000;
/// A statement's text kept in a history line (characters).
const HISTORY_SQL_MOST: usize = 4000;

/// A connection: added in the window, or named in the settings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Connection {
    pub name: String,
    pub engine: String,
    pub address: String,
    #[serde(default)]
    pub database: String,
    #[serde(default)]
    pub user: String,
    /// The name of UnifyTerm's secret holding the password.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub password_secret: Option<String>,
    /// The environment variable holding the password (connections from the settings).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub password_env: Option<String>,
    #[serde(default)]
    pub tls: String,
    /// Which keys the tree shows (Redis only): a SCAN pattern; empty is `*`.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub keys: String,
    #[serde(skip)]
    pub from_settings: bool,
}

/// What a connection is, for the writes switch: another address, database or user is another
/// database, and writes are off for it again.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Identity {
    pub engine: String,
    pub address: String,
    pub database: String,
    pub user: String,
}

impl Connection {
    pub fn identity(&self) -> Identity {
        Identity {
            engine: self.engine.clone(),
            address: self.address.clone(),
            database: self.database.clone(),
            user: self.user.clone(),
        }
    }
}

/// The connections with writes on, by name, with what each was when turned on.
pub type Writes = BTreeMap<String, Identity>;

/// Whether writes are on for `connection` as it is now.
pub fn writes_on(writes: &Writes, connection: &Connection) -> bool {
    writes
        .get(&connection.name)
        .is_some_and(|identity| *identity == connection.identity())
}

/// One statement run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ran {
    /// Milliseconds.
    pub at: i64,
    pub connection: String,
    pub sql: String,
    /// Rows read, or changed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rows: Option<u64>,
    /// Milliseconds it took.
    pub took: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// The agent that ran it; none for the person in the window.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<String>,
    /// Whether it was run as one that may change data.
    #[serde(default)]
    pub changing: bool,
}

/// Appends a line; when the file holds twice the most, keeps the newest [`HISTORY_MOST`].
pub fn append(path: &Path, ran: &Ran) -> Result<()> {
    let mut ran = ran.clone();
    if ran.sql.chars().count() > HISTORY_SQL_MOST {
        ran.sql = ran.sql.chars().take(HISTORY_SQL_MOST).collect();
    }
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder)?;
    }
    let mut line = serde_json::to_vec(&ran)?;
    line.push(b'\n');
    {
        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .with_context(|| format!("opening {}", path.display()))?;
        // One write a line: two runs appending at once do not mix their lines.
        file.write_all(&line)?;
    }
    let all = read(path, usize::MAX);
    if all.len() > HISTORY_MOST * 2 {
        let mut text = Vec::new();
        for ran in &all[all.len() - HISTORY_MOST..] {
            text.extend(serde_json::to_vec(ran)?);
            text.push(b'\n');
        }
        ut_plugin_kit::state::write_whole(path, &text)?;
    }
    Ok(())
}

/// The newest `most` statements, oldest first. Lines that cannot be read are left out.
pub fn read(path: &Path, most: usize) -> Vec<Ran> {
    let Ok(file) = std::fs::File::open(path) else {
        return Vec::new();
    };
    let all: Vec<Ran> = std::io::BufReader::new(file)
        .lines()
        .map_while(Result::ok)
        .filter_map(|line| serde_json::from_str(&line).ok())
        .collect();
    let skip = all.len().saturating_sub(most);
    all.into_iter().skip(skip).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ran(n: usize) -> Ran {
        Ran {
            at: i64::try_from(n).unwrap_or_default(),
            connection: "local".into(),
            sql: format!("SELECT {n}"),
            rows: Some(1),
            took: 2,
            error: None,
            by: None,
            changing: false,
        }
    }

    #[test]
    fn the_history_keeps_the_newest_and_skips_damaged_lines() {
        let dir = tempfile::tempdir().expect("a folder");
        let path = dir.path().join(HISTORY_FILE);
        assert_eq!(read(&path, 10), Vec::<Ran>::new());
        for n in 0..3 {
            append(&path, &ran(n)).expect("appended");
        }
        std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .expect("open")
            .write_all(b"{half\n")
            .expect("written");
        append(&path, &ran(3)).expect("appended");
        let read_back = read(&path, 2);
        assert_eq!(read_back, [ran(2), ran(3)]);
        for n in 4..=HISTORY_MOST * 2 {
            append(&path, &ran(n)).expect("appended");
        }
        let all = read(&path, usize::MAX);
        assert_eq!(all.len(), HISTORY_MOST);
        assert_eq!(all.last(), Some(&ran(HISTORY_MOST * 2)));
        let mut long = ran(0);
        long.sql = "x".repeat(HISTORY_SQL_MOST + 10);
        append(&path, &long).expect("appended");
        assert_eq!(read(&path, 1)[0].sql.len(), HISTORY_SQL_MOST);
    }

    #[test]
    fn writes_are_on_only_for_the_connection_as_it_was() {
        let connection = Connection {
            name: "shop".into(),
            engine: "postgres".into(),
            address: "db:5432".into(),
            database: "shop".into(),
            user: "app".into(),
            password_secret: None,
            password_env: None,
            tls: String::new(),
            keys: String::new(),
            from_settings: false,
        };
        let mut writes = Writes::new();
        assert!(!writes_on(&writes, &connection));
        writes.insert("shop".into(), connection.identity());
        assert!(writes_on(&writes, &connection));
        let mut moved = connection.clone();
        moved.database = "other".into();
        assert!(!writes_on(&writes, &moved));
    }
}
