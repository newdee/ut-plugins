//! Redis (and Valkey, KeyDB, Dragonfly) behind the engines' shape (design 10): a schema is a
//! logical database (`db0`), a table is a key. Redis has no read-only session, so a command runs
//! read-only only when the server's own `COMMAND INFO` flags say so (no `write`, `may_replicate` or `admin`); with
//! writes off the link refuses every other command, whatever mode it is asked in.

use std::collections::{BTreeSet, HashMap};
use std::fmt::Write as _;
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result, bail};
use redis::{ConnectionAddr, IntoConnectionInfo as _, RedisConnectionInfo, Value as Reply};

use super::{Answer, Bounds, Cell, Column, Foreign, Index, Key, Mode, PageAsked, Table, Target};
use crate::sql::Engine;

/// Keys asked for in one step of a SCAN.
const SCAN_COUNT: usize = 1000;
/// How long the tree's SCAN of one database may take.
const SCAN_WITHIN: Duration = Duration::from_secs(10);
/// Keys asked about in one pipeline.
const PIPELINE: usize = 500;
/// The most members of a hash or a set read for a preview (then sorted and paged); and the
/// farthest a stream is paged.
pub const MEMBERS_MOST: usize = 50_000;
/// Members of a key shown in its details.
const DETAIL_MEMBERS: usize = 200;
/// How long the check that a link still works may take.
const PING_WITHIN: Duration = Duration::from_secs(2);
/// The least time a call is given (a zero read time means none at all to the driver).
const LEAST: Duration = Duration::from_millis(50);

/// Commands refused always: they change the link's state (another database, a transaction, the
/// protocol, the user) or never end (design 10).
const REFUSED: &[&str] = &[
    "SELECT",
    "MULTI",
    "EXEC",
    "DISCARD",
    "WATCH",
    "UNWATCH",
    "MONITOR",
    "SUBSCRIBE",
    "PSUBSCRIBE",
    "SSUBSCRIBE",
    "UNSUBSCRIBE",
    "PUNSUBSCRIBE",
    "SUNSUBSCRIBE",
    "SYNC",
    "PSYNC",
    "QUIT",
    "RESET",
    "HELLO",
    "AUTH",
];

/// Commands that run a script: what the script does is not in their flags.
const SCRIPT_RUNNERS: &[&str] = &["EVAL", "EVALSHA", "FCALL"];

/// How the server classes a command (`COMMAND INFO`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Class {
    /// Whether it runs read-only, as a read-only replica and `EVAL_RO` judge it: no `write` flag;
    /// also no `may_replicate` (PUBLISH, SCRIPT FLUSH) and no `admin` (CONFIG, CLIENT KILL,
    /// SHUTDOWN). Not the `readonly` flag: PING, INFO and ECHO, which only read, lack it.
    pub read_only: bool,
    pub blocking: bool,
}

impl Class {
    pub fn reads_only(self) -> bool {
        self.read_only
    }
}

// Four separate facts of the link (writes, cluster, no MEMORY USAGE, broken), each read alone.
#[allow(clippy::struct_excessive_bools)]
pub struct Redis {
    link: redis::Connection,
    writes: bool,
    /// The database statements run in.
    database: i64,
    /// The database the link is in now.
    selected: i64,
    /// Which keys the tree shows.
    pattern: String,
    /// A cluster node: one database, `db0`.
    cluster: bool,
    /// The server's `COMMAND INFO` answer for each command asked about, by its name: one ask a
    /// command, whatever its arguments.
    infos: HashMap<String, Reply>,
    /// The server has no `MEMORY USAGE`: not asked again.
    no_memory: bool,
    /// A call ran out of time: what the link reads next is not known.
    broken: bool,
}

/// Members of a hash or a set: each a field (a member) and its value (none for a set).
type Members = Vec<(Vec<u8>, Option<Vec<u8>>)>;

/// The database a schema names (`db3`: 3).
fn database_of(schema: &str) -> Result<i64> {
    schema
        .strip_prefix("db")
        .and_then(|n| n.parse::<i64>().ok())
        .filter(|n| *n >= 0)
        .with_context(|| format!("not a Redis database: {schema}"))
}

/// The connection's database: empty is 0.
pub fn database_number(text: &str) -> Option<i64> {
    let text = text.trim();
    if text.is_empty() {
        return Some(0);
    }
    text.parse::<i64>()
        .ok()
        .filter(|n| (0..=100_000).contains(n))
}

impl Redis {
    pub fn open(target: &Target, writes: bool, within: Duration) -> Result<Self> {
        let (host, port) = target.host_port()?;
        let database = database_number(&target.database)
            .with_context(|| format!("not a Redis database number: {}", target.database))?;
        let addr = if target.tls.used_for(&host) {
            ConnectionAddr::TcpTls {
                host,
                port,
                insecure: false,
                tls_params: None,
            }
        } else {
            ConnectionAddr::Tcp(host, port)
        };
        let mut settings = RedisConnectionInfo::default()
            .set_db(database)
            .set_skip_set_lib_name();
        if !target.user.is_empty() {
            settings = settings.set_username(&target.user);
        }
        if let Some(password) = &target.password {
            settings = settings.set_password(password);
        }
        let info = addr.into_connection_info()?.set_redis_settings(settings);
        let link = redis::Client::open(info)?.get_connection_with_timeout(within.max(LEAST))?;
        Ok(Self {
            link,
            writes,
            database,
            selected: database,
            pattern: if target.keys.trim().is_empty() {
                "*".to_owned()
            } else {
                target.keys.trim().to_owned()
            },
            cluster: false,
            infos: HashMap::new(),
            no_memory: false,
            broken: false,
        })
    }

