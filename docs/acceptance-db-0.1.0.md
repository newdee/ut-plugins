# Acceptance: db 0.1.0

Three clean rounds in a row, each from another angle; a fault in the code or the docs found in a
round restarts the count. Servers used: PostgreSQL 17.12 and MySQL 8.4.13 (the portable Windows
builds, on this machine's loopback, made-up passwords, deleted after), SQLite 3 (built in).

## Before the rounds: first runs

- The first run of the plugin tests: 1 of 7 passed. Faults in the code: actions named the
  connections view for a UnifyTerm without it (0.20 left 4 actions out); the details labeled the
  schema "schema"; a preview filter holding `;` reached SQLite (nothing ran: SQLite refused the
  rest, but with a syntax error, not "one statement"); fixed: a `;` outside strings in a filter or
  an order is refused. Faults in the tests' expectations (not the code): the sources list's key
  (`sources`, not `entries`); `1.0` as SQLite gives it (`1`); statements refused before running
  are not in the history (6, not 7). The fixture inserted 1,203 rows outside a transaction (80 s):
  now in one.
- Docker (the `kiri` engine on this machine): its port forwards accept a connection and close it
  at once (a raw TCP probe of the PostgreSQL port read 0 bytes; from inside WSL too). Not the
  plugin: the portable server builds were used instead.
- PostgreSQL: the server test passed at once. MySQL: the test's own `WITH RECURSIVE` passed MySQL's
  1,000 limit (the test's fault); then a fault in the code: a `DECIMAL` value shown as hex
  (`\x312e3235`), because MySQL marks numbers and dates with the binary character set too. Fixed:
  bytes only for string, blob, `BIT` and `GEOMETRY` columns of that set. Common or one-off: one
  place (PostgreSQL and SQLite decide by type already).

## Round 1: static consistency and code correctness (not clean)

Read: every file of `db/src`, the README and the release notes against the code, and the
`mysql` 28.0.4 driver where the plugin depends on its defaults.

Found in the code, 3:

1. MySQL: a statement the server cannot prepare (error 1295) was run as a text query, and the
   driver turns on `CLIENT_MULTI_STATEMENTS` (`conn/mod.rs:783`) with no way to turn it off. So
   "one statement at a time" there held by the plugin's reading of the SQL. Structural: the
   guarantee should be the server's, as on PostgreSQL and SQLite. Checked: MySQL's prepare parses
   the whole text first (`USE shop /*!; SELECT 2 */` gives 1064, not 1295), so no hidden second
   statement could run; the fault was the reliance, not an exploit. Fixed at the root: the text
   path is gone; a statement MySQL cannot prepare (`USE`, `LOCK TABLES`, `HELP`, routine bodies)
   is refused with "run it in a terminal (t)". New check: `USE` is refused (MySQL test).
2. `close()` (on `R`, on a changed connection, on writes on/off) waited for the connection's lock;
   a statement running for up to 300 s held it, so the request loop stopped meanwhile. Structural
   (blocking on shared state in the loop). Fixed: the connection leaves the map at once, and closes
   when its work ends. New test `reading_again_while_a_statement_runs_answers_at_once`; with the
   old `lock()` put back it failed (`R` took 3.52 s); with the fix it passes.
3. An agent's statement was shown to the person as written: a `\r`, an escape sequence or a mark
   that turns text direction could hide its start. Edge: fixed with `plain()` (each control
   character and direction mark a space); unit test and a check in the agents test.

Checked and found right: the driver sends an empty file for `LOAD DATA LOCAL` when no handler is
set (`send_local_infile`), so a server cannot read this machine's files; README claims (times,
bounds, files) match the constants.

Tests after the fixes: 19 unit, 8 plugin, 2 server tests, all passed; clippy 0 warnings.

## Round 2: boundaries and damaged input (not clean)

New tests: `odd_tables_and_damaged_files_are_shown_or_set_aside` (SQLite: a table named
`odd "name" ;` with columns `a b` and `列`, no primary key; NULLs; a 100,000-character value; an
empty table; `writes.json` not JSON and `added.json` not text), and `odd_names` on PostgreSQL and
MySQL (a table named with a space, `"`, a backtick and CJK: tree, count, preview, details, drop).

Results: all passed at the first run of the plugin's side. The tree id and the preview of each odd
name work on all three engines; NULL shows `NULL`; the table cell is cut to 200 characters and the
details to 64 KiB (65,536 `y` of 100,000); the empty table lists 0 rows; the damaged `writes.json`
is set aside (`writes.json.<time>`) and writes read as off, so a change is refused. Two faults were
the tests' own (they expected the details' values as fields: they are in the text, by design; and
the MySQL test replaced `"` inside its own quoted name); fixed in the tests, not counted.

