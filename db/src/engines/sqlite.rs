//! SQLite through `rusqlite` (SQLite built in). Writes off: the file is opened read-only. A
//! statement run read-only with writes on is refused unless SQLite itself says it only reads
//! (`sqlite3_stmt_readonly`), and `query_only` is on while it runs.

use std::path::Path;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use rusqlite::OpenFlags;
use rusqlite::types::ValueRef;

use super::{Answer, Bounds, Cell, Column, Connection, Foreign, Index, Mode, Table, Target};
use crate::sql::Engine;

/// How long a statement waits for another program's lock on the file.
const BUSY_WAIT: Duration = Duration::from_secs(5);
/// SQLite's virtual machine steps between two looks at the clock.
const STEPS_BETWEEN_LOOKS: i32 = 1000;

pub struct Sqlite {
    connection: rusqlite::Connection,
}

impl Sqlite {
    /// Opens an existing file; never makes one.
    pub fn open(target: &Target, writes: bool) -> Result<Self> {
        let path = Path::new(&target.address);
        if !path.is_file() {
            bail!("no SQLite file at {}", path.display());
        }
        // Not SQLITE_OPEN_URI: the path is a path, `file:...?mode=` in it is not read.
        let flags = if writes {
            OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX
        } else {
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX
        };
        let connection = rusqlite::Connection::open_with_flags(path, flags)
            .with_context(|| format!("opening {}", path.display()))?;
        connection.busy_timeout(BUSY_WAIT)?;
        // No other file is opened through it: ATTACH (and VACUUM INTO, which attaches) refused.
        connection.set_limit(rusqlite::limits::Limit::SQLITE_LIMIT_ATTACHED, 0)?;
        Ok(Self { connection })
    }

    fn strings(&self, sql: &str, args: &[&str]) -> Result<Vec<Vec<Option<String>>>> {
        let mut statement = self.connection.prepare(sql)?;
        let count = statement.column_count();
        let mut rows = statement.query(rusqlite::params_from_iter(args.iter()))?;
        let mut all = Vec::new();
        while let Some(row) = rows.next()? {
            let mut values = Vec::with_capacity(count);
            for at in 0..count {
                values.push(match row.get_ref(at)? {
                    ValueRef::Null => None,
                    ValueRef::Integer(n) => Some(n.to_string()),
                    ValueRef::Real(n) => Some(n.to_string()),
                    ValueRef::Text(text) | ValueRef::Blob(text) => {
                        Some(String::from_utf8_lossy(text).into_owned())
                    }
                });
            }
            all.push(values);
        }
        Ok(all)
    }

    fn run_bounded(&self, sql: &str, mode: Mode, bounds: Bounds) -> Result<Answer> {
        let mut statement = match self.connection.prepare(sql) {
            Err(rusqlite::Error::MultipleStatement) => bail!("one statement at a time"),
            other => other?,
        };
        if mode == Mode::ReadOnly && !statement.readonly() {
            bail!("this statement may change data, and it was run read-only: not run");
        }
        let columns: Vec<(String, String)> = statement
            .columns()
            .map(|column| {
                (
                    column.name().to_owned(),
                    column.decl_type().unwrap_or_default().to_owned(),
                )
            })
            .collect();
        let mut answer = Answer {
            columns,
            ..Answer::default()
        };
        let count = answer.columns.len();
        let mut rows = statement.query([])?;
        while let Some(row) = rows.next()? {
            if answer.rows.len() >= bounds.rows {
                answer.more = true;
                break;
            }
            let mut values = Vec::with_capacity(count);
            for at in 0..count {
                values.push(match row.get_ref(at)? {
                    ValueRef::Null => Cell::Null,
                    ValueRef::Integer(n) => Cell::Number(n.to_string()),
                    ValueRef::Real(n) => Cell::Number(n.to_string()),
                    ValueRef::Text(text) => Cell::Text(
                        String::from_utf8_lossy(text)
                            .chars()
                            .take(bounds.value)
                            .collect(),
                    ),
                    ValueRef::Blob(bytes) => Cell::of_bytes(bytes, bounds.value),
                });
            }
            answer.rows.push(values);
        }
        drop(rows);
        if count == 0 {
            answer.affected = Some(self.connection.changes());
        }
        Ok(answer)
    }