    /// A link that lost its place (a call ran out of time, its answer may still come) sends
    /// nothing more: the next answer read would be that one, taken for another command's.
    fn usable(&self) -> Result<()> {
        if self.broken {
            bail!("the link to the server lost its place after a time out: read again");
        }
        Ok(())
    }

    /// Sends one command, answered within `within`; a time out leaves the link broken.
    fn call(&mut self, command: &redis::Cmd, within: Duration) -> Result<Reply> {
        self.usable()?;
        let within = within.max(LEAST);
        self.link.set_read_timeout(Some(within))?;
        self.link.set_write_timeout(Some(within))?;
        match command.query::<Reply>(&mut self.link) {
            Ok(reply) => Ok(reply),
            Err(error) => {
                if error.is_timeout() || error.is_io_error() || error.is_connection_dropped() {
                    self.broken = true;
                }
                if error.is_timeout() {
                    bail!(
                        "no answer in {} s: the command may still finish at the server",
                        within.as_secs().max(1)
                    );
                }
                Err(error.into())
            }
        }
    }

    fn pipeline(&mut self, pipe: &redis::Pipeline, within: Duration) -> Result<Vec<Reply>> {
        self.usable()?;
        let within = within.max(LEAST);
        self.link.set_read_timeout(Some(within))?;
        match pipe.query::<Vec<Reply>>(&mut self.link) {
            Ok(replies) => Ok(replies),
            Err(error) => {
                if error.is_timeout() || error.is_io_error() || error.is_connection_dropped() {
                    self.broken = true;
                }
                Err(error.into())
            }
        }
    }

    fn select(&mut self, database: i64, within: Duration) -> Result<()> {
        if self.selected != database {
            self.call(redis::cmd("SELECT").arg(database), within)?;
            self.selected = database;
        }
        Ok(())
    }

    fn kind_of(&mut self, key: &str, within: Duration) -> Result<String> {
        Ok(text_of(&self.call(redis::cmd("TYPE").arg(key), within)?))
    }

    /// The server's class of the command `words` begin with: a subcommand's own where the server
    /// has one (Redis 7, `name|sub`); none when the server does not know it.
    fn class_of(&mut self, words: &[String], within: Duration) -> Result<Option<Class>> {
        let name = words[0].to_ascii_lowercase();
        let sub = words.get(1).map(|sub| sub.to_ascii_lowercase());
        if !self.infos.contains_key(&name) {
            let reply = self
                .call(redis::cmd("COMMAND").arg("INFO").arg(&name), within)
                .context("the server does not say which commands only read (COMMAND INFO)")?;
            self.infos.insert(name.clone(), reply);
        }
        Ok(self
            .infos
            .get(&name)
            .and_then(|reply| class_in(reply, &name, sub.as_deref())))
    }

    /// Up to `most` members of a hash (`HSCAN`) or a set (`SSCAN`) matching `pattern`, sorted, each
    /// a field and its value (none for a set); and whether there were more.
    fn scanned(
        &mut self,
        key: &str,
        hash: bool,
        pattern: &str,
        most: usize,
        until: Instant,
    ) -> Result<(Members, bool)> {
        let mut found: BTreeSet<(Vec<u8>, Option<Vec<u8>>)> = BTreeSet::new();
        let mut cursor = 0_u64;
        let mut more = false;
        loop {
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                more = true;
                break;
            }
            let mut command = redis::cmd(if hash { "HSCAN" } else { "SSCAN" });
            command
                .arg(key)
                .arg(cursor)
                .arg("MATCH")
                .arg(pattern)
                .arg("COUNT")
                .arg(SCAN_COUNT);
            let (next, items) = scan_reply(&self.call(&command, left)?)?;
            if hash {
                for pair in items.chunks(2) {
                    if let [field, value] = pair {
                        found.insert((field.clone(), Some(value.clone())));
                    }
                }
            } else {
                found.extend(items.into_iter().map(|member| (member, None)));
            }
            if found.len() > most {
                more = true;
                break;
            }
            cursor = next;
            if cursor == 0 {
                break;
            }
        }
        let mut found: Vec<_> = found.into_iter().collect();
        found.truncate(most);
        Ok((found, more))
    }

    /// A key's length by its type; none for a type with no length the plugin knows.
    fn length_command(kind: &str) -> Option<&'static str> {
        Some(match kind {
            "string" => "STRLEN",
            "hash" => "HLEN",
            "list" => "LLEN",
            "set" => "SCARD",
            "zset" => "ZCARD",
            "stream" => "XLEN",
            _ => return None,
        })
    }

    fn length(&mut self, key: &str, kind: &str, within: Duration) -> Result<Option<i64>> {
        match Self::length_command(kind) {
            Some(command) => Ok(int_of(&self.call(redis::cmd(command).arg(key), within)?)),
            None => Ok(None),
        }
    }

    fn memory(&mut self, key: &str, within: Duration) -> Option<i64> {
        if self.no_memory {
            return None;
        }
        let asked = self.call(
            redis::cmd("MEMORY")
                .arg("USAGE")
                .arg(key)
                .arg("SAMPLES")
                .arg(5),
            within,
        );
        if let Ok(reply) = asked {
            return int_of(&reply);
        }
        // Refused by the server (not there, or not allowed): not asked again.
        self.no_memory = !self.broken;
        None
    }
}

impl super::Connection for Redis {
    fn engine(&self) -> Engine {
        Engine::Redis
    }