Found in the code, 1 (by reading the connection code for this angle):

1. A server that goes away mid-call (network down, machine off) had no bound on the plugin's side:
   PostgreSQL waited for the system's TCP keepalive (2 hours by default), MySQL for its socket
   limit (320 s). The window's reads run on the request loop, so the loop stopped meanwhile.
   Common to both server engines; a missing bound (edge), not a structure fault: fixed with TCP
   keepalive on both (idle 10 s, every 5 s, 3 tries: about 25 s; Windows sends 10 probes, so up to
   60 s on PostgreSQL there). A long statement is not cut by it: the server's system answers the
   probes. Not tested by a run (a partition needs another machine; a local proxy's own system
   answers the probes): checked by reading `tokio-postgres` 0.7.19 `keepalive.rs` (retries not set
   on Windows) and `mysql` 28.0.4 `opts/mod.rs` (interval and count only on Linux and macOS, so
   the plugin sets them only there). Left as is: the window's reads still wait on the socket until
   then; reads off the loop would bound it at 7 s, a larger change, noted for a later release.

Tests after the fix: 19 unit, 9 plugin, 4 server tests, all passed; clippy 0 warnings.

## Round 3: invariants at every entry (not clean)

Read: each place a statement runs (`link.run`: 5 places) with its mode, and each gate before it.
The window's preview, count and `a` run `ReadOnly` (lines 811, 1199 and the `again` action through
`start_statement` with choice 0); `q` runs `MayChange` only when writes are on and the choice says
so, and a dangerous statement only with the third choice; an unknown choice is read only. The
tools: `db_query` always `ReadOnly`; `db_execute` only in a run for agents, writes checked before
and after the question. Writes changed: `with_link` reopens the link when the switch differs from
what it was opened with, in both runs. All held.

Found in the code, 1:

