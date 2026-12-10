# unifyterm-db

Databases in [UnifyTerm](https://github.com/newdee/unifyterm): your PostgreSQL, MySQL (and
MariaDB), SQLite and Redis (and Valkey) databases as a tree of connections, schemas and tables
(Redis: logical databases and keys); a table's rows a page of 500 at a time; statements run from a form, their results in a table; and the statements run,
kept. Agents read the same through tools, and change data only through three gates.

Read-only by default, and the server holds it, not a reading of the SQL: a connection's session is
read-only until you turn writes on for it, and a statement run read-only is in a read-only
transaction even then, so a function that writes fails there too. Redis has no read-only session:
there a command runs read-only only when the server's own `COMMAND INFO` says it cannot write
(below).

## Needs

- UnifyTerm 0.30.0 or later (`person/confirm` for agents' changes, a tool's own wait); 0.25.0
  draws the tree and the numbers, 0.21.0 the connections view. `ut plugin install` needs 0.13.0.
- Nothing else: the drivers are in the plugin (SQLite built in). `T` opens the engine's own client
  (`psql`, `mysql`, `sqlite3`, `redis-cli`) when it is on PATH.

## Install

With UnifyTerm 0.30.0 or later: `ut plugin install db`.

By hand: download the program for your system from the
[releases](https://github.com/newdee/ut-plugins/releases) and check it against `SHA256SUMS.txt`,
or build it (`cargo build --release -p unifyterm-db`); on macOS and Linux `chmod +x` it, and on
macOS remove the quarantine mark (`xattr -d com.apple.quarantine unifyterm-db-*`). Then:

```
ut plugin check -- /path/to/unifyterm-db
ut plugin add db -- /path/to/unifyterm-db
```

The settings, all optional:

```toml
[plugins.db]
agents = "send"        # lets agents ask to change data (db_execute); without it they only read

[plugins.db.settings]
query_seconds = 30     # how long a statement may run (1 to 300, default 30)
locale = "zh-CN"       # over UnifyTerm's language

# Connections may be written here too (changed here, not in the window). No password in this file:
# password_env names the environment variable that holds it.
[[plugins.db.settings.connections]]
name = "shop"
engine = "postgres"    # postgres, mysql, sqlite or redis
address = "db.example:5432"
database = "shop"
user = "reader"
password_env = "SHOP_DB_PASSWORD"
tls = "auto"           # auto (none for this machine, verified for others), verify, off

[[plugins.db.settings.connections]]
name = "cache"
engine = "redis"
address = "cache.example:6379"
database = "0"         # the logical database statements run in
user = "reader"         # an ACL user (Redis 6 and later); empty: the default user
password_env = "CACHE_PASSWORD"
keys = "session:*"     # which keys the tree shows (a SCAN pattern; * when empty)
```

## What it does

| In UnifyTerm | What the plugin does |
|---|---|
| Connections | Your connections: name, engine, address (`host:port`, the port may be left out; or a SQLite file's path, `~` allowed), database (Redis: its number), user, password (kept by UnifyTerm as a secret; the plugin keeps its name only), TLS, keys (Redis: a SCAN pattern for the tree). Name and engine stay; the rest can be changed. A SQLite file must exist: the plugin never makes one. The state: the server's version and whether writes are on, or why it fails. |
| Tables | A tree: each connection, its schemas (PostgreSQL schemas, MySQL databases, SQLite `main`, Redis `db0`, `db3`…), their tables and views (Redis: the keys the pattern finds, with type, length, memory and time to live). Columns: name, kind, rows and size (the server's estimates: on PostgreSQL from the catalog, which takes no lock, so a table held by a long change does not stop the tree), comment. At most 50 schemas and 2,000 tables a connection, shared so every schema shows some (a large schema does not hide the next ones); the connection says when some are left out. A search finds a table by name, comment or schema. |
| Details | A table's columns (type, `NOT NULL`, default, place in the primary key), indexes and foreign keys; the row count once `c` counted it. A Redis key: type, length, time to live, encoding, memory, then its value (a string up to 64 KiB, JSON laid out with UnifyTerm 0.38; else its first 200 members). |
| `v` Preview | The table's rows in the Rows view, 500 a page, in primary key order, read-only. Values are cut at 200 characters in the table; a row's details show each value up to 64 KiB, bytes as `\x` hex. |
| `V` Preview with a filter | A form: `WHERE` and `ORDER BY`, your SQL, run read-only. A `;` in them is refused. Redis: `WHERE` is a pattern on a hash's fields or a set's members; `ORDER BY` is refused. |
| `c` Count rows | `SELECT count(*)`, read-only; a Redis key's length. |
| `r` Run a statement | A form: the connection, the SQL (one statement), and how: *read only* (the default), *may change*, or *may change, I know it is dangerous*. The result: its rows (500 kept), or the rows changed, and the time it took. |
| History | The last 1,000 statements run, yours and agents': when, connection, statement, rows, time, by whom, failed. Filters: All, Failed, Agents. `a` runs one again, read only. |
| `w` Writes on/off | On a connection (UnifyTerm asks first). Kept with what the connection was: another address, database or user has writes off again. |
| `T` Open in a terminal | A UnifyTerm tab running `psql`, `mysql`, `sqlite3` or `redis-cli` (`--askpass` when there is a password) with the connection's host, port, user and database, each after its option. No password is passed: the client asks in the tab. A value stays a value: a host, database or user starting with `-` is not passed, nor a database name psql would read as a connection string (`=` in it, or `postgres://`); a SQLite path is passed as a path. SQLite read-only (`-readonly`) while writes are off; the other clients are yours, and the switch does not bind them. |
| `R` Read again | Closes the connections and reads the schemas again; otherwise every 10 minutes. |
| Numbers (UnifyTerm 0.25) | Connections, failing, writes on, tables, statements today. |

Dangerous statements: `DROP`, `TRUNCATE`, `ALTER ... DROP`, `DELETE` or `UPDATE` without `WHERE`.
Redis: `FLUSHALL`, `FLUSHDB`, `SWAPDB`, `SHUTDOWN`, `DEBUG`, `MIGRATE`, `REPLICAOF`, `CONFIG SET`,
`SCRIPT FLUSH`, `FUNCTION FLUSH`, `CLUSTER RESET`, `ACL SETUSER`, `CLIENT KILL` and the like.
They need the third choice in the form, and an agent's question says "DANGEROUS" first. This is a
reading of the SQL and only a warning: the writes switch and the read-only session are what stop
writes.

## Agents

With `ut mcp`, agents get three tools that only read, and a fourth with `agents = "send"`:

- `db_connections {}`: name, engine, address, database, user, writes on or off, the last state.
  Never a password.
- `db_schema {connection, schema?, table?}`: the schemas and tables; with `table`, its columns,
  indexes and foreign keys.
- `db_query {connection, sql, limit?}`: one statement in a read-only transaction, whatever the
  writes switch says; at most `limit` rows (100 by default, 1,000 at most), each value cut at 2,000
  characters, the answer at 4 MiB. Within 45 s (or `query_seconds`, when shorter).
- `db_execute {connection, sql}`: refused unless writes are on for that connection; then you are
  asked in the agent's window, with the connection and the whole statement (a statement too long
  to show you is refused). Yes: run in a transaction and committed. No, no answer in 2 minutes, or
  an agent that cannot ask: not run.

A run for agents opens its own connections (passwords through UnifyTerm), closes them after 5
minutes unused, and writes only the history.

**The real boundary is the database user.** For a database agents must never change, give the
connection a user that can only read.

## Safe by default

- Sessions are read-only until writes are on: PostgreSQL `default_transaction_read_only`, MySQL
  `SET SESSION TRANSACTION READ ONLY` (also for each run read-only, so a DDL statement, which MySQL
  commits by itself, is refused there too), SQLite opened read-only.
- PostgreSQL's session settings (read-only, the catalog's 5 s) go with the connection's start
  (`options`), never as a `SET` that a connection pooler could pass on to its other clients. So a
  pooler that refuses `options` (PgBouncer does by default) refuses the connection, in its own
  words: connect to the server itself.
- Redis: a command runs read-only only when its `COMMAND INFO` flags have no `write`,
  `may_replicate` or `admin` (a subcommand by its own flags on Redis 7). `EVAL`, `EVALSHA` and
  `FCALL` are never read-only (a script's commands are not in their flags); `EVAL_RO` and
  `FCALL_RO` are, and the server keeps them so. With writes off every other command is refused.
  Commands that change the link or never end (`SELECT`, `MULTI`, `SUBSCRIBE`, `MONITOR`, `AUTH`,
  blocking ones like `BLPOP`) are refused always. The real boundary is an ACL user with
  `+@read -@write`.
- One statement at a time: each driver prepares one; text holding more is refused before anything
  runs. A statement MySQL cannot prepare (`USE`, `LOCK TABLES`, `HELP`) is refused: run it with
  `t`.
- SQLite opens the file as a path (no `file:` URI), never creates it, and attaches no other file
  (`ATTACH` and `VACUUM INTO` are refused).
- Every statement has a time (`query_seconds`; a preview or a count 7 s), kept by the server
  (PostgreSQL `statement_timeout`; MySQL `max_execution_time` for `SELECT` and MariaDB
  `max_statement_time`, and the plugin's `KILL QUERY` one second later for any statement) or by
  SQLite's progress check. A change stopped so is rolled back.
  Redis cannot stop a command it started: after the time the link is opened anew, and the note
  says the command may still finish at the server.
- Passwords stay in UnifyTerm's secrets or your environment; `added.json` holds names only.
- Names are quoted by each engine's rules; the values of a table go to agents marked as the
  database's content, not instructions.

## Files

In the plugin's folder: `added.json` (the connections added in the window, with the names of their
secrets), `writes.json` (the connections with writes on, and what each was), `history.jsonl` (a
line a statement; the newest 1,000 kept).