    fn version(&mut self) -> Result<String> {
        let info = text_of(&self.call(redis::cmd("INFO").arg("server"), super::CATALOG_WITHIN)?);
        let field = |name: &str| {
            info.lines()
                .find_map(|line| line.trim().strip_prefix(&format!("{name}:")))
                .map(str::to_owned)
        };
        self.cluster = field("redis_mode").as_deref() == Some("cluster");
        let named = field("valkey_version")
            .map(|version| format!("Valkey {version}"))
            .or_else(|| field("dragonfly_version").map(|version| format!("Dragonfly {version}")))
            .or_else(|| field("redis_version").map(|version| format!("Redis {version}")))
            .unwrap_or_else(|| "Redis".to_owned());
        Ok(if self.cluster {
            format!("{named} (cluster node)")
        } else {
            named
        })
    }

    fn schemas(&mut self) -> Result<Vec<String>> {
        if self.cluster {
            return Ok(vec!["db0".to_owned()]);
        }
        let info = text_of(&self.call(redis::cmd("INFO").arg("keyspace"), super::CATALOG_WITHIN)?);
        let mut numbers: BTreeSet<i64> = info
            .lines()
            .filter_map(|line| line.trim().split_once(':'))
            .filter_map(|(name, _)| name.strip_prefix("db")?.parse::<i64>().ok())
            .collect();
        numbers.insert(self.database);
        Ok(numbers.into_iter().map(|n| format!("db{n}")).collect())
    }

    fn tables(&mut self, schema: &str, most: usize) -> Result<Vec<Table>> {
        let database = database_of(schema)?;
        self.select(database, super::CATALOG_WITHIN)?;
        let until = Instant::now() + SCAN_WITHIN;
        let mut names: BTreeSet<String> = BTreeSet::new();
        let mut cursor = 0_u64;
        while names.len() < most {
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            let mut command = redis::cmd("SCAN");
            command
                .arg(cursor)
                .arg("MATCH")
                .arg(&self.pattern)
                .arg("COUNT")
                .arg(SCAN_COUNT);
            let (next, keys) = scan_reply(&self.call(&command, left.min(super::CATALOG_WITHIN))?)?;
            names.extend(
                keys.iter()
                    .map(|key| String::from_utf8_lossy(key).into_owned()),
            );
            cursor = next;
            if cursor == 0 {
                break;
            }
        }
        let names: Vec<String> = names.into_iter().take(most).collect();
        let mut tables = Vec::with_capacity(names.len());
        for batch in names.chunks(PIPELINE) {
            let mut about = redis::pipe();
            about.ignore_errors();
            for name in batch {
                about.cmd("TYPE").arg(name).cmd("PTTL").arg(name);
            }
            let replies = self.pipeline(&about, super::CATALOG_WITHIN)?;
            let kinds: Vec<String> = replies.iter().step_by(2).map(text_of).collect();
            let expires: Vec<Option<i64>> = replies.iter().skip(1).step_by(2).map(int_of).collect();
            let mut lengths = redis::pipe();
            lengths.ignore_errors();
            for (name, kind) in batch.iter().zip(&kinds) {
                lengths
                    .cmd(Self::length_command(kind).unwrap_or("TYPE"))
                    .arg(name);
            }
            let lengths: Vec<Option<i64>> = self
                .pipeline(&lengths, super::CATALOG_WITHIN)?
                .iter()
                .map(int_of)
                .collect();
            let memory: Vec<Option<i64>> = if self.no_memory {
                vec![None; batch.len()]
            } else {
                let mut memory = redis::pipe();
                memory.ignore_errors();
                for name in batch {
                    memory
                        .cmd("MEMORY")
                        .arg("USAGE")
                        .arg(name)
                        .arg("SAMPLES")
                        .arg(5);
                }
                let replies = self.pipeline(&memory, super::CATALOG_WITHIN)?;
                if replies
                    .iter()
                    .all(|reply| matches!(reply, Reply::ServerError(_)))
                {
                    self.no_memory = true;
                }
                replies.iter().map(int_of).collect()
            };
            for (n, name) in batch.iter().enumerate() {
                let kind = kinds.get(n).cloned().unwrap_or_default();
                tables.push(Table {
                    schema: schema.to_owned(),
                    name: name.clone(),
                    view: false,
                    rows: lengths.get(n).copied().flatten(),
                    bytes: memory.get(n).copied().flatten(),
                    comment: String::new(),
                    // A key gone since the SCAN: `none`, shown as it is.
                    kind: Some(kind),
                    expires_in: expires.get(n).copied().flatten().filter(|ms| *ms >= 0),
                });
            }
        }
        Ok(tables)
    }

    fn columns(&mut self, schema: &str, table: &str) -> Result<Vec<Column>> {
        self.select(database_of(schema)?, super::CATALOG_WITHIN)?;
        let kind = self.kind_of(table, super::CATALOG_WITHIN)?;
        Ok(columns_of(&kind)
            .iter()
            .map(|(name, kind)| Column {
                name: (*name).to_owned(),
                kind: (*kind).to_owned(),
                nullable: false,
                default: None,
                key: None,
            })
            .collect())
    }

    fn indexes(&mut self, _: &str, _: &str) -> Result<Vec<Index>> {
        Ok(Vec::new())
    }

    fn foreign_keys(&mut self, _: &str, _: &str) -> Result<Vec<Foreign>> {
        Ok(Vec::new())
    }

