The database plugin for [UnifyTerm](https://github.com/newdee/unifyterm), its first release: your PostgreSQL, MySQL (and MariaDB) and SQLite databases in the window, read-only by default at the server; statements run from a form; what ran, kept; and tools for agents, who change data only through three gates.

## New

- **Connections**: name, engine, address (`host:port`, or a SQLite file's path), database, user, password (kept by UnifyTerm as a secret), TLS (`auto`, `verify`, `off`). Added in the window, or written in the settings with the password in an environment variable (`password_env`). The state shows the server's version and whether writes are on, or why it fails.
- **Tables**: a tree of each connection, its schemas and their tables and views, with the server's row estimate, size and comment. Details: columns (type, `NOT NULL`, default, primary key), indexes, foreign keys. **`c`** counts a table's rows.
- **`v` Preview**: a table's rows in their own view, 500 a page, in primary key order. **`f`** previews with your `WHERE` and `ORDER BY`. A row's details show each value up to 64 KiB, bytes as hex.
- **`q` Run a statement**: one statement, run *read only* (the default), *may change*, or *may change, I know it is dangerous*; its rows (500 kept) or the rows changed, and the time it took. Each statement has a time (`query_seconds`, default 30 s).
- **History**: the last 1,000 statements, yours and agents', with rows, time and failures; filters All, Failed, Agents; **`a`** runs one again, read only.
- **`w` Writes on/off** per connection, kept with what the connection was: another address, database or user has writes off again.
- **`t` Open in a terminal**: `psql`, `mysql` or `sqlite3` in a UnifyTerm tab, with the connection's host, port, user and database; the client asks for the password there.
- **Agents**: `db_connections`, `db_schema`, `db_query` (a read-only transaction, whatever the switch says) and, with `agents = "send"`, `db_execute`: only on a connection with writes on, and only after you say yes to the statement shown whole.
- With UnifyTerm 0.25: numbers above the table (connections, failing, writes on, tables, statements today). With UnifyTerm 0.32: the number beside each history filter.

## Safe by default

- Read-only is held by the server, not by reading the SQL: a read-only session until writes are on, and a read-only transaction for every statement run read only (MySQL's session too, so DDL, which MySQL commits by itself, is refused there).
- One statement at a time: text holding more is refused before anything runs.
- A SQLite file is opened as a path, never created, and no other file is attached.
- Passwords stay in UnifyTerm's secrets or your environment; the plugin keeps their names only.
- Dangerous statements (`DROP`, `TRUNCATE`, `ALTER ... DROP`, `DELETE` or `UPDATE` without `WHERE`) need their own choice in the form, and are marked "DANGEROUS" in an agent's question.
- Everything has a time, and answers within the wait UnifyTerm gives it: a statement is stopped by the server at its time (MySQL changes, which the server does not time, by `KILL QUERY` one second later) and rolled back; waiting for a busy connection or opening one takes from the same time. A table held by a long change (an `ALTER`) does not stop the tree.

## Known limits

- MySQL statements that cannot be prepared (`USE`, `LOCK TABLES`, `HELP`) are refused: run them with `t`.
- PostgreSQL through a connection pooler that refuses startup options (PgBouncer does by default): the connection is refused in the pooler's words. Connect to the server itself.
- Row counts and sizes in the tree are the server's estimates; `c` counts exactly.

## Needs

- UnifyTerm 0.30.0 or later (0.25.0 draws the tree and the numbers).
- Nothing else: the drivers are in the plugin, SQLite built in.

## Install

With UnifyTerm 0.30.0 or later: `ut plugin install db`.

By hand: download the program for your system and check it against `SHA256SUMS.txt`. On macOS and Linux, make it runnable (`chmod +x`); on macOS, remove the quarantine mark first: `xattr -d com.apple.quarantine <the program>`. Then:

```
ut plugin check -- /path/to/unifyterm-db-0.1.0-<target>
ut plugin add db -- /path/to/unifyterm-db-0.1.0-<target>
```