    fn end_transaction(&self, commit: bool) -> Result<()> {
        if !self.connection.is_autocommit() {
            self.connection
                .execute_batch(if commit { "COMMIT" } else { "ROLLBACK" })?;
        }
        Ok(())
    }
}

impl Connection for Sqlite {
    fn engine(&self) -> Engine {
        Engine::Sqlite
    }

    fn version(&mut self) -> Result<String> {
        let version: String = self
            .connection
            .query_row("SELECT sqlite_version()", [], |row| row.get(0))?;
        Ok(format!("SQLite {version}"))
    }

    fn schemas(&mut self) -> Result<Vec<String>> {
        Ok(self
            .strings(
                "SELECT name FROM pragma_database_list WHERE name <> 'temp' ORDER BY seq",
                &[],
            )?
            .into_iter()
            .filter_map(|mut row| row.remove(0))
            .collect())
    }

    fn tables(&mut self, schema: &str, most: usize) -> Result<Vec<Table>> {
        let sql = format!(
            "SELECT name, type FROM {}.sqlite_schema WHERE type IN ('table', 'view') \
             AND name NOT LIKE 'sqlite\\_%' ESCAPE '\\' ORDER BY name LIMIT {}",
            Engine::Sqlite.quoted(schema),
            super::limit(most)
        );
        Ok(self
            .strings(&sql, &[])?
            .into_iter()
            .map(|row| Table {
                schema: schema.to_owned(),
                name: row[0].clone().unwrap_or_default(),
                view: row[1].as_deref() == Some("view"),
                rows: None,
                bytes: None,
                comment: String::new(),
                kind: None,
                expires_in: None,
            })
            .collect())
    }

    fn columns(&mut self, schema: &str, table: &str) -> Result<Vec<Column>> {
        Ok(self
            .strings(
                "SELECT name, type, \"notnull\", dflt_value, pk FROM pragma_table_info(?1, ?2) \
                 ORDER BY cid",
                &[table, schema],
            )?
            .into_iter()
            .map(|row| Column {
                name: row[0].clone().unwrap_or_default(),
                kind: row[1].clone().unwrap_or_default(),
                nullable: row[2].as_deref() != Some("1"),
                default: row[3].clone(),
                key: row[4]
                    .as_deref()
                    .and_then(|key| key.parse::<u32>().ok())
                    .filter(|key| *key > 0),
            })
            .collect())
    }

    fn indexes(&mut self, schema: &str, table: &str) -> Result<Vec<Index>> {
        let listed = self.strings(
            "SELECT name, \"unique\" FROM pragma_index_list(?1, ?2) ORDER BY name",
            &[table, schema],
        )?;
        let mut indexes = Vec::new();
        for row in listed {
            let name = row[0].clone().unwrap_or_default();
            let columns = self
                .strings(
                    "SELECT name FROM pragma_index_info(?1, ?2) ORDER BY seqno",
                    &[&name, schema],
                )?
                .into_iter()
                .map(|mut row| row.remove(0).unwrap_or_else(|| "(expression)".to_owned()))
                .collect();
            indexes.push(Index {
                name,
                columns,
                unique: row[1].as_deref() == Some("1"),
            });
        }
        Ok(indexes)
    }

    fn foreign_keys(&mut self, schema: &str, table: &str) -> Result<Vec<Foreign>> {
        let mut keys: Vec<(String, Foreign)> = Vec::new();
        for row in self.strings(
            "SELECT id, \"table\", \"from\", \"to\" FROM pragma_foreign_key_list(?1, ?2) \
             ORDER BY id, seq",
            &[table, schema],
        )? {
            let id = row[0].clone().unwrap_or_default();
            let from = row[2].clone().unwrap_or_default();
            // A key to the other table's primary key names no column there.
            let to = row[3].clone().unwrap_or_default();
            match keys.last_mut() {
                Some((last, key)) if *last == id => {
                    key.columns.push(from);
                    key.to.push(to);
                }
                _ => keys.push((
                    id,
                    Foreign {
                        columns: vec![from],
                        table: row[1].clone().unwrap_or_default(),
                        to: vec![to],
                    },
                )),
            }
        }
        Ok(keys.into_iter().map(|(_, key)| key).collect())
    }