1. A panic in a driver (or in the plugin's decoding) inside a statement's thread ended the thread
   with the result still "Running": every later statement was refused as "still running" until
   UnifyTerm restarted the plugin; and the link, left in a state not known, would have been used
   again (the slot's lock is taken back when poisoned). Common to every caller of `with_link`;
   structural (no bound on what a thread leaves behind), fixed in one place: `unpanicked()` turns a
   panic into an error ("the driver stopped: ..."), and `with_link` closes the link after one.
   Unit test `a_panic_in_the_work_is_an_error` (a `String` panic, a `&str` panic, an error, a
   value). Not reproduced through a driver: no input known to make one panic.

Tests after the fix: 20 unit, 9 plugin, 4 server tests, all passed; clippy 0 warnings.

## Round 4: other systems and the same run again (clean, 1 of 3)

- macOS (aarch64, Rust 1.100.1, a fresh clone in a temporary folder, deleted after): clippy on
  `unifyterm-db` with all targets: 0 warnings (this compiles the keepalive lines for Linux and
  macOS, not compiled on Windows); 20 unit and 9 plugin tests passed; the server tests skipped
  (no servers set there).
- Windows, the whole suite three times in a row with both servers: 20/9/4 passed each time.
- Read for output that could differ between runs: no `HashMap` is walked into anything shown (the
  one walk, of open links at shutdown, closes them; order does not matter); the schemas and tables
  are kept as the server orders them (`ORDER BY` in each engine's catalog query).

No fault found.

## Round 5: settings that must change what happens (clean, 2 of 3)

New tests, each changing one input and checking the output changes:

- `settings_reach_the_server` (PostgreSQL and MySQL): the same server as 4 connections. `tls =
  "off"`: connected ("PostgreSQL 17.12 · read-only", "MySQL 8.4.13 · read-only"). `tls =
  "verify"`: PostgreSQL "server does not support TLS", MySQL "invalid peer certificate:
  UnknownIssuer" (its own unsigned certificate), so TLS is asked for and verified. A
  `password_env` not set: "The environment variable ... is not set". A variable holding another
  value: "password authentication failed" / "Access denied".
- `the_language_follows_the_setting_over_unifyterm_s`: UnifyTerm's `en` and `zh-CN` give other
  titles; the setting `locale` wins over UnifyTerm's both ways.
- The numbers: statements today 0 before, 6 after the six statements kept; writes on 0, then 1
  after `w`.

Two failures on the way, both in the tests (not counted): the first version of the password
check passed for the wrong reason (it matched the connection's own name, "nopassword", in the
row; the names are now `c1`..`c4` and the checks match the whole message; found by printing the
states once), and the writes number was expected 1 where the test had turned writes off.

Suite: 20 unit, 10 plugin, 6 server tests passed; clippy 0 warnings.

## Round 6: error paths, resources and time limits (not clean: the count starts again)

Read: every result left unused in `db/src` (`let _ =`: 23 places; 18 are `write!` to a `String`,
which cannot fail), the idle closing thread, the time limit of each engine.

Found, 3:

1. MySQL's `max_execution_time` stops `SELECT` only: an `UPDATE`, `DELETE` or DDL ran past
   `query_seconds` (the README said every statement has a time). New check in the server test
   (an `UPDATE` whose `SET` reads a slow cross join): before the fix MySQL still ran it after 60 s
   (the test's own wait); PostgreSQL stopped it at 2 s. One engine; structural (the bound was left
   to a server setting that covers one kind of statement): fixed at the root, the plugin stops a
   statement still running 1 s past its time with `KILL QUERY` from a second connection (the
   watcher is joined before the next statement, so a stop cannot reach it; a user may always stop
   its own statements). After: stopped ("took more than 2 s"), the row unchanged (rolled back), no
   statement left on the server (`information_schema.processlist`: 0). Earlier failed runs had left
   3 test tables on the test server: dropped.
2. The README did not say that a statement MySQL cannot prepare is refused (round 1 made it so):
   added, with `t` as the way to run one. The README and the design now say how MySQL's time is
   held.
3. Two failures were dropped: the history line not appended (now said in the status, or on
   standard error in a run for agents) and `writes.json` not saved when a connection is removed
   (now in the note). New test `a_history_that_cannot_be_written_is_said` (`history.jsonl` made a
   folder); with the report taken out it failed, with it it passes.

Known and left: two runs appending to the history while one rewrites it (every 1,000 lines) can
lose that one line; the history is a record, not a gate.

Suite: 20 unit, 11 plugin, 6 server tests passed; clippy 0 warnings.

## Round 7: static consistency (clean, 1 of 3)

- Words: 125 fields in `Words`; each is used in `main.rs` or `tools.rs` (0 unused); the Chinese
  set is complete by the type.
- Keys: the manifest's actions use a, c, f, q, R, t, v, w, once each; the README's table names the
  same 8, with the same meanings.
- Settings read: `connections`, `query_seconds`, `locale` (the kit's); all three in the README.
- Cargo metadata and the release notes: `cargo xtask check --tag db-v0.1.0` passed (version
  0.1.0, notes `db/docs/release-0.1.0.md`, zh title and description present).
- A claim with no test: "with UnifyTerm 0.32, the number beside each history filter". The code
  was right; new test `the_history_counts_each_filter` (rows/list spoken as JSON lines, since the
  0.30 test client drops `counts`): 4 kept lines, filter Failed gives 2 rows and counts
  `{"All": 4, "Failed": 2, "Agents": 2}`. A missing test, not a fault: counted clean.

Suite: 20 unit, 12 plugin, 6 server tests passed; clippy 0 warnings; fmt clean.

## Round 8: two runs at once, and what is left behind (clean, 2 of 3)

New tests:

- `agents_change_only_when_asked` (PostgreSQL and MySQL): the window's run and a run for agents
  open the same database at once. The agent's `UPDATE` with "no": refused, the value still
  `window` as the window's connection reads it; with "yes": committed, the window reads `agent`;
  writes turned off in the window: the agent's next change refused with no question asked (0
  questions).
- `a_preview_while_a_statement_holds_the_connection_says_busy` (SQLite): a statement holding the
  connection for 10 s; a preview waits 5 s and says busy (measured 4–8 s bound), and works once
  the statement is stopped (500 rows).

After the whole suite: server connections from the plugin left open: PostgreSQL 0
(`pg_stat_activity`, application `unifyterm-db`), MySQL 0 (`processlist`); test tables left: 0
and 0.

No fault found. Suite: 20 unit, 13 plugin, 8 server tests passed; clippy 0 warnings.

## Round 9: hostile input (not clean: the count starts again)

Checked and held:

- Every catalog query binds its values (`$1`, `?1`, positional); names reach SQL only through each
  engine's quoting (PostgreSQL `"`, MySQL backtick, SQLite `"`, doubled inside), tested with odd
  names on all three in round 2. The only SQL built with values: `KILL QUERY {id}` and the time
  settings (numbers).
- New test `agents_odd_arguments_are_refused_or_bounded`: `limit` 10^12 gives 1,000 rows, 5 gives
  5, none gives 100, -5 and "many" read as 100, 0 as 1; empty SQL, a comment only, an unknown
  connection, a missing `sql` or `connection`: refused; `db_schema` with `orders'; DROP TABLE
  orders; --` and `main" OR 1=1 --`: nothing found, and `orders` still holds 1,203 rows.

Found in the code, 1 (by reading `client_command` against the clients' own rules):

1. `t` passes each value after its option, and refuses a value starting with `-`; but psql reads a
   `-d` value holding `=` or starting with `postgres://` as a connection string, so a database
   name like `shop host=elsewhere.example` would have sent the tab to another host. The same
   class in the sqlite3 shell: a path starting with `file:` is opened as a URI. Common to two of
   the three clients (mysql's `-D` takes a plain name); an edge of the existing guard. Fixed:
   such a database name is refused for psql (new words, both languages), and a SQLite path
   starting with `-` or `file:` is passed as `./path`. Unit test `values_for_a_client_stay_values`
   and plugin test `a_database_name_psql_would_read_as_a_connection_string_is_not_passed`.
   README updated.

Suite: 21 unit, 15 plugin, 8 server tests passed; clippy 0 warnings.

## Round 10: limits and large catalogs (not clean: the count starts again)

Made: a PostgreSQL schema `many` with 3,000 tables (dropped after), a SQLite file with 2,100.
Measured: PostgreSQL's catalog query for 3,000 tables (with sizes) 1.54–1.64 s (3 runs), about
0.5 ms a table.

Found in the code, 2:

1. Each engine's `tables()` read the whole schema and the plugin cut it after: at ~0.5 ms a table,
   a 100,000-table catalog would hold the link ~50 s to show 2,000. Common to the three engines;
   a missing bound at the source: `tables(schema, most)` now ends with `LIMIT` (one more than can
   be shown, to know it was cut). `db_schema`'s lookup of one table by name now asks for its
   columns, so a table past any list is still found.
2. With `many` in place, 3 PostgreSQL tests failed with "the table is not in the tree": the
   schemas were filled in name order, so `many` took all 2,000 places and every table of `public`
   was hidden. Structural (both the tree and `db_schema` had their own copy of the fill): one
   shared `engines::tables_of()` gives each schema an equal share first, then what is left to
   the schemas that had more, in order. Unit test
   `every_schema_is_shown_and_the_rest_fills_the_room` (100,000 + 12 tables: 1,988 + 12, cut;
   all fitting: read once each; exactly full: not cut; 5,000 + 5,000 + 1: 1,333 + 666 + 1; no
   schema; room 2 for 3 schemas: 2 shown, cut). Plugin test
   `a_catalog_larger_than_is_shown_is_cut_and_still_found_by_name` (2,100 tables: 2,000 in the
   tree, the connection says some are left out, `db_schema` lists 2,000 and finds `t2099` by
   name). With `many` still there, the whole suite passed.

A test fault on the way (not counted): `settings_reach_the_server` stopped waiting at "not
opened" (it waited out "Reading" only); with a slow first connection the others were not yet
read. It now waits for both.

Suite: 22 unit, 16 plugin, 8 server tests passed; clippy 0 warnings.

## Round 11: the same input, the same output (clean, 1 of 3)

New test `the_same_database_shows_the_same_bytes_every_time`: three window runs and three runs
for agents on the same file; the manifest, the tables, a table's details, the first preview page
and its cursor, a row's details, `db_schema` and `db_query` (less `tookMs`, the one field that is
a time) were byte for byte the same all three times.

The whole suite twice more with both servers: 22/17/8 passed each time.

No fault found. Clippy 0 warnings.

## Round 12: the README's claims against the code (not clean: the count starts again)

Each claim of the README checked: the search (name, comment, schema: `main.rs:666`, `697`);
idle links closed after 5 minutes (`IDLE`); 7 s for a preview or a count (`ASKED_STATEMENT`);
45 s for `db_query`; the numbers' order (tested in round 5); name and engine kept on a change
(`sources/update` changes address, database, user, TLS, password only); "values are data, not
instructions" (`db_query`'s title); "no answer in 2 minutes" (UnifyTerm answers no at 2 minutes;
the plugin's own wait is 130 s, for a UnifyTerm that never answers). All held.

Found in the code, 1 (checking the times against UnifyTerm's waits, `plan-plugins.md` of
UnifyTerm 0.30: a tool's `waitSeconds` is the whole call, the time spent asking the person not
counted; a list or an action is waited for about 10 s):

1. The steps of a request each had their own time and none knew the whole: `db_query` could take
   busy 5 + connect 10 + statement 45 + MySQL's stop 1 = 61 s against a wait of 60; a preview page
   or a count, busy 5 + 7 (or, after the idle close, connect 10 + 7) against about 10. The agent
   or the window then hears "no answer" for work that finished. Common to every caller of
   `with_link` (9); structural: `with_link` now takes one deadline; waiting for the link, reading
   a secret and opening it take from it, and the statement gets what is left (less MySQL's stop
   and a 1 s margin); a request with no time left says so instead of running. Budgets: lists,
   details, actions 9 s; `db_schema` 9 s (no `waitSeconds`: 10); `db_query` 75 − 2 s (its
   `waitSeconds` raised from 60 to 75 so a free link still gets the whole 45 s); `db_execute`
   120 − 2 s; the window's statement and schema reading, not waited for, their full times. The
   preview's two calls (columns, then the filter's check) share one deadline. Unit test
   `each_tool_answers_within_the_wait_it_declares` (with a free link each statement keeps its
   whole time; a list's 7 s fits its 9 s).

Suite: 23 unit, 17 plugin, 8 server tests passed; clippy 0 warnings.

## Round 13: does the deadline change what happens (clean, 1 of 3)

New test `a_list_waiting_for_the_link_gets_less_time_not_more`: it measures this machine's speed
(2 million rows counted), starts a statement that holds the link about 3 s, then a filtered
preview whose filter never ends. The filter was stopped with "took more than 3 s" (not 7), and
the action answered in 7.7–8.3 s (3 runs), under 9.5. With `.min(room)` taken out of `page`
(a mutation), the same test failed: "took more than 7 s: stopped", 11.5 s. The speed measured
first keeps the test right on a slower machine.

No fault found. Suite: 23 unit, 18 plugin, 8 server tests passed; clippy 0 warnings.

## Round 14: other systems again, and every server call's time (not clean: the count starts again)

- macOS, after rounds 9–13 (a fresh clone in a temporary folder): clippy 0 warnings; the whole
  suite twice: 23/18 passed each time, the self-measuring timing test included (server tests
  skipped there).
- Read: the deadline code of round 12. Its steps take from the deadline, but the calls outside a
  statement (the catalog: schemas, tables, columns; the version) had no time at all.

Found in the code, 1:

1. Measured: with a table held `ACCESS EXCLUSIVE` by another session (as a long `ALTER TABLE`
   holds it), PostgreSQL's tables query waited 6.6 s, the rest of the hold
   (`pg_total_relation_size` takes a lock on each table); the columns query (catalog only) took
   0.2 s. MySQL with `LOCK TABLES ... WRITE`: 0.1 s, not held. So during a migration the tree
   read would wait as long as the migration, holding the link, and `db_schema` past its wait.
   Root: the size read takes a lock; and no catalog call had a time. Fixed: PostgreSQL's sizes
   come from the catalog's page counts (table, its TOAST and its indexes; no lock; an estimate,
   like the rows; the README says so); and both servers give every call outside a statement 5 s
   (`CATALOG_WITHIN`: PostgreSQL's session `statement_timeout`, which a statement's own
   `SET LOCAL` overrides; MySQL's `max_execution_time`, set after connecting and again after each
   statement). New server test `a_held_table_does_not_stop_the_tree` (both servers): the tree,
   with the held table in it, in under 5 s (0.95 s for both); with `pg_total_relation_size` put
   back (a mutation) it failed after 61 s.

Test faults on the way (not counted): the first version created the table and took the lock in
one simple query, so the `CREATE` was inside the transaction and seen by no one. Earlier failed
runs had left 2 tables on PostgreSQL; dropped (0 left on both servers).

Suite: 23 unit, 18 plugin, 10 server tests passed; clippy 0 warnings.

## Round 15: the changes of rounds 9–14, read again (clean, 1 of 3)

Read: `git diff 87d10e0~1 HEAD -- db/src` (7 files, +364 −106). Checked: each engine's `tables`
takes `most` and ends with `LIMIT` (the SQLite format has two arguments for its two holes); the
PostgreSQL options string carries both `-c` settings; MySQL's catalog time is set after
connecting and after every statement's end; every `with_link` caller passes a deadline and uses
`room` where it runs a statement; `db_schema`'s lookup by columns finds views too (each engine's
column catalog lists them).

Seen and left, with the reason: when MySQL's `START TRANSACTION` fails, `run` returns before
setting the catalog's 5 s back, so the next catalog call would have the statement's time. That
call fails only on a broken connection, which `with_link` then drops (`alive()` pings); the new
connection sets 5 s again. Not a fault.

Runs: Windows, the whole suite twice with both servers: 23/18/10 passed each time; macOS (at
b1835fc): clippy 0 warnings, 23/18 passed.

No fault found.

## Round 16: what the documents say against the constants (not clean: the count starts again)

Checked: the settings declared (README: `query_seconds`, `locale`, `connections`) are each read
(`hello.number("query_seconds", ...)`, `hello.chinese()`, `named_connections`); `agents` is
UnifyTerm's own. The words: 127 fields, each used outside `words.rs`. Each number in README,
`db/docs/release-0.1.0.md` and `docs/design-db.md` against the code after rounds 12–14.

Found in the documents, 1:

1. `docs/design-db.md` still said `db_query`'s wait is 60 s (the code: 75 since round 12), a
   preview page "has 7 s" (now at most 7 s, less when waiting for the link), and nothing of
   PostgreSQL's size being an estimate (round 14). One-off: the README and the release notes do
   not give the wait (searched); round 12 changed the constant and not the design. An edge left
   out, fixed in place: "Built:" notes, as for the design's other changes.

Suite: 23 unit, 18 plugin, 10 server tests passed.

## Round 17: the catalog's 5 s does not cut a statement (clean, 1 of 3)

Round 14 gave each session 5 s for every call outside a statement. Checked here: a statement runs
its own `query_seconds` past it. New server test `a_statement_past_the_catalog_time_runs_its_own_time`
(both servers, `query_seconds` 30): a 6 s read (`pg_sleep(6)`, `SLEEP(6)`) gives its value (`""`,
`"0"`), a 6 s change gives "1 rows changed · 6.0 s", and the tree is read again after them.
Mutations: without PostgreSQL's `SET LOCAL statement_timeout` the read failed at 5.09 s ("took
more than 30 s: stopped" in place of its value); without MySQL's `set_time` before a statement
it ended at 5.08 s (`SLEEP` stopped by its time gives 1, no error).

Test faults on the way (not counted): the test named the action "read" (it is "refresh"); and its
first version checked the time only, because the test's `statement()` gives an error as a result
row: now the value itself is compared.

No fault found. Suite: 23 unit, 18 plugin, 12 server tests passed; clippy 0 warnings.

## Round 18: other places the plugin may run (not clean: the count starts again)

Angle: what in rounds 12–17 breaks on a deployment unlike this machine's.

Found in the documents, 1:

1. PostgreSQL's session settings go in the startup packet (`options`: `default_transaction_read_only`
   from the start, the catalog's `statement_timeout` since round 14). PgBouncer refuses an
   unknown startup parameter by default ("unsupported startup parameter"; from its documentation,
   no PgBouncer here: inferred, not run). Not new (read-only connections always sent it); round
   14 added it to connections with writes on. The root fix considered, a `SET` after connecting,
   is worse: in transaction mode PgBouncer runs no reset query, so a session `SET` stays on the
   server connection and the next client (another program) gets read-only and the plugin's time.
   Refusing the connection, in the pooler's words, harms no one. So the code stays (its comment
   now says why) and the README says it: connect to the server itself. MySQL: its session `SET`s
   go through ProxySQL, which tracks session variables and stops sharing that connection (from
   its documentation).

Suite: 23 unit, 18 plugin, 12 server tests passed; clippy 0 warnings.

## Round 19: connections and tables left behind, and the same suite three times (clean, 1 of 3)

- The whole suite three times in a row with both servers: 23/18/12 passed each time.
- After each run (2 s later): PostgreSQL connections named `unifyterm-db` in `pg_stat_activity`:
  0, 0, 0; MySQL connections of the test user other than the one asking: 0, 0, 0. Tables left in
  `public` and `shop`: 0 and 0.
- While the six PostgreSQL server tests ran one at a time (21.8 s), the plugin's connections
  sampled every 100 ms (86 samples): at most 1. One test runs dozens of statements, previews and
  catalog reads: one link, kept and used again, none opened per request.

No fault found.

## Round 20: every way to a change passes its gates (clean, 2 of 3)

Every `Mode::MayChange` outside the engines' own tests: the window's statement (`main.rs:1384`:
writes on, and a dangerous statement only with its own choice) and `db_execute` (`tools.rs`:
`agents = "send"`, writes on, the person's yes, writes still on after it). Under them: PostgreSQL
(`postgres.rs:251`) and MySQL (`mysql.rs:373`) refuse a change on a link opened with writes off;
SQLite opens the file read-only; `with_link` opens the link again when the switch changed.
Mutation: the window's writes check taken out: 2 plugin tests failed, and the statement was
still refused by SQLite ("attempt to write a readonly database"): the layer below held.

macOS at 87c0763: clippy 0 warnings; 23/18 passed. Windows: the whole suite passed (round 19's
three runs; unchanged code since).

No fault found.

## Round 21: the least time and settings out of range (clean, 3 of 3)

- Settings out of range: `hello.number` takes a whole number and clamps it, so 0 gives 1, 301
  gives 300, and `"abc"`, `-5` or `2.5` give the default 30 (the README: "1 to 300, default 30").
- New server test `the_least_time_still_works` (both servers, `query_seconds` 1): a 3 s read is
  stopped (PostgreSQL "took more than 1 s"; MySQL's `SLEEP` gives 1) in under 4 s; a minute-long
  change is stopped ("took more than 1 s"; MySQL by `KILL QUERY`) in under 5 s and rolled back; a
  quick statement gives 42; the tree is read again; a preview shows its 2 rows. 3.5 s for both.

Test faults on the way (not counted): the test's table had no `name` column for the slow change;
then MySQL refused `VALUES (1)` for a table of two columns (PostgreSQL fills the default) and the
test did not look: the insert's "2 rows changed" is now checked. Those failed runs left 4 tables
(`ut_least_*`, by their process numbers); dropped, 0 left on both servers.

No fault found. Suite: 23 unit, 18 plugin, 14 server tests passed; clippy 0 warnings.

**Rounds 19, 20 and 21 are clean in a row, each from a different angle: acceptance passed.**
