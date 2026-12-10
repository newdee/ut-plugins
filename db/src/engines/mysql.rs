//! MySQL and MariaDB through the `mysql` crate, TLS by rustls. Writes off: `SET SESSION
//! TRANSACTION READ ONLY` on connecting; every statement run read-only is in a `READ ONLY`
//! transaction, rolled back after. One statement: prepared (the server prepares one); a statement
//! the server cannot prepare is refused (a text query may hold several).
//! DDL commits by itself in MySQL: a transaction does not undo it. The statement time: MySQL's
//! `max_execution_time` is for `SELECT` only, so the plugin also stops a statement still running
//! at its time with `KILL QUERY` from a second connection (MariaDB's `max_statement_time` covers
//! all).

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use mysql::prelude::Queryable;
use mysql::{Conn, Opts, OptsBuilder, SslOpts, Value as MyValue};

use super::{Answer, Bounds, Cell, Column, Connection, Foreign, Index, Mode, Table, Target};
use crate::sql::Engine;

/// The socket's own limit, past the longest statement time the plugin allows (300 s).
const SOCKET_WAIT: Duration = Duration::from_secs(320);
/// MySQL's "This command is not supported in the prepared statement protocol yet".
const NOT_PREPARABLE: u16 = 1295;
/// MySQL's "Query execution was interrupted, maximum statement execution time exceeded", and
/// MariaDB's "Query execution was interrupted (max_statement_time exceeded)".
const TIMED_OUT: [u16; 2] = [3024, 1969];
/// MySQL's `ER_QUERY_INTERRUPTED`: the statement was stopped by `KILL QUERY`.
const INTERRUPTED: u16 = 1317;
/// The character set number of binary strings (numbers, dates and times have it too).
const BINARY: u16 = 63;

/// Whether a column of this type holds bytes when its character set is binary: the string and
/// blob types (`BINARY`, `VARBINARY`, `BLOB`), `BIT` and `GEOMETRY`; not a number or a date, which
/// MySQL also marks binary.
fn holds_bytes(kind: mysql::consts::ColumnType) -> bool {
    use mysql::consts::ColumnType as Kind;
    matches!(
        kind,
        Kind::MYSQL_TYPE_STRING
            | Kind::MYSQL_TYPE_VAR_STRING
            | Kind::MYSQL_TYPE_VARCHAR
            | Kind::MYSQL_TYPE_TINY_BLOB
            | Kind::MYSQL_TYPE_MEDIUM_BLOB
            | Kind::MYSQL_TYPE_LONG_BLOB
            | Kind::MYSQL_TYPE_BLOB
            | Kind::MYSQL_TYPE_BIT
            | Kind::MYSQL_TYPE_GEOMETRY
    )
}

pub struct Mysql {
    conn: Conn,
    /// To open the second connection that stops a statement past its time.
    opts: Opts,
    writes: bool,
}

fn text_of(value: &MyValue) -> Option<String> {
    match value {
        MyValue::NULL => None,
        MyValue::Bytes(bytes) => Some(String::from_utf8_lossy(bytes).into_owned()),
        MyValue::Int(n) => Some(n.to_string()),
        MyValue::UInt(n) => Some(n.to_string()),
        MyValue::Float(n) => Some(n.to_string()),
        MyValue::Double(n) => Some(n.to_string()),
        other => Some(other.as_sql(true).trim_matches('\'').to_owned()),
    }
}

fn code_of(error: &anyhow::Error) -> Option<u16> {
    match error.downcast_ref::<mysql::Error>() {
        Some(mysql::Error::MySqlError(server)) => Some(server.code),
        _ => None,
    }
}

impl Mysql {
    pub fn open(target: &Target, writes: bool, within: Duration) -> Result<Self> {
        let (host, port) = target.host_port()?;
        let mut options = OptsBuilder::new()
            .ip_or_hostname(Some(host.clone()))
            .tcp_port(port)
            .user(Some(target.user.clone()))
            .pass(target.password.clone())
            .db_name((!target.database.is_empty()).then(|| target.database.clone()))
            .tcp_connect_timeout(Some(within))
            .read_timeout(Some(SOCKET_WAIT))
            .write_timeout(Some(SOCKET_WAIT))
            .tcp_keepalive_time_ms(u32::try_from(super::KEEPALIVE_IDLE.as_millis()).ok());
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        {
            options = options
                .tcp_keepalive_probe_interval_secs(
                    u32::try_from(super::KEEPALIVE_EVERY.as_secs()).ok(),
                )
                .tcp_keepalive_probe_count(Some(super::KEEPALIVE_TRIES));
        }
        if target.tls.used_for(&host) {
            options = options.ssl_opts(Some(SslOpts::default()));
        }
        let opts = Opts::from(options);
        let mut conn =
            Conn::new(opts.clone()).with_context(|| format!("connecting to {host}:{port}"))?;
        if !writes {
            conn.query_drop("SET SESSION TRANSACTION READ ONLY")?;
        }
        let mut this = Self { conn, opts, writes };
        this.set_time(super::CATALOG_WITHIN);
        Ok(this)
    }