    #[allow(clippy::too_many_lines)]
    fn page(&mut self, asked: &PageAsked<'_>, bounds: Bounds) -> Result<Answer> {
        let until = Instant::now() + bounds.within;
        let left = || until.saturating_duration_since(Instant::now());
        self.select(database_of(asked.schema)?, left())?;
        let key = asked.table;
        let kind = self.kind_of(key, left())?;
        let columns: Vec<(String, String)> = columns_of(&kind)
            .iter()
            .map(|(name, kind)| ((*name).to_owned(), (*kind).to_owned()))
            .collect();
        if columns.is_empty() {
            bail!("{key}: no such key, or a type the plugin cannot show ({kind})");
        }
        let filter = asked.filter.trim();
        if !filter.is_empty() && kind != "hash" && kind != "set" {
            bail!("a pattern filters a hash's fields or a set's members only; {key} is a {kind}");
        }
        let (offset, rows) = (asked.offset, bounds.rows);
        let past = offset.saturating_add(rows);
        let value = |bytes: &[u8]| cell_of(bytes, bounds.value);
        let mut answer = Answer {
            columns,
            ..Answer::default()
        };
        match kind.as_str() {
            "string" => {
                if offset == 0 {
                    // The start of the value only (a string may be 512 MB): enough bytes for
                    // more characters than a cell shows, so a longer value still ends with `…`.
                    let last = bounds.value.saturating_mul(4).saturating_add(3);
                    let reply =
                        self.call(redis::cmd("GETRANGE").arg(key).arg(0).arg(last), left())?;
                    let read = bytes_of(&reply).unwrap_or_default();
                    let cut = read.len() > last;
                    let cell = if let Some(text) = ut_plugin_kit::text::utf8_of(&read, cut) {
                        Cell::Text(ut_plugin_kit::text::shortened(text, bounds.value))
                    } else {
                        let mut cell = Cell::of_bytes(&read, bounds.value);
                        // The whole value's length, not the bytes read of it.
                        if let (true, Cell::Bytes { bytes, .. }) = (cut, &mut cell)
                            && let Some(whole) = self.length(key, "string", left())?
                        {
                            *bytes = usize::try_from(whole).unwrap_or(usize::MAX);
                        }
                        cell
                    };
                    answer.rows.push(vec![cell]);
                }
            }
            "list" => {
                let reply =
                    self.call(redis::cmd("LRANGE").arg(key).arg(offset).arg(past), left())?;
                for (n, item) in items_of(&reply).iter().enumerate() {
                    answer.rows.push(vec![
                        Cell::Number((offset + n).to_string()),
                        reply_cell(item, bounds.value),
                    ]);
                }
            }
            "zset" => {
                let reply = self.call(
                    redis::cmd("ZRANGE")
                        .arg(key)
                        .arg(offset)
                        .arg(past)
                        .arg("WITHSCORES"),
                    left(),
                )?;
                for pair in items_of(&reply).chunks(2) {
                    if let [member, score] = pair {
                        answer.rows.push(vec![
                            reply_cell(member, bounds.value),
                            Cell::Number(text_of(score)),
                        ]);
                    }
                }
            }
            "stream" => {
                if past >= MEMBERS_MOST {
                    bail!("a stream is shown up to its first {MEMBERS_MOST} entries");
                }
                let reply = self.call(
                    redis::cmd("XRANGE")
                        .arg(key)
                        .arg("-")
                        .arg("+")
                        .arg("COUNT")
                        .arg(past + 1),
                    left(),
                )?;
                for entry in items_of(&reply).iter().skip(offset) {
                    let parts = items_of(entry);
                    let id = parts.first().map(text_of).unwrap_or_default();
                    let fields = parts.get(1).map(|fields| json_text(fields, bounds.value));
                    answer
                        .rows
                        .push(vec![Cell::Text(id), Cell::Text(fields.unwrap_or_default())]);
                }
            }
            "hash" | "set" => {
                let pattern = if filter.is_empty() { "*" } else { filter };
                let (members, more) =
                    self.scanned(key, kind == "hash", pattern, MEMBERS_MOST, until)?;
                for (member, field_value) in members.iter().skip(offset).take(rows + 1) {
                    let mut row = vec![value(member)];
                    if let Some(field_value) = field_value {
                        row.push(value(field_value));
                    }
                    answer.rows.push(row);
                }
                answer.more = more && answer.rows.len() <= rows;
            }
            _ => unreachable!("columns_of knows only these"),
        }
        if answer.rows.len() > rows {
            answer.rows.truncate(rows);
            answer.more = true;
        }
        Ok(answer)
    }

    fn count(&mut self, schema: &str, table: &str, bounds: Bounds) -> Result<Answer> {
        self.select(database_of(schema)?, bounds.within)?;
        let kind = self.kind_of(table, bounds.within)?;
        let length = self
            .length(table, &kind, bounds.within)?
            .with_context(|| format!("{table}: no such key, or a type with no length ({kind})"))?;
        Ok(Answer {
            columns: vec![("count".to_owned(), "integer".to_owned())],
            rows: vec![vec![Cell::Number(length.to_string())]],
            affected: None,
            more: false,
        })
    }

