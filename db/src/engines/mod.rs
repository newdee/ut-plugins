//! The engines behind one shape: connect, read the schema, run one statement read-only or in a
//! transaction, within a time. What the window and the tools show is made from these shapes only.

use std::time::Duration;

use anyhow::Result;
use serde::Serialize;

use crate::sql::Engine;

pub mod mysql;
pub mod postgres;
pub mod sqlite;

/// `most` as a SQL `LIMIT` every engine takes (PostgreSQL's is a 64-bit signed number).
fn limit(most: usize) -> u32 {
    u32::try_from(most)
        .unwrap_or(u32::MAX)
        .min(i32::MAX.unsigned_abs())
}

/// TCP keepalive for a server's connection: a link whose server is gone (the network down, the
/// machine off) fails after about idle + every × tries (25 s; on Windows, which sends 10 probes,
/// 60 s), instead of waiting for the system's default (2 hours). A statement that runs long is not
/// cut: the server's system answers the probes.
pub const KEEPALIVE_IDLE: Duration = Duration::from_secs(10);
pub const KEEPALIVE_EVERY: Duration = Duration::from_secs(5);
pub const KEEPALIVE_TRIES: u32 = 3;
/// The time of each call to a server outside a statement: the catalog, the version. (PostgreSQL's
/// sizes come from the catalog's page counts, which take no lock, so a table held by a long
/// `ALTER` does not stop the tree.)
pub const CATALOG_WITHIN: Duration = Duration::from_secs(5);
/// How long past its time a MySQL statement may run before the plugin stops it: the server's own
/// limit, where it has one, speaks first.
pub const KILL_AFTER: Duration = Duration::from_secs(1);

/// How TLS is used (design 4).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tls {
    /// None for this machine's addresses, verified for others.
    Auto,
    Verify,
    Off,
}

impl Tls {
    pub fn from_name(name: &str) -> Option<Self> {
        match name.trim().to_ascii_lowercase().as_str() {
            "" | "auto" => Some(Self::Auto),
            "verify" => Some(Self::Verify),
            "off" => Some(Self::Off),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Verify => "verify",
            Self::Off => "off",
        }
    }

    /// Whether TLS is used for `host`.
    pub fn used_for(self, host: &str) -> bool {
        match self {
            Self::Off => false,
            Self::Verify => true,
            Self::Auto => !is_this_machine(host),
        }
    }
}

/// `localhost`, a loopback address, or a socket path: this machine.
pub fn is_this_machine(host: &str) -> bool {
    let host = host.trim_start_matches('[').trim_end_matches(']');
    host.eq_ignore_ascii_case("localhost")
        || host.starts_with('/')
        || host
            .parse::<std::net::IpAddr>()
            .is_ok_and(|ip| ip.is_loopback())
}

/// Where and as whom to connect.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    pub engine: Engine,
    /// `host:port` (the port may be left out), or a SQLite file's path.
    pub address: String,
    pub database: String,
    pub user: String,
    pub password: Option<String>,
    pub tls: Tls,
}

impl Target {
    /// The host and port of a server's address (the engine's port when none is given).
    pub fn host_port(&self) -> Result<(String, u16)> {
        let default = match self.engine {
            Engine::Postgres => 5432,
            Engine::Mysql => 3306,
            Engine::Sqlite => anyhow::bail!("a SQLite database has no host"),
        };
        host_port(&self.address, default)
    }
}

/// `host`, `host:port`, `[v6]:port` or `v6`.
pub fn host_port(address: &str, default: u16) -> Result<(String, u16)> {
    let address = address.trim();
    if address.is_empty() {
        anyhow::bail!("no address");
    }
    if let Some(inner) = address.strip_prefix('[') {
        let (host, after) = inner
            .split_once(']')
            .ok_or_else(|| anyhow::anyhow!("no ] in {address}"))?;
        let port = match after.strip_prefix(':') {
            Some(port) => port.parse::<u16>()?,
            None if after.is_empty() => default,
            None => anyhow::bail!("not an address: {address}"),
        };
        return Ok((host.to_owned(), port));
    }
    match address.matches(':').count() {
        1 => {
            let (host, port) = address.split_once(':').unwrap_or((address, ""));
            let port = port.parse::<u16>()?;
            if host.is_empty() || port == 0 {
                anyhow::bail!("not an address: {address}");
            }
            Ok((host.to_owned(), port))
        }
        // No port, or an IPv6 address without brackets.
        _ => Ok((address.to_owned(), default)),
    }
}

/// Whether a statement may change data.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// In a read-only transaction (or a read-only database): the server refuses a write.
    ReadOnly,
    /// In a transaction, committed when it ends well.
    MayChange,
}

/// A table or a view.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Table {
    pub schema: String,
    pub name: String,
    pub view: bool,
    /// The server's estimate.
    pub rows: Option<i64>,
    pub bytes: Option<i64>,
    pub comment: String,
}

/// A column of a table.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Column {
    pub name: String,
    pub kind: String,
    pub nullable: bool,
    pub default: Option<String>,
    /// Its place in the primary key, from 1.
    pub key: Option<u32>,
}