    fn strings(&mut self, sql: &str, args: Vec<MyValue>) -> Result<Vec<Vec<Option<String>>>> {
        let rows: Vec<mysql::Row> = self.conn.exec(sql, mysql::Params::Positional(args))?;
        Ok(rows
            .iter()
            .map(|row| {
                (0..row.len())
                    .map(|at| row.as_ref(at).and_then(text_of))
                    .collect()
            })
            .collect())
    }

    /// Runs `work`; if it still runs `within` (and [`super::KILL_AFTER`]) later, a second connection
    /// stops its statement with `KILL QUERY` (the server answers the statement with
    /// [`INTERRUPTED`]). The connection itself is kept.
    fn stopped_past<T>(&mut self, within: Duration, work: impl FnOnce(&mut Self) -> T) -> T {
        let id = self.conn.connection_id();
        let opts = self.opts.clone();
        let running = Arc::new(AtomicBool::new(true));
        let still = Arc::clone(&running);
        let (done, ended) = mpsc::channel::<()>();
        let watch = std::thread::spawn(move || {
            if ended.recv_timeout(within + super::KILL_AFTER)
                != Err(mpsc::RecvTimeoutError::Timeout)
            {
                return;
            }
            if let Ok(mut other) = Conn::new(opts)
                && still.load(Ordering::SeqCst)
            {
                let _ = other.query_drop(format!("KILL QUERY {id}"));
            }
        });
        let answer = work(self);
        running.store(false, Ordering::SeqCst);
        drop(done);
        // Waited for, so no stop reaches the statements after this one.
        let _ = watch.join();
        answer
    }

    fn set_time(&mut self, within: Duration) {
        let millis = within.as_millis().max(1);
        // MySQL takes milliseconds (SELECT only); MariaDB seconds. Each refuses the other's.
        let _ = self
            .conn
            .query_drop(format!("SET SESSION max_execution_time = {millis}"));
        let _ = self.conn.query_drop(format!(
            "SET SESSION max_statement_time = {}",
            within.as_secs_f64()
        ));
    }

    fn read_result<P: mysql::prelude::Protocol>(
        result: &mut mysql::QueryResult<'_, '_, '_, P>,
        bounds: Bounds,
    ) -> Result<Answer> {
        let columns = result.columns();
        let shown_columns: Vec<(String, String)> = columns
            .as_ref()
            .iter()
            .map(|column| {
                let kind = format!("{:?}", column.column_type());
                (
                    column.name_str().into_owned(),
                    kind.trim_start_matches("MYSQL_TYPE_").to_ascii_lowercase(),
                )
            })
            .collect();
        let binary: Vec<bool> = columns
            .as_ref()
            .iter()
            .map(|column| column.character_set() == BINARY && holds_bytes(column.column_type()))
            .collect();
        let mut answer = Answer {
            columns: shown_columns,
            ..Answer::default()
        };
        if answer.columns.is_empty() {
            answer.affected = Some(result.affected_rows());
            return Ok(answer);
        }
        for row in result.by_ref() {
            let row = row?;
            if answer.rows.len() >= bounds.rows {
                answer.more = true;
                // The rest is read and dropped by the driver (its protocol has no stop).
                continue;
            }
            let mut values = Vec::with_capacity(row.len());
            for (at, &is_binary) in binary.iter().enumerate().take(row.len()) {
                values.push(match row.as_ref(at) {
                    None | Some(MyValue::NULL) => Cell::Null,
                    Some(MyValue::Bytes(bytes)) if is_binary => Cell::of_bytes(bytes, bounds.value),
                    Some(MyValue::Bytes(bytes)) => Cell::Text(
                        String::from_utf8_lossy(bytes)
                            .chars()
                            .take(bounds.value)
                            .collect(),
                    ),
                    Some(MyValue::Int(n)) => Cell::Number(n.to_string()),
                    Some(MyValue::UInt(n)) => Cell::Number(n.to_string()),
                    Some(MyValue::Float(n)) => Cell::Number(n.to_string()),
                    Some(MyValue::Double(n)) => Cell::Number(n.to_string()),
                    Some(other) => Cell::Text(other.as_sql(true).trim_matches('\'').to_owned()),
                });
            }
            answer.rows.push(values);
        }
        Ok(answer)
    }