    fn key(&mut self, schema: &str, table: &str, most: usize) -> Result<Option<Key>> {
        let within = super::CATALOG_WITHIN;
        self.select(database_of(schema)?, within)?;
        let kind = self.kind_of(table, within)?;
        if kind == "none" {
            bail!("{table}: no such key (gone since it was read?)");
        }
        let length = self.length(table, &kind, within)?;
        let expires_in =
            int_of(&self.call(redis::cmd("PTTL").arg(table), within)?).filter(|ms| *ms >= 0);
        let encoding = self
            .call(redis::cmd("OBJECT").arg("ENCODING").arg(table), within)
            .map(|reply| text_of(&reply))
            .unwrap_or_default();
        let bytes = self.memory(table, within);
        let mut value = String::new();
        let mut json = false;
        match kind.as_str() {
            "string" => {
                let reply =
                    self.call(redis::cmd("GETRANGE").arg(table).arg(0).arg(most), within)?;
                let whole = bytes_of(&reply).unwrap_or_default();
                // GETRANGE 0 most gives most + 1 bytes of a longer value.
                let cut = whole.len() > most;
                match ut_plugin_kit::text::utf8_of(&whole, cut) {
                    Some(text) => {
                        json = serde_json::from_str::<serde_json::Value>(text)
                            .is_ok_and(|parsed| parsed.is_object() || parsed.is_array());
                        value = ut_plugin_kit::text::shortened(text, most);
                        // Cut by bytes: fewer characters than `most` may be left, cut all the same.
                        if cut && !value.ends_with('…') {
                            value.push('…');
                        }
                    }
                    None => value = Cell::of_bytes(&whole, most).shown(most * 2 + 2),
                }
            }
            "list" | "zset" | "hash" | "set" | "stream" => {
                let answer = self.page(
                    &PageAsked {
                        schema,
                        table,
                        filter: "",
                        order: "",
                        keys: &[],
                        offset: 0,
                    },
                    Bounds {
                        rows: DETAIL_MEMBERS,
                        value: 500,
                        within,
                    },
                )?;
                for row in &answer.rows {
                    let cells: Vec<String> = row.iter().map(|cell| cell.shown(500)).collect();
                    let _ = writeln!(value, "{}", cells.join("  "));
                }
                if answer.more {
                    value.push('…');
                }
            }
            _ => {}
        }
        Ok(Some(Key {
            kind,
            length,
            expires_in,
            encoding,
            bytes,
            value,
            json,
        }))
    }

    fn run(&mut self, sql: &str, mode: Mode, bounds: Bounds) -> Result<Answer> {
        let words = command_words(sql).map_err(|why| anyhow::anyhow!("{why}"))?;
        let name = words[0].to_ascii_uppercase();
        let sub = words.get(1).map(|sub| sub.to_ascii_uppercase());
        if REFUSED.contains(&name.as_str()) || (name == "CLIENT" && sub.as_deref() == Some("REPLY"))
        {
            bail!(
                "{name} is not run here: it changes the link (its database, a transaction, the user) or never ends"
            );
        }
        let until = Instant::now() + bounds.within;
        let left = || until.saturating_duration_since(Instant::now());
        let class = self.class_of(&words, left())?;
        if class.is_some_and(|class| class.blocking) {
            bail!("{name} waits for data (the server marks it blocking): it would hold the link");
        }
        // A script's own commands are not in its runner's flags (Redis before 6.2 marks EVAL
        // neither write nor may_replicate): a script may change data unless run by an `_RO` form,
        // which the server holds to reading.
        let script = SCRIPT_RUNNERS.contains(&name.as_str());
        let reads_only = !script && class.is_some_and(Class::reads_only);
        if !reads_only {
            let why = if script {
                format!(
                    "{name} runs a script, which may change data (EVAL_RO, EVALSHA_RO and FCALL_RO only read)"
                )
            } else if class.is_none() {
                format!("the server does not know {name}")
            } else {
                format!("{name} may change data (the server does not mark it read-only)")
            };
            if !self.writes {
                bail!("{why}: writes are off for this connection");
            }
            if mode == Mode::ReadOnly {
                bail!("{why}: run it as \"may change\"");
            }
        }
        self.select(self.database, left())?;
        let mut command = redis::cmd(&words[0]);
        for word in &words[1..] {
            command.arg(word);
        }
        let reply = self.call(&command, left())?;
        Ok(answer_of(&reply, bounds))
    }

    fn alive(&mut self) -> bool {
        !self.broken && self.call(&redis::cmd("PING"), PING_WITHIN).is_ok()
    }

    fn table_name(&self, _: &str, table: &str) -> String {
        table.to_owned()
    }
}

/// The columns a key of `kind` is shown in; none for a type the plugin cannot show.
fn columns_of(kind: &str) -> &'static [(&'static str, &'static str)] {
    match kind {
        "string" => &[("value", "string")],
        "hash" => &[("field", "string"), ("value", "string")],
        "list" => &[("index", "integer"), ("value", "string")],
        "set" => &[("member", "string")],
        "zset" => &[("member", "string"), ("score", "double")],
        "stream" => &[("id", "string"), ("fields", "string")],
        _ => &[],
    }
}

/// The class of `name` (and of `sub`, where the server lists subcommands) in a `COMMAND INFO`
/// reply; none for a command (or subcommand) the server does not know.
pub fn class_in(reply: &Reply, name: &str, sub: Option<&str>) -> Option<Class> {
    let entry = items_of(reply).into_iter().next()?;
    let parts = items_of(&entry);
    if parts.is_empty() {
        return None;
    }
    // Redis 7: the 10th part lists the subcommands, each an entry of its own.
    if let (Some(sub), Some(subcommands)) = (sub, parts.get(9)) {
        let subcommands = items_of(subcommands);
        if !subcommands.is_empty() {
            let wanted = format!("{name}|{sub}");
            let found = subcommands.iter().find(|each| {
                items_of(each)
                    .first()
                    .is_some_and(|named| text_of(named).eq_ignore_ascii_case(&wanted))
            })?;
            return Some(class_of_flags(items_of(found).get(2)?));
        }
    }
    Some(class_of_flags(parts.get(2)?))
}