    fn run(&mut self, sql: &str, mode: Mode, bounds: Bounds) -> Result<Answer> {
        let deadline = Instant::now() + bounds.within;
        self.connection
            .progress_handler(STEPS_BETWEEN_LOOKS, Some(move || Instant::now() > deadline))?;
        let read_only = mode == Mode::ReadOnly;
        if read_only {
            self.connection.pragma_update(None, "query_only", true)?;
        } else {
            self.connection.execute_batch("BEGIN")?;
        }
        let ran = self.run_bounded(sql, mode, bounds);
        // A statement read-only never commits (a `BEGIN` in it is rolled back); one that may
        // change commits when it went well.
        let ended = self.end_transaction(!read_only && ran.is_ok());
        if read_only {
            let _ = self.connection.pragma_update(None, "query_only", false);
        }
        let _ = self.connection.progress_handler(0, None::<fn() -> bool>);
        let answer = ran.map_err(|error| {
            if matches!(
                error.downcast_ref::<rusqlite::Error>(),
                Some(rusqlite::Error::SqliteFailure(failure, _))
                    if failure.code == rusqlite::ErrorCode::OperationInterrupted
            ) {
                anyhow::anyhow!("took more than {} s: stopped", bounds.within.as_secs())
            } else {
                error
            }
        })?;
        ended?;
        Ok(answer)
    }