/// An index of a table.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Index {
    pub name: String,
    pub columns: Vec<String>,
    pub unique: bool,
}

/// A foreign key of a table.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Foreign {
    pub columns: Vec<String>,
    pub table: String,
    pub to: Vec<String>,
}

/// One value of a result, as shown.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(untagged)]
pub enum Cell {
    Null,
    Number(String),
    Text(String),
    /// Bytes, kept to a bound by the engine.
    Bytes {
        bytes: usize,
        hex: String,
    },
}

impl Cell {
    /// Bytes as `\x` hex of at most `most` bytes, and how many there are.
    pub fn of_bytes(bytes: &[u8], most: usize) -> Self {
        use std::fmt::Write as _;
        let mut hex = String::with_capacity(2 + bytes.len().min(most) * 2);
        hex.push_str("\\x");
        for byte in bytes.iter().take(most) {
            let _ = write!(hex, "{byte:02x}");
        }
        Self::Bytes {
            bytes: bytes.len(),
            hex,
        }
    }

    /// As text, cut to `most` characters (`NULL` for null).
    pub fn shown(&self, most: usize) -> String {
        let whole = match self {
            Self::Null => return "NULL".to_owned(),
            Self::Number(text) | Self::Text(text) => text.as_str(),
            Self::Bytes { hex, .. } => hex.as_str(),
        };
        ut_plugin_kit::text::shortened(whole, most)
    }
}

/// A statement's result.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Answer {
    /// Name and type of each column.
    pub columns: Vec<(String, String)>,
    pub rows: Vec<Vec<Cell>>,
    /// Rows changed, for a statement that changes.
    pub affected: Option<u64>,
    /// More rows than were kept.
    pub more: bool,
}

/// Bounds of one statement.
#[derive(Debug, Clone, Copy)]
pub struct Bounds {
    pub rows: usize,
    /// Characters of a text value; bytes of a binary one.
    pub value: usize,
    pub within: Duration,
}

/// An open connection to one database.
pub trait Connection: Send {
    /// The server's name and version, as it says.
    fn version(&mut self) -> Result<String>;
    /// The schemas (PostgreSQL schemas, MySQL databases; SQLite `main`).
    fn schemas(&mut self) -> Result<Vec<String>>;
    /// At most `most` tables and views of `schema`, in name order (bounded at the server: a
    /// catalog may hold many more than are shown).
    fn tables(&mut self, schema: &str, most: usize) -> Result<Vec<Table>>;
    fn columns(&mut self, schema: &str, table: &str) -> Result<Vec<Column>>;
    fn indexes(&mut self, schema: &str, table: &str) -> Result<Vec<Index>>;
    fn foreign_keys(&mut self, schema: &str, table: &str) -> Result<Vec<Foreign>>;
    /// Runs one statement; text holding more than one is refused before anything runs.
    fn run(&mut self, sql: &str, mode: Mode, bounds: Bounds) -> Result<Answer>;
    /// Whether the link still works (asked after a failure: a broken one is opened again).
    fn alive(&mut self) -> bool {
        true
    }
    /// A table's name as a statement writes it (`schema.table`, each quoted).
    fn table_name(&self, schema: &str, table: &str) -> String;
}

/// Opens a connection. With `writes` off the whole session is read-only (design 5).
/// A schema's name and the tables read of it.
pub type SchemaTables = (String, Vec<Table>);

/// The tables of `schemas`, at most `most` in all, and whether any were left out. Each schema
/// first gets an equal share, so a large schema early in name order hides none of the later
/// ones; what the shares leave is then given, in order, to the schemas that had more.
pub fn tables_of(
    link: &mut dyn Connection,
    schemas: &[String],
    most: usize,
) -> Result<(Vec<SchemaTables>, bool)> {
    let share = most / schemas.len().max(1);
    let mut read = Vec::new();
    let mut more = Vec::new();
    for schema in schemas {
        let mut tables = link.tables(schema, share + 1)?;
        more.push(tables.len() > share);
        tables.truncate(share);
        read.push((schema.clone(), tables));
    }
    let mut left = most - read.iter().map(|(_, tables)| tables.len()).sum::<usize>();
    for ((schema, tables), more) in read.iter_mut().zip(more.iter_mut()) {
        if !*more || left == 0 {
            continue;
        }
        let room = tables.len() + left;
        let mut all = link.tables(schema, room + 1)?;
        *more = all.len() > room;
        all.truncate(room);
        left -= all.len() - tables.len();
        *tables = all;
    }
    Ok((read, more.contains(&true)))
}