    fn run_statement(&mut self, sql: &str, bounds: Bounds) -> Result<Answer> {
        match self.conn.prep(sql) {
            Ok(statement) => {
                let mut result = self.conn.exec_iter(&statement, ())?;
                let answer = Self::read_result(&mut result, bounds)?;
                drop(result);
                self.conn.close(statement)?;
                Ok(answer)
            }
            // Never run as text: the driver allows several statements in a text query, so one
            // statement at a time would hold only by a reading of the SQL (which MySQL's
            // executable comments, `/*! ... */`, can fool). The server's prepare holds it.
            Err(error) => {
                let error = anyhow::Error::new(error);
                if code_of(&error) == Some(NOT_PREPARABLE) {
                    bail!(
                        "MySQL cannot prepare this statement, and the plugin runs no other kind: run it in a terminal (t)"
                    );
                }
                Err(error)
            }
        }
    }
}

impl Connection for Mysql {
    fn engine(&self) -> Engine {
        Engine::Mysql
    }

    fn version(&mut self) -> Result<String> {
        let version: Option<String> = self.conn.query_first("SELECT VERSION()")?;
        let version = version.unwrap_or_default();
        let name = if version.to_ascii_lowercase().contains("mariadb") {
            "MariaDB"
        } else {
            "MySQL"
        };
        Ok(format!(
            "{name} {}",
            version.split('-').next().unwrap_or_default()
        ))
    }

    fn schemas(&mut self) -> Result<Vec<String>> {
        Ok(self
            .strings(
                "SELECT SCHEMA_NAME FROM information_schema.SCHEMATA WHERE SCHEMA_NAME NOT IN \
                 ('information_schema', 'performance_schema', 'mysql', 'sys') ORDER BY SCHEMA_NAME",
                Vec::new(),
            )?
            .into_iter()
            .filter_map(|mut row| row.remove(0))
            .collect())
    }

    fn tables(&mut self, schema: &str, most: usize) -> Result<Vec<Table>> {
        Ok(self
            .strings(
                &format!("SELECT TABLE_NAME, TABLE_TYPE, TABLE_ROWS, DATA_LENGTH + INDEX_LENGTH, TABLE_COMMENT \
                 FROM information_schema.TABLES WHERE TABLE_SCHEMA = ? ORDER BY TABLE_NAME LIMIT {}", super::limit(most)),
                vec![schema.into()],
            )?
            .into_iter()
            .map(|row| Table {
                schema: schema.to_owned(),
                name: row[0].clone().unwrap_or_default(),
                view: row[1].as_deref() == Some("VIEW"),
                rows: row[2].as_deref().and_then(|n| n.parse().ok()),
                bytes: row[3].as_deref().and_then(|n| n.parse().ok()),
                comment: row[4].clone().unwrap_or_default(),
                kind: None,
                expires_in: None,
            })
            .collect())
    }

    fn columns(&mut self, schema: &str, table: &str) -> Result<Vec<Column>> {
        Ok(self
            .strings(
                "SELECT c.COLUMN_NAME, c.COLUMN_TYPE, c.IS_NULLABLE, c.COLUMN_DEFAULT, \
                 (SELECT k.ORDINAL_POSITION FROM information_schema.KEY_COLUMN_USAGE k \
                  WHERE k.TABLE_SCHEMA = c.TABLE_SCHEMA AND k.TABLE_NAME = c.TABLE_NAME \
                  AND k.COLUMN_NAME = c.COLUMN_NAME AND k.CONSTRAINT_NAME = 'PRIMARY') \
                 FROM information_schema.COLUMNS c WHERE c.TABLE_SCHEMA = ? AND c.TABLE_NAME = ? \
                 ORDER BY c.ORDINAL_POSITION",
                vec![schema.into(), table.into()],
            )?
            .into_iter()
            .map(|row| Column {
                name: row[0].clone().unwrap_or_default(),
                kind: row[1].clone().unwrap_or_default(),
                nullable: row[2].as_deref() == Some("YES"),
                default: row[3].clone(),
                key: row[4].as_deref().and_then(|n| n.parse().ok()),
            })
            .collect())
    }

