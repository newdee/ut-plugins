//! PostgreSQL through the synchronous `postgres` crate, TLS by rustls. Writes off: the session
//! starts with `default_transaction_read_only`; every statement run read-only is in a `READ
//! ONLY` transaction, rolled back after. One statement: the text is prepared (the extended
//! protocol takes one statement), so more is refused before anything runs.

use std::fmt::Write as _;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use postgres::types::{FromSql, Type};
use postgres::{Client, NoTls};

use super::{Answer, Bounds, Cell, Column, Connection, Foreign, Index, Mode, Table, Target};
use crate::sql::Engine;

pub struct Postgres {
    client: Client,
    writes: bool,
}

/// A value as the server sent it (binary), with its type: decoded for showing by [`cell_of`].
struct Raw(Option<Vec<u8>>);

impl<'a> FromSql<'a> for Raw {
    fn from_sql(
        _: &Type,
        raw: &'a [u8],
    ) -> std::result::Result<Self, Box<dyn std::error::Error + Sync + Send>> {
        Ok(Self(Some(raw.to_vec())))
    }

    fn from_sql_null(
        _: &Type,
    ) -> std::result::Result<Self, Box<dyn std::error::Error + Sync + Send>> {
        Ok(Self(None))
    }

    fn accepts(_: &Type) -> bool {
        true
    }
}

fn tls_config() -> Result<rustls::ClientConfig> {
    let mut roots = rustls::RootCertStore::empty();
    let found = rustls_native_certs::load_native_certs();
    for certificate in found.certs {
        let _ = roots.add(certificate);
    }
    if roots.is_empty() {
        bail!("no certificate authorities found on this system to check the server's");
    }
    let provider = std::sync::Arc::new(rustls::crypto::ring::default_provider());
    Ok(rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()?
        .with_root_certificates(roots)
        .with_no_client_auth())
}

impl Postgres {
    pub fn open(target: &Target, writes: bool, within: Duration) -> Result<Self> {
        let (host, port) = target.host_port()?;
        let mut config = postgres::Config::new();
        config
            .host(&host)
            .port(port)
            .user(&target.user)
            .dbname(&target.database)
            .connect_timeout(within)
            .keepalives(true)
            .keepalives_idle(super::KEEPALIVE_IDLE)
            .keepalives_interval(super::KEEPALIVE_EVERY)
            .keepalives_retries(super::KEEPALIVE_TRIES)
            .application_name("unifyterm-db");
        if let Some(password) = &target.password {
            config.password(password);
        }
        // Every call outside a statement (the catalog, the version) has a time too; a statement's
        // own `SET LOCAL statement_timeout` overrides it inside its transaction. Given at the start,
        // not as a `SET` after it: a pooler in transaction mode would pass a session `SET` on to
        // its other clients (read-only for them too); one that refuses `options` refuses us.
        let mut options = format!("-c statement_timeout={}", super::CATALOG_WITHIN.as_millis());
        if !writes {
            options.push_str(" -c default_transaction_read_only=on");
        }
        config.options(&options);
        let client = if target.tls.used_for(&host) {
            config.ssl_mode(postgres::config::SslMode::Require);
            let tls = tokio_postgres_rustls::MakeRustlsConnect::new(tls_config()?);
            config.connect(tls)
        } else {
            config.ssl_mode(postgres::config::SslMode::Disable);
            config.connect(NoTls)
        }
        .with_context(|| format!("connecting to {host}:{port}"))?;
        Ok(Self { client, writes })
    }

    fn strings(&mut self, sql: &str, args: &[&str]) -> Result<Vec<Vec<Option<String>>>> {
        let args: Vec<&(dyn postgres::types::ToSql + Sync)> = args
            .iter()
            .map(|arg| arg as &(dyn postgres::types::ToSql + Sync))
            .collect();
        let rows = self.client.query(sql, &args)?;
        Ok(rows
            .iter()
            .map(|row| {
                (0..row.len())
                    .map(|at| row.get::<_, Option<String>>(at))
                    .collect()
            })
            .collect())
    }
}

impl Connection for Postgres {
    fn engine(&self) -> Engine {
        Engine::Postgres
    }

    fn version(&mut self) -> Result<String> {
        let row = self.client.query_one("SELECT version()", &[])?;
        let version: String = row.get(0);
        // "PostgreSQL 17.2 on x86_64-..., compiled by ...": the first two words.
        Ok(version
            .split_whitespace()
            .take(2)
            .collect::<Vec<_>>()
            .join(" "))
    }

