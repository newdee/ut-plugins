# Design: the database plugin (db 0.1.0)

## 1. What it solves

A person who works with databases from a terminal switches to another program to look at a
table, and an agent working beside them has no safe way to read one. The plugin puts the
databases in UnifyTerm: the person browses schemas and previews tables in the window, runs
statements, and keeps what ran; agents read through tools, and change data only through three
gates, as mcp 0.2 calls tools.

Ideas taken from sqlmux (MIT, 0.12.0 read on 2026-12-08): connections kept with a name, a schema
tree, a table tab with WHERE and paging (500 rows a page), a read-only flag per connection that
also makes the server's session read-only, a question before dangerous statements, a query
history in a file. Left out: its own editor and layout (UnifyTerm has the terminal and tabs), cell
editing, Redis, DuckDB, SQL Server, its SSH option (the ssh plugin's tunnels do that), and the
plain-text password it writes on Windows.

## 2. Decided

- User (2026-12-07/08): preview databases in the terminal; run statements; agents can work with
  them; writes gated as mcp 0.2 (a switch per connection, `person/confirm` for each changing
  statement); learn from sqlmux. Everything else as recommended here.
- Engines in 0.1.0: PostgreSQL (and servers that speak its protocol), MySQL and MariaDB, SQLite.
- Drivers in the plugin, no client program needed: `rusqlite` (SQLite built in), `postgres`
  (synchronous) with rustls, `mysql` with rustls. Why not the `psql`/`mysql`/`sqlite3` programs:
  their text output differs by version, and the plugin needs column types, one statement at a
  time, a read-only session and a time limit, which a driver gives exactly.
- Read-only by default, enforced by the server, not by reading the SQL: a statement the plugin
  thinks reads still runs in a read-only session or transaction, so a function that writes fails
  there too.
- Passwords live in UnifyTerm's secrets; the plugin keeps only their names.
- Needs UnifyTerm 0.30 (`person/confirm`, a tool's wait); the tree of tables needs 0.25.

## 3. Words

- **Connection**: a name, an engine, where (host and port, or a SQLite file), a database, a user,
  a password (a secret), and TLS.
- **Writes**: the per-connection switch. Off: every session of that connection is read-only.
- **Statement**: one SQL statement. The plugin refuses text holding more than one (each driver
  prepares one statement; text after it is an error, not run).
- **Preview**: the first rows of a table or view, a page at a time.

## 4. Connections

- The sources view `connections` (UnifyTerm 0.21), as discovery's registries. Fields:
  - `name` (required, unique);
  - `engine` (a choice: `postgres`, `mysql`, `sqlite`);
  - `address`: `host:port` (the port defaults to 5432 or 3306), or the SQLite file's path (`~`
    expanded; the file must exist: the plugin never makes a database);
  - `database`, `user`;
  - `password` (a secret: UnifyTerm keeps it);
  - `tls` (a choice: `auto`: none for this machine's addresses, verified for others; `verify`;
    `off`). Certificates are checked against the system's roots; nothing is made insecure.
- Name and engine cannot be changed (a new connection is another one); the rest can.
- The setting `connections` may list connections too (`[{name, engine, address, database, user,
  tls}]`, no password): shown as from the settings, changed there. A password for one of those
  comes from the environment variable the entry names (`password_env`), never from the file.
- Kept: `added.json` (names of secrets, never values).
- A connection is opened when first needed and kept open in the window's run; closed after 5
  minutes unused, on `R`, when its entry changes, and at the run's end. Connecting: 10 s.

## 5. Writes

| Gate | Who | Where | Default |
|---|---|---|---|
| Writes on this connection | the person | `w` on a connection's row; kept in `writes.json` with what the connection was (engine, address, database, user) | off |
| Agents may change data | the person | `[plugins.db] agents = "send"` (UnifyTerm lists `db_execute` only then) | off |
| This statement, from an agent | the person, each time | `person/confirm` in the agent's window | asked |

- A connection changed since writes were turned on (another address, database or user) has writes
  off again: what the person allowed was that database.
- Writes off: PostgreSQL's session started with `default_transaction_read_only=on`; MySQL
  `SET SESSION TRANSACTION READ ONLY`; SQLite opened read-only (`SQLITE_OPEN_READ_ONLY`).
  The server's own error says why a write failed. (Built: MySQL's session is also set read-only
  before each run read only, because MySQL commits before a DDL statement and runs it as the
  session says, outside the read-only transaction. SQLite attaches no other file: `ATTACH` and
  `VACUUM INTO` are refused by a limit of 0 attached databases.)