    fn indexes(&mut self, schema: &str, table: &str) -> Result<Vec<Index>> {
        Ok(self
            .strings(
                "SELECT INDEX_NAME, MIN(NON_UNIQUE), \
                 GROUP_CONCAT(COALESCE(COLUMN_NAME, '(expression)') ORDER BY SEQ_IN_INDEX SEPARATOR 0x1f) \
                 FROM information_schema.STATISTICS WHERE TABLE_SCHEMA = ? AND TABLE_NAME = ? \
                 GROUP BY INDEX_NAME ORDER BY INDEX_NAME",
                vec![schema.into(), table.into()],
            )?
            .into_iter()
            .map(|row| Index {
                name: row[0].clone().unwrap_or_default(),
                unique: row[1].as_deref() == Some("0"),
                columns: row[2]
                    .as_deref()
                    .unwrap_or_default()
                    .split('\u{1f}')
                    .map(str::to_owned)
                    .collect(),
            })
            .collect())
    }

    fn foreign_keys(&mut self, schema: &str, table: &str) -> Result<Vec<Foreign>> {
        Ok(self
            .strings(
                "SELECT GROUP_CONCAT(COLUMN_NAME ORDER BY ORDINAL_POSITION SEPARATOR 0x1f), \
                 CONCAT(REFERENCED_TABLE_SCHEMA, '.', REFERENCED_TABLE_NAME), \
                 GROUP_CONCAT(REFERENCED_COLUMN_NAME ORDER BY ORDINAL_POSITION SEPARATOR 0x1f) \
                 FROM information_schema.KEY_COLUMN_USAGE WHERE TABLE_SCHEMA = ? AND TABLE_NAME = ? \
                 AND REFERENCED_TABLE_NAME IS NOT NULL \
                 GROUP BY CONSTRAINT_NAME, REFERENCED_TABLE_SCHEMA, REFERENCED_TABLE_NAME \
                 ORDER BY CONSTRAINT_NAME",
                vec![schema.into(), table.into()],
            )?
            .into_iter()
            .map(|row| {
                let split = |text: &Option<String>| -> Vec<String> {
                    text.as_deref()
                        .unwrap_or_default()
                        .split('\u{1f}')
                        .map(str::to_owned)
                        .collect()
                };
                Foreign {
                    columns: split(&row[0]),
                    table: row[1].clone().unwrap_or_default(),
                    to: split(&row[2]),
                }
            })
            .collect())
    }

    fn run(&mut self, sql: &str, mode: Mode, bounds: Bounds) -> Result<Answer> {
        if mode == Mode::MayChange && !self.writes {
            bail!("writes are off for this connection");
        }
        self.set_time(bounds.within);
        // DDL commits the transaction before it and runs on its own, as the session's mode says:
        // the session is made read-only for a run read-only, so DDL is refused there too.
        self.conn.query_drop(match mode {
            Mode::ReadOnly => "SET SESSION TRANSACTION READ ONLY",
            Mode::MayChange => "SET SESSION TRANSACTION READ WRITE",
        })?;
        self.conn.query_drop(match mode {
            Mode::ReadOnly => "START TRANSACTION READ ONLY",
            Mode::MayChange => "START TRANSACTION",
        })?;
        let ran = self.stopped_past(bounds.within, |this| this.run_statement(sql, bounds));
        let ended = self.conn.query_drop(match (mode, ran.is_ok()) {
            (Mode::MayChange, true) => "COMMIT",
            _ => "ROLLBACK",
        });
        // Back to the catalog's time for the calls after it.
        self.set_time(super::CATALOG_WITHIN);
        let answer = ran.map_err(|error| {
            if code_of(&error).is_some_and(|code| TIMED_OUT.contains(&code) || code == INTERRUPTED)
            {
                anyhow::anyhow!("took more than {} s: stopped", bounds.within.as_secs())
            } else {
                error
            }
        })?;
        ended?;
        Ok(answer)
    }

    fn alive(&mut self) -> bool {
        self.conn.ping().is_ok()
    }

    fn table_name(&self, schema: &str, table: &str) -> String {
        format!(
            "{}.{}",
            Engine::Mysql.quoted(schema),
            Engine::Mysql.quoted(table)
        )
    }
}