    fn table_name(&self, schema: &str, table: &str) -> String {
        format!(
            "{}.{}",
            Engine::Sqlite.quoted(schema),
            Engine::Sqlite.quoted(table)
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engines::Tls;

    fn made(dir: &Path) -> Target {
        let path = dir.join("shop.db");
        let made = rusqlite::Connection::open(&path).expect("made");
        made.execute_batch(
            "CREATE TABLE customers (id INTEGER PRIMARY KEY, name TEXT NOT NULL, note TEXT DEFAULT 'x');
             CREATE TABLE orders (id INTEGER PRIMARY KEY, customer INTEGER REFERENCES customers(id), photo BLOB);
             CREATE UNIQUE INDEX orders_customer ON orders(customer);
             CREATE VIEW names AS SELECT name FROM customers;
             INSERT INTO customers (name) VALUES ('Ada'), ('Lin');
             INSERT INTO orders (customer, photo) VALUES (1, x'00ff10');",
        )
        .expect("filled");
        Target {
            engine: Engine::Sqlite,
            address: path.to_string_lossy().into_owned(),
            database: String::new(),
            user: String::new(),
            password: None,
            tls: Tls::Off,
            keys: String::new(),
        }
    }

    fn bounds() -> Bounds {
        Bounds {
            rows: 100,
            value: 100,
            within: Duration::from_secs(5),
        }
    }

    #[test]
    fn the_schema_is_read() {
        let dir = tempfile::tempdir().expect("a folder");
        let mut db = Sqlite::open(&made(dir.path()), false).expect("opened");
        assert!(db.version().expect("version").starts_with("SQLite 3."));
        assert_eq!(db.schemas().expect("schemas"), ["main"]);
        let tables = db.tables("main", 100).expect("tables");
        let names: Vec<(&str, bool)> = tables.iter().map(|t| (t.name.as_str(), t.view)).collect();
        assert_eq!(
            names,
            [("customers", false), ("names", true), ("orders", false)]
        );
        let columns = db.columns("main", "customers").expect("columns");
        assert_eq!(columns[0].key, Some(1));
        assert!(!columns[1].nullable);
        assert_eq!(columns[2].default.as_deref(), Some("'x'"));
        let indexes = db.indexes("main", "orders").expect("indexes");
        assert_eq!(indexes[0].columns, ["customer"]);
        assert!(indexes[0].unique);
        let keys = db.foreign_keys("main", "orders").expect("keys");
        assert_eq!(keys[0].table, "customers");
        assert_eq!(keys[0].columns, ["customer"]);
    }

    #[test]
    fn writes_off_the_file_refuses_every_write() {
        let dir = tempfile::tempdir().expect("a folder");
        let target = made(dir.path());
        let mut db = Sqlite::open(&target, false).expect("opened");
        let answer = db
            .run(
                "SELECT id, name FROM customers ORDER BY id",
                Mode::ReadOnly,
                bounds(),
            )
            .expect("read");
        assert_eq!(answer.rows.len(), 2);
        // Even a run that may change: the file is read-only.
        let refused = db
            .run("DELETE FROM customers", Mode::MayChange, bounds())
            .expect_err("read-only file");
        assert!(format!("{refused:#}").contains("readonly"), "{refused:#}");
        let still = db
            .run("SELECT count(*) FROM customers", Mode::ReadOnly, bounds())
            .expect("read");
        assert_eq!(still.rows[0][0], Cell::Number("2".into()));
    }

    #[test]
    fn writes_on_a_read_only_run_still_reads_only() {
        let dir = tempfile::tempdir().expect("a folder");
        let mut db = Sqlite::open(&made(dir.path()), true).expect("opened");
        let refused = db
            .run("UPDATE customers SET name = 'x'", Mode::ReadOnly, bounds())
            .expect_err("read-only run");
        assert!(format!("{refused:#}").contains("read-only"), "{refused:#}");
        // A BEGIN read-only is rolled back, and leaves no transaction open.
        db.run("BEGIN", Mode::ReadOnly, bounds()).expect("begin");
        let changed = db
            .run(
                "UPDATE customers SET name = 'Grace' WHERE id = 1",
                Mode::MayChange,
                bounds(),
            )
            .expect("changed");
        assert_eq!(changed.affected, Some(1));
        let read = db
            .run(
                "SELECT name FROM customers WHERE id = 1",
                Mode::ReadOnly,
                bounds(),
            )
            .expect("read");
        assert_eq!(read.rows[0][0], Cell::Text("Grace".into()));
        // A failing statement leaves nothing half done.
        assert!(
            db.run(
                "INSERT INTO customers (id, name) VALUES (1, 'dup')",
                Mode::MayChange,
                bounds()
            )
            .is_err()
        );
    }

    #[test]
    fn one_statement_bounds_and_time() {
        let dir = tempfile::tempdir().expect("a folder");
        let mut db = Sqlite::open(&made(dir.path()), true).expect("opened");
        let refused = db
            .run("SELECT 1; DELETE FROM customers", Mode::MayChange, bounds())
            .expect_err("two");
        assert!(
            format!("{refused:#}").contains("one statement"),
            "{refused:#}"
        );
        let kept = db
            .run(
                "SELECT 1 FROM customers",
                Mode::ReadOnly,
                Bounds {
                    rows: 1,
                    ..bounds()
                },
            )
            .expect("read");
        assert_eq!(kept.rows.len(), 1);
        assert!(kept.more);
        let photo = db
            .run(
                "SELECT photo FROM orders",
                Mode::ReadOnly,
                Bounds {
                    value: 2,
                    ..bounds()
                },
            )
            .expect("read");
        assert_eq!(
            photo.rows[0][0],
            Cell::Bytes {
                bytes: 3,
                hex: "\\x00ff".into()
            }
        );
        let slow = db
            .run(
                "WITH RECURSIVE n(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM n) SELECT count(*) FROM n",
                Mode::ReadOnly,
                Bounds { within: Duration::from_millis(300), ..bounds() },
            )
            .expect_err("stopped");
        assert!(format!("{slow:#}").contains("took more than"), "{slow:#}");
        // The connection works after it.
        let after = db.run("SELECT count(*) FROM customers", Mode::ReadOnly, bounds());
        assert!(after.is_ok(), "{after:?}");
    }

    #[test]
    fn no_other_file_is_opened_or_made() {
        let dir = tempfile::tempdir().expect("a folder");
        let target = made(dir.path());
        for writes in [false, true] {
            let mut db = Sqlite::open(&target, writes).expect("opened");
            let other = dir
                .path()
                .join("other.db")
                .to_string_lossy()
                .replace('\'', "''");
            for (sql, mode) in [
                (format!("ATTACH '{other}' AS o"), Mode::ReadOnly),
                (format!("ATTACH '{other}' AS o"), Mode::MayChange),
                (format!("VACUUM INTO '{other}'"), Mode::ReadOnly),
                (format!("VACUUM INTO '{other}'"), Mode::MayChange),
            ] {
                assert!(db.run(&sql, mode, bounds()).is_err(), "{sql} {writes}");
                assert!(!dir.path().join("other.db").exists(), "{sql} {writes}");
            }
        }
    }

    #[test]
    fn no_file_is_made() {
        let dir = tempfile::tempdir().expect("a folder");
        let mut target = made(dir.path());
        target.address = dir.path().join("none.db").to_string_lossy().into_owned();
        assert!(Sqlite::open(&target, true).is_err());
        assert!(!dir.path().join("none.db").exists());
    }
}