fn class_of_flags(flags: &Reply) -> Class {
    let flags: Vec<String> = items_of(flags)
        .iter()
        .map(|flag| text_of(flag).to_ascii_lowercase())
        .collect();
    let has = |wanted: &str| flags.iter().any(|flag| flag == wanted);
    Class {
        read_only: !has("write") && !has("may_replicate") && !has("admin"),
        blocking: has("blocking"),
    }
}

/// A command's words, quoted as in a shell (the shlex crate: `"a b"`, `'a b'`, `\` escapes). One
/// command: more than one line is refused.
pub fn command_words(text: &str) -> Result<Vec<String>, &'static str> {
    let text = text.trim();
    if text.lines().filter(|line| !line.trim().is_empty()).count() > 1 {
        return Err("one command at a time: more than one line is not run");
    }
    let words = shlex::split(text).ok_or("a quote is not closed")?;
    if words.is_empty() {
        return Err("no command");
    }
    Ok(words)
}
/// Why a command is dangerous, when it is (design 10).
pub fn dangerous(text: &str) -> Option<&'static str> {
    let words = command_words(text).ok()?;
    let word = |n: usize| {
        words
            .get(n)
            .map(|word| word.to_ascii_uppercase())
            .unwrap_or_default()
    };
    let (name, sub) = (word(0), word(1));
    Some(match (name.as_str(), sub.as_str()) {
        ("FLUSHALL", _) => "FLUSHALL",
        ("FLUSHDB", _) => "FLUSHDB",
        ("SWAPDB", _) => "SWAPDB",
        ("SHUTDOWN", _) => "SHUTDOWN",
        ("DEBUG", _) => "DEBUG",
        ("MIGRATE", _) => "MIGRATE",
        ("REPLICAOF" | "SLAVEOF", _) => "REPLICAOF",
        ("CONFIG", "SET" | "REWRITE" | "RESETSTAT") => "CONFIG",
        ("SCRIPT", "FLUSH") => "SCRIPT FLUSH",
        ("FUNCTION", "FLUSH" | "DELETE" | "RESTORE") => "FUNCTION",
        ("CLUSTER", "RESET" | "FAILOVER" | "FORGET") => "CLUSTER",
        ("ACL", "SETUSER" | "DELUSER") => "ACL",
        ("CLIENT", "KILL") => "CLIENT KILL",
        _ => return None,
    })
}

/// A reply as rows: a scalar, one row; an array (or a set), a row each; a map, a key and a value
/// each. A nested array is one value, as JSON text.
pub fn answer_of(reply: &Reply, bounds: Bounds) -> Answer {
    let mut answer = Answer::default();
    match reply {
        Reply::Array(items) | Reply::Set(items) => {
            answer.columns = vec![("value".to_owned(), String::new())];
            for item in items.iter().take(bounds.rows) {
                answer.rows.push(vec![reply_cell(item, bounds.value)]);
            }
            answer.more = items.len() > bounds.rows;
        }
        Reply::Map(pairs) => {
            answer.columns = vec![
                ("key".to_owned(), String::new()),
                ("value".to_owned(), String::new()),
            ];
            for (key, value) in pairs.iter().take(bounds.rows) {
                answer.rows.push(vec![
                    reply_cell(key, bounds.value),
                    reply_cell(value, bounds.value),
                ]);
            }
            answer.more = pairs.len() > bounds.rows;
        }
        scalar => {
            answer.columns = vec![("value".to_owned(), String::new())];
            answer.rows.push(vec![reply_cell(scalar, bounds.value)]);
        }
    }
    answer
}

/// One value of a reply, as shown: text cut to `most` characters, bytes as hex.
fn reply_cell(reply: &Reply, most: usize) -> Cell {
    match reply {
        Reply::Nil => Cell::Null,
        Reply::Int(n) => Cell::Number(n.to_string()),
        Reply::Double(n) => Cell::Number(n.to_string()),
        Reply::BulkString(bytes) => cell_of(bytes, most),
        Reply::Okay => Cell::Text("OK".to_owned()),
        Reply::SimpleString(text) | Reply::VerbatimString { text, .. } => {
            Cell::Text(ut_plugin_kit::text::shortened(text, most))
        }
        Reply::Boolean(yes) => Cell::Text(yes.to_string()),
        nested => Cell::Text(json_text(nested, most)),
    }
}

fn cell_of(bytes: &[u8], most: usize) -> Cell {
    match std::str::from_utf8(bytes) {
        Ok(text) => Cell::Text(ut_plugin_kit::text::shortened(text, most)),
        Err(_) => Cell::of_bytes(bytes, most),
    }
}

/// A reply as JSON text, cut to `most` characters.
fn json_text(reply: &Reply, most: usize) -> String {
    ut_plugin_kit::text::shortened(&json_of(reply).to_string(), most)
}

fn json_of(reply: &Reply) -> serde_json::Value {
    use serde_json::Value as Json;
    match reply {
        Reply::Nil => Json::Null,
        Reply::Int(n) => Json::from(*n),
        Reply::Double(n) => Json::from(*n),
        Reply::Boolean(yes) => Json::from(*yes),
        Reply::BulkString(bytes) => Json::from(String::from_utf8_lossy(bytes).into_owned()),
        Reply::Okay => Json::from("OK"),
        Reply::SimpleString(text) | Reply::VerbatimString { text, .. } => Json::from(text.clone()),
        Reply::Array(items) | Reply::Set(items) => Json::Array(items.iter().map(json_of).collect()),
        Reply::Map(pairs) => Json::Object(
            pairs
                .iter()
                .map(|(key, value)| (text_of(key), json_of(value)))
                .collect(),
        ),
        other => Json::from(format!("{other:?}")),
    }
}