pub fn connect(target: &Target, writes: bool, within: Duration) -> Result<Box<dyn Connection>> {
    Ok(match target.engine {
        Engine::Sqlite => Box::new(sqlite::Sqlite::open(target, writes)?),
        Engine::Postgres => Box::new(postgres::Postgres::open(target, writes, within)?),
        Engine::Mysql => Box::new(mysql::Mysql::open(target, writes, within)?),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Schemas of the given sizes; counts the tables asked for.
    struct Fake {
        sizes: Vec<(String, usize)>,
        asked: usize,
    }

    impl Connection for Fake {
        fn version(&mut self) -> Result<String> {
            Ok(String::new())
        }
        fn schemas(&mut self) -> Result<Vec<String>> {
            Ok(self.sizes.iter().map(|(name, _)| name.clone()).collect())
        }
        fn tables(&mut self, schema: &str, most: usize) -> Result<Vec<Table>> {
            let size = self
                .sizes
                .iter()
                .find(|(name, _)| name == schema)
                .map_or(0, |(_, n)| *n);
            let shown = size.min(most);
            self.asked += shown;
            Ok((0..shown)
                .map(|n| Table {
                    schema: schema.to_owned(),
                    name: format!("t{n:05}"),
                    view: false,
                    rows: None,
                    bytes: None,
                    comment: String::new(),
                })
                .collect())
        }
        fn columns(&mut self, _: &str, _: &str) -> Result<Vec<Column>> {
            Ok(Vec::new())
        }
        fn indexes(&mut self, _: &str, _: &str) -> Result<Vec<Index>> {
            Ok(Vec::new())
        }
        fn foreign_keys(&mut self, _: &str, _: &str) -> Result<Vec<Foreign>> {
            Ok(Vec::new())
        }
        fn run(&mut self, _: &str, _: Mode, _: Bounds) -> Result<Answer> {
            anyhow::bail!("not here")
        }
        fn table_name(&self, _: &str, table: &str) -> String {
            table.to_owned()
        }
    }

    fn shown(sizes: &[(&str, usize)], most: usize) -> (Vec<usize>, bool, usize) {
        let mut fake = Fake {
            sizes: sizes
                .iter()
                .map(|(name, n)| ((*name).to_owned(), *n))
                .collect(),
            asked: 0,
        };
        let names = fake.schemas().expect("schemas");
        let (read, cut) = tables_of(&mut fake, &names, most).expect("read");
        (
            read.iter().map(|(_, tables)| tables.len()).collect(),
            cut,
            fake.asked,
        )
    }

    #[test]
    fn every_schema_is_shown_and_the_rest_fills_the_room() {
        // A big schema first in name order hides none of the later ones.
        let (counts, cut, asked) = shown(&[("many", 100_000), ("public", 12)], 2000);
        assert_eq!((counts, cut), (vec![1988, 12], true));
        assert!(asked < 4000, "{asked}");
        // All fit: nothing cut, each read once.
        assert_eq!(
            shown(&[("a", 10), ("b", 20)], 2000),
            (vec![10, 20], false, 30)
        );
        // Exactly the room: not cut.
        assert_eq!(shown(&[("a", 1000), ("b", 1000)], 2000).0, vec![1000, 1000]);
        assert!(!shown(&[("a", 1000), ("b", 1000)], 2000).1);
        // Two big ones share; the order decides who gets what is left.
        assert_eq!(
            shown(&[("a", 5000), ("b", 5000), ("c", 1)], 2000).0,
            vec![1333, 666, 1]
        );
        // No schema.
        assert_eq!(shown(&[], 2000), (vec![], false, 0));
        // Room smaller than the schemas: some get none, the list says it is cut.
        let (counts, cut, _) = shown(&[("a", 5), ("b", 5), ("c", 5)], 2);
        assert_eq!(counts.iter().sum::<usize>(), 2);
        assert!(cut);
    }
    #[test]
    fn addresses_are_read_with_the_engine_s_port() {
        assert_eq!(
            host_port("db", 5432).expect("an address"),
            ("db".into(), 5432)
        );
        assert_eq!(
            host_port("db:6543", 5432).expect("an address"),
            ("db".into(), 6543)
        );
        assert_eq!(
            host_port("[::1]:3307", 3306).expect("an address"),
            ("::1".into(), 3307)
        );
        assert_eq!(
            host_port("[::1]", 3306).expect("an address"),
            ("::1".into(), 3306)
        );
        assert_eq!(
            host_port("::1", 3306).expect("an address"),
            ("::1".into(), 3306)
        );
        for bad in ["", "db:0", "db:x", ":5432", "[::1", "[::1]x"] {
            assert!(host_port(bad, 5432).is_err(), "{bad}");
        }
    }

    #[test]
    fn tls_is_off_for_this_machine_only_when_automatic() {
        assert!(!Tls::Auto.used_for("localhost"));
        assert!(!Tls::Auto.used_for("127.0.0.1"));
        assert!(!Tls::Auto.used_for("[::1]"));
        assert!(Tls::Auto.used_for("db.example"));
        assert!(Tls::Verify.used_for("localhost"));
        assert!(!Tls::Off.used_for("db.example"));
    }

    #[test]
    fn cells_are_shown_cut() {
        assert_eq!(Cell::Null.shown(10), "NULL");
        assert_eq!(Cell::of_bytes(&[0, 255, 16], 2).shown(100), "\\x00ff");
        assert_eq!(
            Cell::of_bytes(&[1, 2], 10),
            Cell::Bytes {
                bytes: 2,
                hex: "\\x0102".into()
            }
        );
    }
}