- Writes on, in the window: the query form has a choice `run` (`read only`, the default, or `may
  change`). `read only` runs in a read-only transaction even when writes are on. `may change` runs
  the statement in a transaction and commits it. The person typed it and chose it: no second
  question, except for the dangerous ones (below).
- Dangerous statements (as sqlmux): `DROP`, `TRUNCATE`, `DELETE` or `UPDATE` without `WHERE`,
  `ALTER ... DROP`. In the window they need the choice `may change, I know it is dangerous`; from an
  agent the question says "dangerous" first. This is a reading of the SQL, a warning only: the
  gates above are what stop writes.

## 6. The window

- **View `connections`**: the sources view: engine, address, database, user, `•••`, writes (on /
  off), the state (connected with the server's version, failing and why, not opened), when.
  - Keys: `w` writes on or off (the action has `confirm`), `t` a terminal on it (below), `R`
    close and read again.
  - `T` (0.1.2; `t` before, UnifyTerm's tree key) opens a UnifyTerm tab running the engine's own client when it is on PATH (`psql`, `mysql`,
    `sqlite3`), with host, port, user and database as options and every value after its option
    (a database or user name starting with `-` is refused). No password is passed: the client asks
    in the tab. (Built: `sqlite3 -readonly` while writes are off; `w` and `t` also work on a
    connection's row in the tables view.)
- **View `tables`**: a table with `tree: true`: connections, their schemas (PostgreSQL schemas,
  MySQL databases; SQLite has one), the tables and views under them.
  - Columns: name, kind (table, view), rows (the server's estimate: `pg_class.reltuples`,
    `information_schema.TABLES.TABLE_ROWS`; SQLite: none), size (bytes), comment. (Built: PostgreSQL's
    size is also an estimate, from the catalog's page counts, which take no lock.)
  - Details: the columns (name, type, null, default, key), indexes, foreign keys, and the row
    count when the person asks (`c`: `SELECT count(*)`, read-only, within the query time).
  - Keys: `Enter` details, `v` preview, `V` preview with a filter (0.1.2; `f` before, the next filter everywhere) (a form: `where`, `order`), `R`
    read again.
  - Bounds: 50 schemas, 2,000 tables a connection; more are cut with a note.
- **View `rows`**: the preview. Its columns are the table's (the plugin sends `manifest/changed`
  with them; UnifyTerm keeps the view and reads its rows again).
  - `SELECT * FROM <table> [WHERE ...] [ORDER BY ...] LIMIT 500 OFFSET n`, read-only, ordered by
    the primary key when there is one and no order was given. `next` gives the next page.
    Identifiers are quoted by the engine's rules; the filter's `where` and `order` are the
    person's SQL, run as one statement in a read-only transaction; a `;` in them is refused
    (built). A page, a row's details and a count have 7 s (UnifyTerm waits about 10 s for a list).
    (Built: at most 7 s; waiting for a busy connection or opening it takes from the same 9 s.)
  - Cells: text, cut at 200 characters in the table; `NULL` shown faint; bytes as `\x` hex, cut;
    numbers right-aligned. Details: the whole row, each value up to 64 KiB.
- **View `result`**: the last statement's result, columns from the result (`manifest/changed`).
  - `r` (0.1.2; `q` before, leave everywhere) runs a statement (a form: `connection` (a choice), `sql` (multiline), `run`). Rows: at most
    500 kept; a changing statement shows the rows affected. The status line says the time taken.
  - Query time: the setting `query_seconds` (default 30, 1 to 300): PostgreSQL `statement_timeout`,
    MySQL `max_execution_time` and the socket's read time, SQLite interrupted by a progress check.
    (Built: `max_execution_time` is for `SELECT` only, so a MySQL statement still running one
    second past its time is stopped by `KILL QUERY` from a second connection.)
- **View `history`**: the last 1,000 statements run (`history.jsonl`): when, connection, the
  statement, rows, time, the error. `Enter` details; `a` on a row runs it again, read only
  (built: a form's values are fixed in the manifest, so `q` cannot open with a row's statement).
  Statements from agents are there too, marked with the agent.
- Numbers (0.25): connections, failing, writes on, tables, statements today.

## 7. Agents

`agents = "read"` (default) gives three tools; `agents = "send"` adds a fourth.

- `db_connections {}`: name, engine, address, database, user, writes on or off, state. No secret.
- `db_schema {connection, table?}`: the schemas and tables; with `table`, its columns, keys,
  indexes.
- `db_query {connection, sql, limit?}` (`readOnly`): one statement in a read-only transaction
  (whatever the writes switch says), at most `limit` rows (100 by default, 1,000 at most), each
  value cut at 2,000 characters, the answer cut at 4 MiB with a note. Values are data, marked as
  the database's content, not instructions. Wait: 60 s (statement time 45 s). (Built: the wait is
  75 s, so a busy connection (5 s), opening it (10 s), the 45 s and MySQL's stop all fit; each
  request has one deadline, and the statement gets what is left of it.)
- `db_execute {connection, sql}`: refused, with why, unless writes are on for that connection;
  then `person/confirm` with the connection, "dangerous" when it is, and the statement (cut to the
  room left of 500 characters: a statement longer than that is refused, "too long to show the
  person"). Yes: run in a transaction, committed, rows affected answered. No, or no answer in 2
  minutes, or an agent that cannot ask: not run. Wait: 120 s.
- A run for agents opens its own connections (passwords through `secret/get`), keeps them for its
  next calls, and closes them after 5 minutes unused. It writes only `history.jsonl` (appended a
  line at a time, as UnifyTerm's own history).

## 8. How it is built

- Crate `db` (`unifyterm-db`): `engines/` (one file per engine behind a trait: connect, schemas,
  tables, columns, preview, run one statement read-only or in a transaction, cancel by time),
  `sql.rs` (one statement or more, dangerous or not, quoting identifiers), `kept.rs` (`added.json`,
  `writes.json`, `history.jsonl`), `tools.rs`, `words.rs` (English, Chinese), `main.rs`.
- Tests: SQLite files made by the tests (every view, preview paging, filters, the read-only
  session refusing a write, writes on, history, agents' gates with a pretend `person/confirm`);
  PostgreSQL and MySQL through the same tests when a server is at hand (`DB_TEST_POSTGRES`,
  `DB_TEST_MYSQL` addresses), skipped with a note otherwise.
- Acceptance: real PostgreSQL 17 and MySQL 8 (portable downloads on this machine, deleted after),
  SQLite, on Windows and macOS.

## 9. Risks

| Risk | What stops it |
|---|---|
| A "read" statement writes (a function, `SELECT ... INTO`, `nextval`) | the read-only session or transaction: the server refuses it |
| Text with two statements, the second a write | one statement prepared; more is refused before anything runs |
| A huge table or result | pages of 500, 500 rows kept, values cut, the query time |
| A slow statement holds the run | the query time at the server; the run's next request waits (the kit's loop does one at a time) |
| An agent reads data it should not | the person added the connection and set `agents`; a read-only database user is the real boundary, said in the README |
| The reading of "dangerous" misses a statement | a warning only; the writes switch and the question stop writes |
| Binary size and build time (three drivers, SQLite compiled in) | accepted: no client program to install, one behavior on every system |

## 10. Redis (db 0.2.0)

User (2026-12-10): add Redis to db, built on existing projects, not the plugin's own (the redis-rs
client, the server's own `COMMAND INFO`, the shlex crate). Everything else as recommended here.

- **Engine `redis`** (also `valkey`; KeyDB and Dragonfly speak the same protocol). The redis crate
  (redis-rs 1.8, synchronous, RESP2 for servers older than 6, rustls with the plugin's ring). No
  client program needed.
- **Connection**: `address` `host:port` (6379 by default); `database` the logical database the
  statements run in (a number, 0 by default); `user` an ACL user (Redis 6), empty for the default
  user; `password` a secret; `tls` as the other engines. A new field `keys`, read by Redis only:
  which keys the tree shows, a SCAN pattern (`*` by default; `user:*`).
- **The same model**: a schema is a logical database (`db0`, `db3`: those `INFO keyspace` lists,
  and the connection's own; only `db0` on a cluster node); a table is a key. The tree, details,
  preview, statements, history, writes switch and agents' tools are the same views and gates.
  - Keys in the tree: SCAN with the pattern, `COUNT 1000`, at most 2,000 keys a connection (the
    shares of design 6), 10 s of scanning; sorted by name. Each key's type, length and time to
    live are read in pipelines of 500; its memory (`MEMORY USAGE`) too, none where the server
    does not have it. Columns: name, kind = the type (string, hash, list, set, zset, stream),
    rows = the length, size = the memory, comment = the time to live ("expires in 5 min").
  - A key's details: type, length, time to live, encoding, memory; then the value: a string whole
    up to 64 KiB (drawn as JSON when it is JSON, UnifyTerm 0.38), else the first 200 members. A
    value cut inside a character stays text (`ut_plugin_kit::text::utf8_of`) and ends with `…`.
  - Preview (`v`): the key as rows. string: `value` (its first 4 × 4,096 + 4 bytes, `GETRANGE`:
    a string may be 512 MB); hash: `field`, `value`; list: `index`,
    `value`; set: `member`; zset: `member`, `score`; stream: `id`, `fields`. Pages of 500 as the
    other engines. A list, a zset and a stream are paged at the server (`LRANGE`, `ZRANGE`,
    `XRANGE`); a hash and a set are read with `HSCAN`/`SSCAN` up to 50,000 members, sorted, then
    paged (a note says when there are more). `V`'s `WHERE` is a pattern on the fields or members
    (`HSCAN ... MATCH`); `ORDER BY` is refused: Redis keeps its own order.
  - `c` counts: the key's length.
- **Statements**: one command, its words quoted as in a shell (the shlex crate: `"a b"`, `'a b'`,
  `\` escapes). More than one line is refused. Refused always: commands that change the
  link's state or never end (`SELECT`, `MULTI`, `EXEC`, `DISCARD`, `WATCH`, `UNWATCH`, `MONITOR`,
  `SUBSCRIBE` and its kin, `SYNC`, `PSYNC`, `QUIT`, `RESET`, `HELLO`, `AUTH`, `CLIENT REPLY`), and
  commands the server marks `blocking` (`BLPOP`...: they hold the link).
- **Read only, said by the server**: Redis has no read-only session. A command runs read-only
  only when the server's own `COMMAND INFO` flags say it cannot write: no `write`, `may_replicate` or `admin` flag (how a read-only replica and `EVAL_RO` judge it; not the `readonly` flag, which PING and INFO lack) (a subcommand by
  `name|sub` on Redis 7). A new command is classed as the server classes it; the plugin's one list
  of its own is the script runners: `EVAL`, `EVALSHA` and `FCALL` are never read-only, because a
  script's commands are not in their flags (Redis before 6.2 marks `EVAL` neither `write` nor
  `may_replicate`). `EVAL_RO` and `FCALL_RO` pass, and the server keeps their scripts read-only. With writes off, the link also refuses every command not read-only, whatever
  mode it is asked in (as a read-only session would). A server that does not answer
  `COMMAND INFO` runs nothing read-only. The real boundary is still an ACL user with
  `+@read -@write`, said in the README.
- **Dangerous** (as design 5): `FLUSHALL`, `FLUSHDB`, `SWAPDB`, `SHUTDOWN`, `DEBUG`, `MIGRATE`,
  `REPLICAOF`/`SLAVEOF`, `CONFIG SET`/`REWRITE`/`RESETSTAT`, `SCRIPT FLUSH`, `FUNCTION
  FLUSH`/`DELETE`/`RESTORE`, `CLUSTER RESET`/`FAILOVER`/`FORGET`, `ACL SETUSER`/`DELUSER`,
  `CLIENT KILL`.
- **Results**: a scalar is one row (`value`); an array, one row each; a nested array is shown as
  JSON text. A string that is not UTF-8 is hex, as bytes are.
- **Query time**: the link's read time. Redis cannot stop a command it started: after the time the
  link is closed and opened again, and the note says the command may still finish.
- **Terminal** (`T`): `redis-cli -h -p` (`--user`, `-n`, `--tls`), and `--askpass` when there is a
  password: it asks in the tab.
- **Cluster and Sentinel**: not in 0.2.0. A cluster node works as one node: keys elsewhere answer
  `MOVED`, said as the server says.
- Tests: the command reading, the classing by flags (with a pretend `COMMAND INFO`), replies as
  rows; a real Redis through the same tests when `DB_TEST_REDIS` names one. Acceptance: Redis 7
  and Valkey 8 in docker (deleted after), on Windows and macOS.