    fn schemas(&mut self) -> Result<Vec<String>> {
        Ok(self
            .strings(
                "SELECT nspname::text FROM pg_namespace WHERE nspname NOT LIKE 'pg\\_%' \
                 AND nspname <> 'information_schema' AND has_schema_privilege(oid, 'USAGE') \
                 ORDER BY nspname",
                &[],
            )?
            .into_iter()
            .filter_map(|mut row| row.remove(0))
            .collect())
    }

    fn tables(&mut self, schema: &str, most: usize) -> Result<Vec<Table>> {
        Ok(self
            .strings(
                &format!("SELECT c.relname::text, (c.relkind IN ('v', 'm'))::text, \
                 CASE WHEN c.reltuples >= 0 THEN c.reltuples::bigint::text END, \
                 ((c.relpages::bigint + coalesce(t.relpages, 0) + coalesce((SELECT sum(i.relpages) \
                   FROM pg_index x JOIN pg_class i ON i.oid = x.indexrelid WHERE x.indrelid = c.oid), 0)) \
                   * current_setting('block_size')::bigint)::text, \
                 coalesce(obj_description(c.oid, 'pg_class'), '') \
                 FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace \
                 LEFT JOIN pg_class t ON t.oid = c.reltoastrelid \
                 WHERE n.nspname = $1 AND c.relkind IN ('r', 'p', 'v', 'm', 'f') \
                 ORDER BY c.relname LIMIT {}", super::limit(most)),
                &[schema],
            )?
            .into_iter()
            .map(|row| Table {
                schema: schema.to_owned(),
                name: row[0].clone().unwrap_or_default(),
                view: row[1].as_deref() == Some("true"),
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
                "SELECT a.attname::text, format_type(a.atttypid, a.atttypmod), (NOT a.attnotnull)::text, \
                 pg_get_expr(d.adbin, d.adrelid), \
                 (SELECT (array_position(i.indkey::int2[], a.attnum) + 1)::text FROM pg_index i \
                  WHERE i.indrelid = c.oid AND i.indisprimary) \
                 FROM pg_attribute a JOIN pg_class c ON c.oid = a.attrelid \
                 JOIN pg_namespace n ON n.oid = c.relnamespace \
                 LEFT JOIN pg_attrdef d ON d.adrelid = a.attrelid AND d.adnum = a.attnum \
                 WHERE n.nspname = $1 AND c.relname = $2 AND a.attnum > 0 AND NOT a.attisdropped \
                 ORDER BY a.attnum",
                &[schema, table],
            )?
            .into_iter()
            .map(|row| Column {
                name: row[0].clone().unwrap_or_default(),
                kind: row[1].clone().unwrap_or_default(),
                nullable: row[2].as_deref() == Some("true"),
                default: row[3].clone(),
                key: row[4].as_deref().and_then(|n| n.parse().ok()),
            })
            .collect())
    }

    fn indexes(&mut self, schema: &str, table: &str) -> Result<Vec<Index>> {
        Ok(self
            .strings(
                "SELECT ic.relname::text, i.indisunique::text, \
                 array_to_string(ARRAY(SELECT pg_get_indexdef(i.indexrelid, k, true) \
                 FROM generate_subscripts(i.indkey, 1) k ORDER BY k), E'\\x1f') \
                 FROM pg_index i JOIN pg_class ic ON ic.oid = i.indexrelid \
                 JOIN pg_class c ON c.oid = i.indrelid JOIN pg_namespace n ON n.oid = c.relnamespace \
                 WHERE n.nspname = $1 AND c.relname = $2 ORDER BY ic.relname",
                &[schema, table],
            )?
            .into_iter()
            .map(|row| Index {
                name: row[0].clone().unwrap_or_default(),
                unique: row[1].as_deref() == Some("true"),
                columns: row[2]
                    .as_deref()
                    .unwrap_or_default()
                    .split('\u{1f}')
                    .filter(|name| !name.is_empty())
                    .map(str::to_owned)
                    .collect(),
            })
            .collect())
    }

    fn foreign_keys(&mut self, schema: &str, table: &str) -> Result<Vec<Foreign>> {
        Ok(self
            .strings(
                "SELECT array_to_string(ARRAY(SELECT a.attname FROM unnest(k.conkey) WITH ORDINALITY u(n, o) \
                 JOIN pg_attribute a ON a.attrelid = k.conrelid AND a.attnum = u.n ORDER BY u.o), E'\\x1f'), \
                 k.confrelid::regclass::text, \
                 array_to_string(ARRAY(SELECT a.attname FROM unnest(k.confkey) WITH ORDINALITY u(n, o) \
                 JOIN pg_attribute a ON a.attrelid = k.confrelid AND a.attnum = u.n ORDER BY u.o), E'\\x1f') \
                 FROM pg_constraint k JOIN pg_class c ON c.oid = k.conrelid \
                 JOIN pg_namespace n ON n.oid = c.relnamespace \
                 WHERE k.contype = 'f' AND n.nspname = $1 AND c.relname = $2 ORDER BY k.conname",
                &[schema, table],
            )?
            .into_iter()
            .map(|row| {
                let split = |text: &Option<String>| -> Vec<String> {
                    text.as_deref()
                        .unwrap_or_default()
                        .split('\u{1f}')
                        .filter(|name| !name.is_empty())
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
        let millis = u64::try_from(bounds.within.as_millis())
            .unwrap_or(u64::MAX)
            .max(1);
        let mut transaction = self.client.transaction()?;
        // `transaction()` has begun one; its access mode is set before any query. A `SET` the
        // statement makes is undone with the transaction when it is rolled back.
        transaction.batch_execute(&format!(
            "SET TRANSACTION {}; SET LOCAL statement_timeout = {millis}",
            if mode == Mode::ReadOnly {
                "READ ONLY"
            } else {
                "READ WRITE"
            }
        ))?;
        let statement = transaction.prepare(sql).map_err(|error| {
            if error.to_string().contains("multiple commands") {
                anyhow::anyhow!("one statement at a time")
            } else {
                anyhow::Error::new(error)
            }
        })?;
        let columns: Vec<(String, String)> = statement
            .columns()
            .iter()
            .map(|column| (column.name().to_owned(), column.type_().name().to_owned()))
            .collect();
        let mut answer = Answer {
            columns,
            ..Answer::default()
        };
        if answer.columns.is_empty() {
            answer.affected = Some(
                transaction
                    .execute(&statement, &[])
                    .map_err(timed(bounds))?,
            );
        } else {
            let portal = transaction.bind(&statement, &[]).map_err(timed(bounds))?;
            let most = i32::try_from(bounds.rows.saturating_add(1)).unwrap_or(i32::MAX);
            let rows = transaction
                .query_portal(&portal, most)
                .map_err(timed(bounds))?;
            for row in &rows {
                if answer.rows.len() >= bounds.rows {
                    answer.more = true;
                    break;
                }
                let mut values = Vec::with_capacity(row.len());
                for (at, column) in row.columns().iter().enumerate() {
                    let raw: Raw = row.try_get(at)?;
                    values.push(cell_of(column.type_(), raw.0.as_deref(), bounds.value));
                }
                answer.rows.push(values);
            }
        }
        match mode {
            Mode::ReadOnly => transaction.rollback()?,
            Mode::MayChange => transaction.commit()?,
        }
        Ok(answer)
    }

    fn alive(&mut self) -> bool {
        !self.client.is_closed()
    }

    fn table_name(&self, schema: &str, table: &str) -> String {
        format!(
            "{}.{}",
            Engine::Postgres.quoted(schema),
            Engine::Postgres.quoted(table)
        )
    }
}

/// The server's "canceling statement due to statement timeout" said in the plugin's words.
fn timed(bounds: Bounds) -> impl Fn(postgres::Error) -> anyhow::Error {
    move |error| {
        if error
            .as_db_error()
            .is_some_and(|db| db.code() == &postgres::error::SqlState::QUERY_CANCELED)
        {
            anyhow::anyhow!("took more than {} s: stopped", bounds.within.as_secs())
        } else {
            anyhow::Error::new(error)
        }
    }
}

/// A binary value shown as text (one arm a type: long, and plain). Types not decoded here: their bytes as text when they are
/// UTF-8 (most extension types send text), else as hex.
#[allow(clippy::too_many_lines)]
fn cell_of(kind: &Type, raw: Option<&[u8]>, most: usize) -> Cell {
    let Some(raw) = raw else {
        return Cell::Null;
    };
    let text = |text: String| Cell::Text(text.chars().take(most).collect());
    let be = |bytes: &[u8]| -> Option<i64> {
        Some(match bytes.len() {
            2 => i64::from(i16::from_be_bytes(bytes.try_into().ok()?)),
            4 => i64::from(i32::from_be_bytes(bytes.try_into().ok()?)),
            8 => i64::from_be_bytes(bytes.try_into().ok()?),
            _ => return None,
        })
    };
    match *kind {
        Type::BOOL => Cell::Text(
            if raw.first() == Some(&1) {
                "true"
            } else {
                "false"
            }
            .into(),
        ),
        Type::INT2 | Type::INT4 | Type::INT8 => be(raw).map_or_else(
            || Cell::of_bytes(raw, most),
            |n| Cell::Number(n.to_string()),
        ),
        Type::OID => raw.try_into().map_or_else(
            |_| Cell::of_bytes(raw, most),
            |bytes: [u8; 4]| Cell::Number(u32::from_be_bytes(bytes).to_string()),
        ),
        Type::FLOAT4 => raw.try_into().map_or_else(
            |_| Cell::of_bytes(raw, most),
            |bytes: [u8; 4]| Cell::Number(f32::from_be_bytes(bytes).to_string()),
        ),
        Type::FLOAT8 => raw.try_into().map_or_else(
            |_| Cell::of_bytes(raw, most),
            |bytes: [u8; 8]| Cell::Number(f64::from_be_bytes(bytes).to_string()),
        ),
        Type::NUMERIC => numeric(raw).map_or_else(|| Cell::of_bytes(raw, most), Cell::Number),
        Type::BYTEA => Cell::of_bytes(raw, most),
        Type::UUID if raw.len() == 16 => {
            let hex = raw.iter().fold(String::new(), |mut hex, byte| {
                let _ = write!(hex, "{byte:02x}");
                hex
            });
            Cell::Text(format!(
                "{}-{}-{}-{}-{}",
                &hex[..8],
                &hex[8..12],
                &hex[12..16],
                &hex[16..20],
                &hex[20..]
            ))
        }
        // jsonb: a version byte, then the text.
        Type::JSONB if raw.first() == Some(&1) => {
            text(String::from_utf8_lossy(&raw[1..]).into_owned())
        }
        Type::DATE => be(raw).map_or_else(
            || Cell::of_bytes(raw, most),
            |days| {
                Cell::Text(
                    chrono::NaiveDate::from_ymd_opt(2000, 1, 1)
                        .and_then(|epoch| epoch.checked_add_signed(chrono::TimeDelta::days(days)))
                        .map_or_else(
                            || format!("{days} days from 2000-01-01"),
                            |date| date.to_string(),
                        ),
                )
            },
        ),
        Type::TIMESTAMP | Type::TIMESTAMPTZ => be(raw).map_or_else(
            || Cell::of_bytes(raw, most),
            |micros| {
                let shown = chrono::NaiveDate::from_ymd_opt(2000, 1, 1)
                    .and_then(|epoch| epoch.and_hms_opt(0, 0, 0))
                    .and_then(|epoch| {
                        epoch.checked_add_signed(chrono::TimeDelta::microseconds(micros))
                    })
                    .map_or_else(
                        || format!("{micros} µs from 2000-01-01"),
                        |time| time.to_string(),
                    );
                Cell::Text(if *kind == Type::TIMESTAMPTZ {
                    format!("{shown}+00")
                } else {
                    shown
                })
            },
        ),
        Type::TIME => be(raw).map_or_else(
            || Cell::of_bytes(raw, most),
            |micros| {
                let seconds = micros / 1_000_000;
                Cell::Text(format!(
                    "{:02}:{:02}:{:02}.{:06}",
                    seconds / 3600,
                    seconds / 60 % 60,
                    seconds % 60,
                    micros % 1_000_000
                ))
            },
        ),
        _ => match std::str::from_utf8(raw) {
            Ok(utf8)
                if !utf8
                    .chars()
                    .any(|c| c.is_control() && c != '\n' && c != '\t') =>
            {
                text(utf8.to_owned())
            }
            _ => Cell::of_bytes(raw, most),
        },
    }
}

/// PostgreSQL's binary `numeric`: digit count, weight, sign, scale, then base-10000 digits.
fn numeric(raw: &[u8]) -> Option<String> {
    let word = |at: usize| -> Option<i16> {
        Some(i16::from_be_bytes(raw.get(at..at + 2)?.try_into().ok()?))
    };
    let count = usize::try_from(word(0)?).ok()?;
    let weight = i32::from(word(2)?);
    let sign = u16::from_be_bytes(raw.get(4..6)?.try_into().ok()?);
    let scale = usize::try_from(word(6)?).ok()?;
    match sign {
        0xC000 => return Some("NaN".into()),
        0xD000 => return Some("Infinity".into()),
        0xF000 => return Some("-Infinity".into()),
        _ => {}
    }
    let digits: Vec<i16> = (0..count).map(|n| word(8 + n * 2)).collect::<Option<_>>()?;
    let digit = |n: i32| -> i16 {
        usize::try_from(n)
            .ok()
            .and_then(|n| digits.get(n).copied())
            .unwrap_or(0)
    };
    let mut whole = String::new();
    if weight < 0 {
        whole.push('0');
    } else {
        for n in 0..=weight {
            let d = digit(n);
            if whole.is_empty() {
                whole.push_str(&d.to_string());
            } else {
                let _ = write!(whole, "{d:04}");
            }
        }
    }
    let mut fraction = String::new();
    let mut n = weight + 1;
    while fraction.len() < scale {
        let _ = write!(fraction, "{:04}", digit(n));
        n += 1;
    }
    fraction.truncate(scale);
    let mut shown = if sign == 0x4000 {
        "-".to_owned()
    } else {
        String::new()
    };
    shown.push_str(&whole);
    if scale > 0 {
        shown.push('.');
        shown.push_str(&fraction);
    }
    Some(shown)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn numeric_bytes(count: i16, weight: i16, sign: u16, scale: i16, digits: &[i16]) -> Vec<u8> {
        let mut raw = Vec::new();
        for word in [count, weight] {
            raw.extend_from_slice(&word.to_be_bytes());
        }
        raw.extend_from_slice(&sign.to_be_bytes());
        raw.extend_from_slice(&scale.to_be_bytes());
        for digit in digits {
            raw.extend_from_slice(&digit.to_be_bytes());
        }
        raw
    }

    #[test]
    fn numerics_read_as_postgresql_writes_them() {
        // 12345.678: digits 1, 2345, 6780; weight 1; scale 3.
        assert_eq!(
            numeric(&numeric_bytes(3, 1, 0, 3, &[1, 2345, 6780])).as_deref(),
            Some("12345.678")
        );
        // -0.0012: digits 12 at weight -1; scale 4.
        assert_eq!(
            numeric(&numeric_bytes(1, -1, 0x4000, 4, &[12])).as_deref(),
            Some("-0.0012")
        );
        // 1000000: digits 100 at weight 1 (100 0000); scale 0.
        assert_eq!(
            numeric(&numeric_bytes(1, 1, 0, 0, &[100])).as_deref(),
            Some("1000000")
        );
        assert_eq!(
            numeric(&numeric_bytes(0, 0, 0, 2, &[])).as_deref(),
            Some("0.00")
        );
        assert_eq!(
            numeric(&numeric_bytes(0, 0, 0xC000, 0, &[])).as_deref(),
            Some("NaN")
        );
        assert_eq!(numeric(&[0, 1]), None);
    }

    #[test]
    fn binary_values_are_shown() {
        assert_eq!(
            cell_of(&Type::INT4, Some(&(-7_i32).to_be_bytes()), 10),
            Cell::Number("-7".into())
        );
        assert_eq!(
            cell_of(&Type::BOOL, Some(&[1]), 10),
            Cell::Text("true".into())
        );
        assert_eq!(cell_of(&Type::TEXT, None, 10), Cell::Null);
        assert_eq!(
            cell_of(&Type::TEXT, Some("héllo".as_bytes()), 3),
            Cell::Text("hél".into())
        );
        assert_eq!(
            cell_of(&Type::DATE, Some(&1_i32.to_be_bytes()), 20),
            Cell::Text("2000-01-02".into())
        );
        assert_eq!(
            cell_of(
                &Type::TIMESTAMP,
                Some(&90_061_000_000_i64.to_be_bytes()),
                30
            ),
            Cell::Text("2000-01-02 01:01:01".into())
        );
        assert_eq!(
            cell_of(&Type::UUID, Some(&[0x12; 16]), 40),
            Cell::Text("12121212-1212-1212-1212-121212121212".into())
        );
        assert_eq!(
            cell_of(&Type::JSONB, Some(b"\x01{\"a\":1}"), 40),
            Cell::Text("{\"a\":1}".into())
        );
        assert_eq!(
            cell_of(&Type::POINT, Some(&[0, 1, 2]), 40),
            Cell::of_bytes(&[0, 1, 2], 40)
        );
    }
}