/// A reply's items: an array's or a set's; none for anything else.
fn items_of(reply: &Reply) -> Vec<Reply> {
    match reply {
        Reply::Array(items) | Reply::Set(items) => items.clone(),
        _ => Vec::new(),
    }
}

fn bytes_of(reply: &Reply) -> Option<Vec<u8>> {
    match reply {
        Reply::BulkString(bytes) => Some(bytes.clone()),
        Reply::SimpleString(text) | Reply::VerbatimString { text, .. } => {
            Some(text.clone().into_bytes())
        }
        Reply::Okay => Some(b"OK".to_vec()),
        _ => None,
    }
}

/// A reply as text: a string's, a number's; empty for anything else.
fn text_of(reply: &Reply) -> String {
    match reply {
        Reply::Int(n) => n.to_string(),
        Reply::Double(n) => n.to_string(),
        other => bytes_of(other)
            .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
            .unwrap_or_default(),
    }
}

fn int_of(reply: &Reply) -> Option<i64> {
    match reply {
        Reply::Int(n) => Some(*n),
        other => text_of(other).trim().parse().ok(),
    }
}

/// A SCAN-like reply: the next cursor and the items.
fn scan_reply(reply: &Reply) -> Result<(u64, Vec<Vec<u8>>)> {
    let parts = items_of(reply);
    let (Some(cursor), Some(items)) = (parts.first(), parts.get(1)) else {
        bail!("an answer to SCAN not understood");
    };
    let cursor = text_of(cursor)
        .parse::<u64>()
        .context("an answer to SCAN not understood")?;
    Ok((
        cursor,
        items_of(items).iter().filter_map(bytes_of).collect(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bulk(text: &str) -> Reply {
        Reply::BulkString(text.as_bytes().to_vec())
    }

    fn status(text: &str) -> Reply {
        Reply::SimpleString(text.to_owned())
    }

    /// A `COMMAND INFO` entry: name, arity, flags, and (Redis 7) subcommands at the 10th place.
    fn entry(name: &str, flags: &[&str], subcommands: Vec<Reply>) -> Reply {
        let mut parts = vec![
            bulk(name),
            Reply::Int(-1),
            Reply::Array(flags.iter().map(|flag| status(flag)).collect()),
            Reply::Int(0),
            Reply::Int(0),
            Reply::Int(0),
            Reply::Array(vec![]),
            Reply::Array(vec![]),
            Reply::Array(vec![]),
        ];
        parts.push(Reply::Array(subcommands));
        Reply::Array(parts)
    }

    #[test]
    fn commands_are_split_as_a_shell_splits_them() {
        let words = |text: &str| command_words(text).expect("read");
        assert_eq!(words("GET  user:1 "), ["GET", "user:1"]);
        assert_eq!(
            words(r#"SET "a b" "say \"hi\"""#),
            ["SET", "a b", "say \"hi\""]
        );
        assert_eq!(words("SET k 'it is'"), ["SET", "k", "it is"]);
        assert_eq!(words("GET 键"), ["GET", "键"]);
        // A blank line around one command is still one command.
        assert_eq!(words("\n  GET a  \n"), ["GET", "a"]);
        for bad in ["", "   ", "GET \"open", "GET 'open", "GET a\nDEL a"] {
            assert!(command_words(bad).is_err(), "{bad:?}");
        }
    }
    #[test]
    #[allow(clippy::too_many_lines)]
    fn the_server_s_flags_say_what_only_reads() {
        let get = Reply::Array(vec![entry("get", &["readonly", "fast"], vec![])]);
        assert_eq!(
            class_in(&get, "get", None).map(Class::reads_only),
            Some(true)
        );
        let set = Reply::Array(vec![entry("set", &["write", "denyoom"], vec![])]);
        assert_eq!(
            class_in(&set, "set", None).map(Class::reads_only),
            Some(false)
        );
        let blpop = Reply::Array(vec![entry("blpop", &["write", "blocking"], vec![])]);
        assert!(class_in(&blpop, "blpop", None).expect("known").blocking);
        // Not known to the server: a nil entry.
        assert_eq!(
            class_in(&Reply::Array(vec![Reply::Nil]), "nope", None),
            None
        );
        // Redis 7: a container's subcommand by its own flags.
        let config = Reply::Array(vec![entry(
            "config",
            &[],
            vec![
                entry(
                    "config|get",
                    &["admin", "noscript", "loading", "stale"],
                    vec![],
                ),
                entry(
                    "config|set",
                    &["admin", "noscript", "loading", "stale"],
                    vec![],
                ),
            ],
        )]);
        assert_eq!(
            class_in(&config, "config", Some("get")).map(Class::reads_only),
            Some(false),
            "admin, not readonly"
        );
        let object = Reply::Array(vec![entry(
            "object",
            &[],
            vec![entry("object|encoding", &["readonly"], vec![])],
        )]);
        assert_eq!(
            class_in(&object, "object", Some("encoding")).map(Class::reads_only),
            Some(true)
        );
        assert_eq!(
            class_in(&object, "object", Some("nope")),
            None,
            "a subcommand not known"
        );
        // Redis 6: no subcommands; the container's flags.
        let old = Reply::Array(vec![Reply::Array(vec![
            bulk("object"),
            Reply::Int(-2),
            Reply::Array(vec![status("readonly")]),
            Reply::Int(2),
            Reply::Int(2),
            Reply::Int(1),
        ])]);
        assert_eq!(
            class_in(&old, "object", Some("encoding")).map(Class::reads_only),
            Some(true)
        );
        // Flags that say both: not read-only.
        let both = Reply::Array(vec![entry("x", &["readonly", "write"], vec![])]);
        assert_eq!(
            class_in(&both, "x", None).map(Class::reads_only),
            Some(false)
        );
        // Redis 7's PING and INFO have no `readonly` flag, yet only read.
        for (name, flags) in [
            ("ping", &["fast", "sentinel"][..]),
            ("info", &["loading", "stale", "sentinel"][..]),
        ] {
            let entry = Reply::Array(vec![entry(name, flags, vec![])]);
            assert_eq!(
                class_in(&entry, name, None).map(Class::reads_only),
                Some(true),
                "{name}"
            );
        }
        // PUBLISH replicates; EVAL may write; EVAL_RO is read-only.
        for (name, flags, reads) in [
            (
                "publish",
                &["pubsub", "loading", "stale", "fast", "may_replicate"][..],
                false,
            ),
            (
                "eval",
                &[
                    "noscript",
                    "stale",
                    "skip_monitor",
                    "may_replicate",
                    "no_mandatory_keys",
                ][..],
                false,
            ),
            (
                "eval_ro",
                &[
                    "noscript",
                    "stale",
                    "skip_monitor",
                    "no_mandatory_keys",
                    "readonly",
                ][..],
                true,
            ),
        ] {
            let entry = Reply::Array(vec![entry(name, flags, vec![])]);
            assert_eq!(
                class_in(&entry, name, None).map(Class::reads_only),
                Some(reads),
                "{name}"
            );
        }
    }

    #[test]
    fn dangerous_commands_are_named() {
        for (text, why) in [
            ("flushall", "FLUSHALL"),
            ("FLUSHDB ASYNC", "FLUSHDB"),
            ("config set maxmemory 1", "CONFIG"),
            ("script flush", "SCRIPT FLUSH"),
            ("client kill id 3", "CLIENT KILL"),
            ("slaveof no one", "REPLICAOF"),
        ] {
            assert_eq!(dangerous(text), Some(why), "{text}");
        }
        for text in [
            "get a",
            "config get maxmemory",
            "del a",
            "client list",
            "\"flushall\"x",
        ] {
            assert_eq!(dangerous(text), None, "{text}");
        }
    }

    #[test]
    fn replies_are_rows() {
        let bounds = Bounds {
            rows: 2,
            value: 5,
            within: Duration::from_secs(1),
        };
        let one = answer_of(&bulk("hello world"), bounds);
        assert_eq!(one.columns.len(), 1);
        assert_eq!(one.rows[0][0].shown(100), "hello…");
        assert_eq!(answer_of(&Reply::Nil, bounds).rows, vec![vec![Cell::Null]]);
        assert_eq!(
            answer_of(&Reply::Int(3), bounds).rows,
            vec![vec![Cell::Number("3".into())]]
        );
        let many = answer_of(&Reply::Array(vec![bulk("a"), bulk("b"), bulk("c")]), bounds);
        assert_eq!((many.rows.len(), many.more), (2, true));
        let nested = answer_of(
            &Reply::Array(vec![Reply::Array(vec![bulk("1"), Reply::Int(2)])]),
            Bounds {
                value: 100,
                ..bounds
            },
        );
        assert_eq!(nested.rows[0][0].shown(100), r#"["1",2]"#);
        let binary = answer_of(&Reply::BulkString(vec![0xff, 0x00]), bounds);
        assert_eq!(binary.rows[0][0].shown(100), "\\xff00");
        let map = answer_of(&Reply::Map(vec![(bulk("k"), bulk("v"))]), bounds);
        assert_eq!(map.columns.len(), 2);
    }

    #[test]
    fn databases_are_numbers() {
        assert_eq!(database_number(""), Some(0));
        assert_eq!(database_number(" 3 "), Some(3));
        assert_eq!(database_number("-1"), None);
        assert_eq!(database_number("app"), None);
        assert_eq!(database_of("db12").expect("a database"), 12);
        assert!(database_of("public").is_err());
    }

    /// A server that answers each command 300 ms late: the first call runs out of time, and its
    /// late `+PONG` must never be taken as the next command's answer.
    #[test]
    fn a_link_that_ran_out_of_time_sends_nothing_more() {
        use std::io::{Read as _, Write as _};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("a port");
        let port = listener.local_addr().expect("its address").port();
        std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("a link");
            let mut buffer = [0_u8; 512];
            while stream.read(&mut buffer).is_ok_and(|read| read > 0) {
                std::thread::sleep(Duration::from_millis(300));
                let _ = stream.write_all(b"+PONG\r\n");
            }
        });
        let target = Target {
            engine: Engine::Redis,
            address: format!("127.0.0.1:{port}"),
            database: String::new(),
            user: String::new(),
            password: None,
            tls: super::super::Tls::Off,
            keys: String::new(),
        };
        let mut link = Redis::open(&target, false, Duration::from_secs(2)).expect("open");
        let late = link
            .call(&redis::cmd("PING"), Duration::from_millis(100))
            .expect_err("too late");
        assert!(late.to_string().contains("no answer"), "{late}");
        std::thread::sleep(Duration::from_millis(400));
        let refused = link
            .call(redis::cmd("GET").arg("k"), Duration::from_secs(1))
            .expect_err("not sent");
        assert!(refused.to_string().contains("lost its place"), "{refused}");
        assert!(!super::super::Connection::alive(&mut link));
    }
}
