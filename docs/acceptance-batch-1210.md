# Acceptance: the 2026-12-10 batch

Plugins: db 0.2.0 (Redis), discovery 0.2.0 (Nacos configs), updates 0.1.0 (new), queues 0.1.0
(new), jobs 0.1.0 (new), telegram 0.1.0 (new). Designs: `docs/design-batch-1210.md` and each
plugin's design. One release for all, after every plugin has three clean rounds in a row.

Rules: each round reads the code from another angle and runs the tests; a fault in the code or
the docs restarts the count; a fault in a test's expectation, the test harness or the
environment does not, with the evidence written here. Machines: Windows 11 (this one), Linux
(WSL Ubuntu 26.04), the Mac (macOS, aarch64). Every name, password and package in tests and here
is made up.

## Real servers used

Started for the checks, removed after:

- Redis 7 and Valkey 8, run in WSL from binaries copied out of the official images (port
  forwarding of the local Docker engine closes connections; `--network host` and the WSL address
  work).
- Nacos 3.1.1 and 2.5.1 (official images, `--network host`, auth on, a made-up admin password),
  one at a time (both take port 9848). Setting up a config for `real_nacos_configs`:
  1. Set the admin password: `POST /nacos/v3/auth/user/admin` (3.x) or
     `POST /nacos/v1/auth/users/admin` (2.x), body `password=…`.
  2. Log in: `POST /nacos/v3/auth/user/login` (or `/v1/auth/login`) for an `accessToken`.
  3. Publish `app.yaml` in `DEFAULT_GROUP` twice, `port: 8080` then `port: 9090`
     (`POST /nacos/v3/admin/cs/config` with the token in the header `accessToken`, or
     `POST /nacos/v1/cs/configs` with it in the query).
  4. Run `cargo test -p unifyterm-discovery --test plugin real_nacos_configs -- --ignored` with
     `DISCOVERY_CONFIGS_NACOS=http://<address>:8848`, `DISCOVERY_USER`, `DISCOVERY_PASSWORD`.
- The package managers of the three machines, for `updates` (`real_managers_on_this_machine`,
  ignored by default; it prints counts only).

## db 0.2.0: Redis (before the rounds)

- Real Redis 7: 2 of 2 passed; Valkey 8: 2 of 2; Redis database 3: 2 of 2.
- `cargo test -p unifyterm-db`: 29 unit, 18 plugin, 2 Redis, 14 others passed; clippy clean.
- Root fix found on the real server: "read only" was taken from the `readonly` command flag, which
  Redis 7's PING and INFO lack. Now: no `write`, `may_replicate` or `admin` flag in COMMAND INFO.

### Round 1: the read-only rule at every entry (not clean)

- Read: `db/src/engines/redis.rs` whole (`run`, `class_of`, `class_in`, the refused list,
  `dangerous`), and the paths that reach `run` (window statement, agents' `query`).
- Found, in the code: a script's commands are not in its runner's flags. Redis before 6.2 marks
  `EVAL` neither `write` nor `may_replicate`, so `EVAL "return redis.call('SET',…)"` passed as
  read-only there. Kind: structural (the flags describe the command, not what a script runs).
  Other places with the same assumption: none (module commands carry their author's flags; not
  ours to judge). Fix: `EVAL`, `EVALSHA`, `FCALL` are always "may change"; the `_RO` forms stay
  read-only (the server holds them to it).
- Found, in the code: the class cache was keyed by `name|first argument`, so `GET a`, `GET b`
  each asked `COMMAND INFO`. Fix: the answer is kept per command name.
- Could it break what worked: `EVAL` with writes on and "may change" runs as before; `EVAL_RO`
  read-only runs as before (the test still checks it).
- Tests: a new check in `redis_as_the_person_and_agents_use_it`: `EVAL` that would `SET` is
  refused read-only with "runs a script", and `GET` after it reads the value unchanged. Real
  Redis 7 (docker, `--network host`, port 6390): 2 of 2 passed. `cargo test -p unifyterm-db`:
  29 unit, 18 plugin, 2 Redis, 14 others passed; clippy clean.

### Round 2: boundaries: long, cut and binary values (not clean)

- Read: every place a value is read up to a size and then decoded, in the whole workspace
  (`rg 'from_utf8\('`): db's Redis `key()` and preview, db's Postgres cells, temporal's payloads,
  queues' message details.
- Found, in the code (shared): a value read up to N bytes and cut inside a UTF-8 character was
  taken for binary and shown as hex: db Redis details (`GETRANGE 0 65536` of a long Chinese
  string) and queues' message details (values cut at 1 MiB, then 64 KiB). Postgres and temporal
  decode whole values: not affected. Kind: structural. Fix: one `ut_plugin_kit::text::utf8_of
  (bytes, cut)`, used by both; a cut value leaves the cut character out.
- Found, in the code: the preview of a Redis string sent `GET`, reading the whole value (up to
  512 MB) to show 200 characters. Fix: `GETRANGE` of 4 × 4096 + 4 bytes; a binary value cut so
  takes its whole length from `STRLEN`.
- Found by the new test: a cut Chinese value's details ended without `…` (21,845 characters
  left of 65,537 bytes, fewer than the 65,536 that `shortened` counts). Fix: a value cut by bytes
  ends with `…`.
- Could it break what worked: a value not cut decodes as before (`utf8_of(_, false)` is
  `from_utf8`); a short string previews the same (one call, `GETRANGE` instead of `GET`).
- Tests: kit `text_cut_inside_a_character_is_still_text` (6 cases); queues
  `values_are_shown_as_json_text_or_hex` (cut and not cut); db
  `a_long_text_value_is_read_in_part_and_stays_text` (real Redis 7: 30,000 × "订", the cell is
  text of 200 + "…", the details are text ending with "…"); it failed before the fix (hex).
  `cargo test -p unifyterm-db`: 29, 18, 3, 14 passed; kit and queues pass; clippy clean.
- Not a fault, noted: a key whose name is not UTF-8 shows with replacement characters and
  cannot be previewed (the tree keeps names as text).

### Round 3: the docs against the code (not clean)

- Read: `db/README.md`, `db/Cargo.toml` (descriptions, catalog entry en/zh), `docs/design-db.md`
  §10, against `redis.rs` and `main.rs`.
- Found, in the docs: the README and the catalog descriptions named no Redis at all (engine
  list, settings example, tree, details, preview, `c`, `T`, the read-only rule); the version was
  still 0.1.2. The design said "the plugin keeps no list of its own", untrue since round 1
  (`EVAL`, `EVALSHA`, `FCALL`), and did not say a string's preview reads a range.
- Fix: README (each row of the table, a Redis settings example, the read-only rule, the query
  time), catalog descriptions en/zh, version 0.2.0, design §10, `db/docs/release-0.2.0.md`.
  Checked the README's claims against the code: `--askpass` and `--tls` (`main.rs`), refused
  commands (`REFUSED`), the dangerous list (`dangerous`), 2,000 keys and 10 s (`TABLES_MOST`,
  `SCAN_WITHIN`), 50,000 members (`MEMBERS_MOST`), 200 detail members (`DETAIL_MEMBERS`).
- Tests: `cargo xtask check --tag db-v0.2.0` passes (version, notes); `cargo test -p
  unifyterm-db` 29, 18, 3, 14 passed.

### Round 4: error paths: time outs and what the link reads after (not clean)

- Read: `call`, `pipeline`, `memory`, `key`, `tables`, `alive` in `redis.rs`, and how
  `with_link` closes a link whose work failed.
- Found, in the code: a call that ran out of time marked the link broken, but the same operation
  went on using it. `key()` swallows a failed `MEMORY USAGE` and then sends `GETRANGE`; the late
  answer to `MEMORY USAGE` would be read as the value. Kind: structural (a broken link must send
  nothing). Fix: `call` and `pipeline` refuse on a broken link ("lost its place after a time out:
  read again"); `with_link` then opens a new one. Other engines: Postgres and MySQL cancel at
  the server and their drivers keep the protocol's place; queues' RabbitMQ is a request each;
  not affected.
- Could it break what worked: a link that never timed out is unchanged; `alive` already said a
  broken link was dead, so the next request opened a new one before too.
- Tests: `a_link_that_ran_out_of_time_sends_nothing_more` (a pretend server answers 300 ms
  late: the second command is refused, not given `+PONG`). With the guard removed it fails with
  `simple-string("PONG")` (the fault, shown); with it, passes. `cargo test -p unifyterm-db`:
  30, 18, 3, 14 passed; clippy clean.

### Round 5: three systems, repeated, and settings that change the server's answer (clean, 1 of 3)

- Same input, three runs a system (`cargo test -p unifyterm-db -p ut-plugin-kit --locked`):
  - Windows: 30, 18, 3, 14 passed, three times (Redis 7 real).
  - Linux (WSL, Ubuntu): 30, 18, 3, 14 and kit 37 passed, three times (Redis 7 real, from WSL).
  - macOS (aarch64): 30, 18, 3, 14 and kit 37 passed, three times. No Redis there: the three
    Redis tests return early (0.00 s); they ran for real on Windows and Linux.
- Settings take effect: `DB_TEST_REDIS` with database `3` (the tests write and read in db3):
  3 passed. Valkey 8 (`valkey/valkey:8`, port 6391): 3 passed; container removed.
- Review (the agents' tools diff, `db/src/tools.rs`): a Redis key in `db_tables` goes through
  `key()` with 4,000 characters, the same cut and `utf8_of` as the window; titles name Redis.
  No fault.

### Round 6: static consistency: declared but never read (clean, 2 of 3)

- Words: 140 in `db/src/words.rs`; each is read outside `words.rs` (a script searched `.name`
  for each): 0 unused.
- Settings: the code reads `connections` (`main.rs:185`) and `query_seconds` (`main.rs:200`);
  `locale` is read by the kit (`plugin.rs:1074` tests it). The README names these three only.
- Numbers in the README and the release notes against the constants: 4 MiB `ANSWER_MOST`, 45 s
  `QUERY_MOST`, 5 s `CATALOG_WITHIN`, 7 s `ASKED_STATEMENT`, 64 KiB `DETAIL_VALUE_MOST`, 200
  `DETAIL_MEMBERS`, 2,000 `TABLES_MOST`, 10 s `SCAN_WITHIN`, 50,000 `MEMBERS_MOST`. All agree.
- Version gates: the code asks `host_at_least(0, 38)` only (JSON details); the notes say 0.38
  for JSON and 0.30 for the rest, as 0.1.2 did.

### Round 7: concurrency and resources (clean, 3 of 3)

- Read: `with_link`: one lock a connection, waited `BUSY_WAIT` at most; a link whose work
  failed and is not `alive` is dropped (a Redis time out now always is, round 4), so the next
  call opens a new one.
- Three Redis test processes at once against one server (each its own pid prefix): 3, 3, 3
  passed (1.24 s, 1.31 s, 1.24 s).
- Resources: after the runs the server held 4 keys `ut_test_long_<pid>:text`, idle 25 min.
  Three new runs (alone, the whole package on Windows, Redis on Linux) left none, and `DEL`
  answered 1 in a run with a print. So the 4 came from runs made to fail on purpose (round 2
  before its fix, round 4's check), which end before the test's `DEL`. The tests' fault, not the
  plugin's (inferred from the idle times and the three clean runs): the round counts.
  Hardened: every key the Redis tests make expires in 600 s (`SET … EX 600`, `EXPIRE` after
  config's "no time to live" is checked). A run made to fail left its key with `TTL` 599.
  The 4 old keys deleted; the server is empty.
- `cargo test -p unifyterm-db --test redis`: 3 passed; clippy clean.

db 0.2.0: accepted (rounds 5, 6, 7 clean).

## discovery 0.2.0: Nacos configs (before the rounds)

- `cargo test -p unifyterm-discovery`: 19 unit, 28 plugin passed, 2 ignored (real servers).
- `real_nacos_configs` against real Nacos 2.5.1: passed (0.22 s); against real Nacos 3.1.1:
  passed (0.24 s): the list, the content with type and modified time, `v` opening the history,
  "changed" then "added", the newest change as a diff `-port: 8080` / `+port: 9090`.
- An agent's `config` tool: the person is asked once a run (yes: the content; no: refused with
  "did not allow"); `history: true` asks nothing.
- Found while building: the agent run's config tool said "Not read yet" because it took the
  Nacos version from the window's memory, which a tool run does not have. Fixed: the version
  comes from the snapshot the tool reads.
- Clippy: `change_content` took 8 arguments; a `Named { group, data_id }` now carries the
  config's name through `config`, `history` and `change_content`. The agent `config` tool's
  history branch is its own function.
- Rounds: not yet.

### Round 1: logic and invariants: what is said about a config's content (not clean)

- Read: `configs.rs` (rows, details, content held by md5, history and diffs), `nacos.rs`
  (`content_of`, `full_of`), `tools.rs` (the `config` tool).
- Found, in the code: whether a content was cut was guessed from its length
  (`content.len() >= CONTENT_MOST`) in the details and the agents' tool. A config of exactly
  1 MiB was said cut (it was whole); a cut before a 3-byte character left 1 MiB − 1 byte and was
  not said cut. Kind: structural (the one who cuts knows; the length is a guess). Fix:
  `content_kept` returns the content and whether it cut it; `Full.cut` carries that to both.
  Same shape elsewhere (`rg '\.len\(\) >= [A-Z_:]*MOST'`): 7 places, all loop limits or byte
  caps without characters; none says "cut" from a text's length.
- Not changed, noted: a history entry's content is cut the same way and its diff does not say
  so (a config over 1 MiB in history is rare; the diff shows what was read).
- Tests: `content_is_said_cut_by_the_cut_not_by_its_length` (exactly 1 MiB: whole; a "订" across
  the end: 1 MiB − 1, cut). `cargo test -p unifyterm-discovery`: 20 unit, 28 plugin passed,
  2 ignored; clippy clean.

### Round 2: boundaries: a cut list, a config that is gone (not clean)

- Read: the agents' `configs` and `config` tools, `Client::config`, against real answers.
- Found, in the code:
  1. The `configs` tool did not say a list was cut at 5,000 (the window and the `services` tool
     do). Fix: the registry line ends with "(Only the first 5,000 configs are shown.)".
  2. The `config` tool refused a config past a cut list ("No config … as last read"), though it
     may be there. Fix: `holding()`: the registries that list it, else the one registry whose
     list was cut (two cut: neither); Nacos says if it is there.
  3. A config not there was read as a malformed answer (2.x) or a bare 404 (3.x). Real answers,
     asked of Nacos 3.1.1 and 2.5.1 started for this: 3.x `404 {"code":20004,"message":"resource
     not found"}`; 2.x `200` with an empty body. Kind: structural (Nacos says "not there" its own
     way per version; one outcome for both). Fix: `Failure::NoConfig`, said "Nacos has no such
     config (deleted since the list was read, or past the list's cut and not there)". Reached
     from the window too: a config deleted after the list was read.
- The pretend Nacos now answers a missing config as each real one does (it answered nothing
  before, a test harness gap).
- Could it break what worked: a listed config is found as before (`holding` returns the same
  registries); `NoConfig` only replaces errors.
- Tests: `a_config_past_a_cut_list_is_asked_of_the_one_registry_cut` (listed, none, one cut,
  two cut); `configs_of_3x_and_2x_…` now deletes a config after the list and reads its details:
  "no such config" on 3.x and 2.x. Without the mapping it fails ("The server answered 404:
  resource not found"). `cargo test -p unifyterm-discovery`: 21 unit, 29 plugin passed;
  `real_nacos_configs` against Nacos 3.1.1 and 2.5.1: passed; clippy clean. Containers removed.
- (1) and (2) together: `a_cut_config_list_is_said_and_a_config_past_it_is_asked_of_nacos` (the
  pretend Nacos says 1,000 pages: the plugin stops at 50, cut): the line says the cut, and a
  config past it is asked of Nacos (`history/list?…nope.yaml` in its log). Without each fix it
  fails.

### Round 3: the docs against the code (not clean)

- Read: `discovery/README.md`, `Cargo.toml` (version, catalog en/zh), `docs/design-discovery.md`
  §11, `discovery/demo/`, against `configs.rs`, `tools.rs`, `main.rs`.
- Found, in the docs:
  1. The README, the catalog descriptions and the version (0.1.1) said nothing of configs.
  2. Design §11 against the code: the history's last column is the config, not md5; the
     filters are six fixed ones, not "a type that is there"; the agents' tool takes `data_id`
     and `history`, not `dataId` and `version`; a missing config and a cut list were not said.
  3. The demo's pretend Nacos answered services only: with 0.2.0 its Configs view would say
     "404" in a recording.
- Fix: README (intro, Needs: 0.38 / 0.40 and the account's READ on configs, three rows, the
  agents row, Safe by default, Not in this version), catalog en/zh, version 0.2.0, design §11,
  `discovery/docs/release-0.2.0.md`; the demo: `configs.json` (4 made-up configs, the history of
  two) and `nacos.ps1` answering the five config paths in the shapes Nacos 3.1.1 answers.
  Claims checked against the code: 100 changes (`PAGE_SIZE`), 200 contents held
  (`CONTENTS_HELD`), 5,000 configs (50 pages of 100), the filter names, the tools' fields.
- Tests: each demo path asked by hand (list, content, a missing one: `404` code 20004, history,
  one change). The plugin against the demo (a copy of `real_nacos_configs` pointed at it, not
  kept): 6 rows (2 groups, 4 configs), the details, 3 changes, the newest diff
  `-  timeout: 3s` / `+  timeout: 5s`: passed. `cargo xtask check --tag discovery-v0.2.0`
  passes; `cargo test -p unifyterm-discovery`: 21 unit, 29 plugin passed.

### Round 4: static consistency: declared but never read (clean, 1 of 3)

- Words: 134 in `discovery/src/words.rs`, each read outside it: 0 unused.
- Settings: `registries`, `grpcurl`, `refresh_seconds` (10 to 3600, default 30) and
  `probe_seconds` (1 to 30, default 5) are read (`main.rs:182-189`); `locale` by the kit. The
  README names these five, with the same ranges.
- Actions: `probe`, `versions`, `refresh` declared; each has its branch in `action/run`.
- Times and sizes in the README against the constants: 10 s `REQUEST_WITHIN`, 60 s
  `READ_WITHIN`, 16 MiB `ANSWER_MOST`, 7 s the tools' `READ_WITHIN`, 512 and 300
  (`NAME_MOST`, `SAID_MOST`), 200 a gRPC server's names. The config tool's `waitSeconds` 145 ≥
  7 s read + 130 s asking + 7 s content (144 s). All agree.
- Tests: the same code as round 3's run (21 unit, 29 plugin passed).

### Round 5: the same input on three systems, three times (clean, 2 of 3)

- Linux (WSL): 21 and 29 passed, three times (before and again after the change below).
- Windows: runs 1 and 2 passed; run 3 failed one test, `a_stuck_grpcurl_is_ended_and_the_row_says_why`
  (a probe must end within 4 to 10 s). Alone it passed 8 times of 8. Not the code (evidence:
  it passes alone; it has been listed since 2026-12-08 as failing only under load; the probe's
  code, `grpc.rs`, is unchanged since 0.1.1, `git diff discovery-v0.1.1..HEAD` empty for it).
  The load is the suite's own: 28 other tests start programs beside it (inferred: this run had
  nothing else on the machine). The round counts.
  Hardened, as git, github, mcp and feishu were: `TURNS` in the test fixture; a test that counts
  seconds takes `Fixture::alone()`, the others `Fixture::new()` (a read turn; a second fixture in
  the same test takes none, as a second read lock while a writer waits may never come).
  After: Windows 5 runs of 5 passed (21, 29); Linux 3 of 3; macOS 3 of 3 (21, 29). The suite
  takes 22 s instead of 12 s.

### Round 6: error paths, locks and memory (not clean)

- Read: `configs.rs` (`content_of`, `versions`, `history_row`, `change_content`), the held
  lock against each request: every Nacos request is made with no lock held, and
  `peer.changed` is called after the lock is let go. No fault there.
- Found, in the code: what is held in memory was bounded by count only: 200 contents and one
  config's changes (up to 100), each up to 1 MiB: 300 MiB at worst. Kind: boundary (a bound
  that counts items whose size varies). Fix: `HELD_BYTES` 16 MiB for each: `make_room` lets the
  oldest contents go until the new one fits; the changes are let go when the next would not fit
  (asked again when shown).
- Same shape elsewhere: queues kept 1 MiB of each message though its details show 64 KiB (a peek
  of 500: 500 MiB; Kafka gathers 1,000 before keeping the newest). Fixed at the root there:
  `MESSAGE_MOST` is what the details show, 64 KiB, and `DETAIL_MOST` is taken from it (one
  number); RabbitMQ's `truncate` asks the server for no more. db: result values 4 KiB, 500 rows;
  previews read by page, not held: not affected.
- Could it break what worked: below 16 MiB nothing goes that went before (the count rules as
  before); the test checks that a lone small content stays.
- Tests: `held_contents_stay_within_their_count_and_their_bytes` (205 small: 200 kept, the oldest
  gone; 20 of 1 MiB: 16 kept, at most 16 MiB at each step). With the byte bound removed it fails
  (17,825,792 bytes held). `cargo test -p unifyterm-discovery`: 22 unit, 29 plugin passed;
  `cargo test -p unifyterm-queues`: 52 unit, 3 plugin passed; clippy clean for both.

### Round 7: others' words: names, contents and changes from whoever published (clean, 1 of 3)

- Read: where a config's names reach a cell, a row id, a tool's line: `config_of` and
  `change_of` take every name through `plain` (control characters to spaces, `one_line`, cut at
  512); a row id joins names with `\u{1f}`, a control character, so a name never holds it. The
  content keeps its lines and goes in a fence longer than any run of backticks in it (round 3's
  test); the tools' titles say contents and names are data, not instructions.
- Tests: `a_config_s_names_are_plain_one_line_text` (a data id with `\u{1f}`, a line break and
  `ESC[31m`; a group with `\r\n` and U+202E; an app with BEL; a user with an OSC title; an IP with
  a line break): no control or direction character is left, the name's end is kept.
  `cargo test -p unifyterm-discovery`: 23 unit, 29 plugin passed; clippy clean.

### Round 8: the mechanisms run: a change on the server reaches the window (not clean)

- Asked: a config changed on the server, then `R`: do its details show the change?
- Found, in the code: on 2.x they did not. A content is held while the list's md5 is the same;
  2.x's list gives no md5, so it was held a minute whatever `R` did (the test: 30 s after `R`,
  still `port: 9090`). 3.x: shown at once (its md5 changed). Kind: boundary (`R` did not reach
  what was held). Fix: `R` lets the held contents go; the history's entries (which never change)
  stay. Same shape elsewhere: queues' `R` reads all again; db holds only COMMAND INFO flags; the
  probes are refreshed by `p`, as designed. README and design say what `R` does.
- Tests: `a_config_changed_on_the_server_shows_after_r` (3.x and 2.x: the content changed on
  the pretend Nacos, `R`, the details show `port: 7070`): failed on 2.x before the fix, passes
  after (0.85 s). `cargo test -p unifyterm-discovery`: 23 unit, 30 plugin passed; clippy clean.

### Round 9: the same input gives the same output (clean, 1 of 3)

- Read: the order of what is shown: the list is sorted by group, then data id, and each kept
  once (`nacos.rs`, `configs()`), whatever order the pages came in; counts follow the words'
  order; the held contents' `HashMap` is only looked up, never listed.
- Tests: in `agents_list_configs_…`, two separate agent runs answer `discovery_configs` with
  the same text, and the window's config rows read twice serialize to the same JSON. The whole
  suite three times on Windows: 23 and 30 passed each time. Clippy clean.

### Round 10: invariants at every entry: read only, contents in memory only (clean, 2 of 3)

- Read: every request to Nacos is a GET but the login (`nacos.rs:498`, the one POST); a run
  for agents refuses `action/run` and `sources/*`; `discovery_config` gives a content only after
  `contents_allowed` (asked once a run), its history gives none, `discovery_configs` gives none
  (2.x's list carries contents: `Config.content` is `#[serde(skip)]` and never printed).
- Tests: `configs_of_3x_and_2x_…` now reads every file the plugin wrote (after the list, the
  details and the history were shown) and finds no content in any, on 3.x and 2.x. With
  `#[serde(skip)]` turned into `#[serde(default)]` it fails: "Nacos 2: a content in
  …\data\registry.json". The agents' question is tested by `agents_list_configs_…` (yes: given,
  asked once; no: "did not allow"; no way to ask: refused). `cargo test -p unifyterm-discovery`:
  23 unit, 30 plugin passed; clippy clean.

### Round 11: the final code on real servers and three systems (clean, 3 of 3)

- Real Nacos, started for this (auth on, made-up password, `app.yaml` published twice),
  removed after: `real_nacos_configs` passed on 3.1.1 (0.24 s) and on 2.5.1 (0.24 s).
- Linux (WSL): 23 and 30 passed, three times. macOS (aarch64): 23 and 30 passed, three times.
  Windows: round 10's run of the same code (23, 30).

discovery 0.2.0: accepted (rounds 9, 10, 11 clean).

## updates 0.1.0 (new)

### First runs

- Unit: 9 passed. Plugin tests with `examples/fake_manager.rs`: 2 passed after two fixes:
  - Code: a failed manager showed under Held (and Major) with no package there. Now a manager
    shows under Held and Major only with packages there.
  - Test: the details' time was sent as a number; the protocol's detail value is text. Fixed in
    the code (local time and "N ago").
- Real managers, counted against the managers' own output:
  - Windows: winget 38 (winget says "38 升级可用"), scoop 9 (its 10th app is a failed install,
    left out by design), npm 4, rustup 0; choco, cargo not found.
  - Linux (WSL): apt 72 (`apt list --upgradable | grep -c upgradable` = 72), npm 2 (= 2),
    rustup 0.
  - macOS: brew 195, npm 12, rustup 0; all read, none failing.
- `ut plugin check` (ut 0.39.0): views, tree, keys `u U i R`, the tool `updates_list`; passed.

### Round 1: logic and invariants (not clean)

Read: `main.rs` (checks, waking, rows, actions), `tools.rs`. Found, in the code:

1. `rest_for` took the oldest check of every manager kept, also of one turned off since: with an
   old check kept, the loop woke every second and checked nothing. Now only managers found count
   (`oldest_check`, unit-tested: off ones do not count, one never checked is due at once, none
   found is never due).
2. With a search, a failed manager with no matching package still showed. Now a search hides
   every manager without a match.

Also found, in the test harness (not the code, so it would not restart the count by itself):
the fake wrote a call line in pieces (`writeln!`), and the managers are asked side by side, so
lines interleaved on the Mac (`calls.txt` read "rustupscoop npmcheck brewoutdated …"). Fixed: one
write a line. A rerun of only `--test plugin` does not rebuild examples, so it ran the old fake
once more; the full `cargo test -p unifyterm-updates` builds them.

Tests after the fixes: Windows 10 unit + 2 plugin passed; Linux 10 + 2 and the real check
(apt 72, npm 2, rustup 0); macOS 3 runs of 10 + 2, all passed; clippy clean on all three.

### Round 2: boundaries, and whether settings take effect (not clean)

New test `the_last_check_is_made_again_once_older_than_check_hours`: a kept check 2 hours old is
made again at the start with `check_hours = 1` (1 call to brew) and not with the default 6 (0
calls, the kept rows and line shown); a kept file that is not JSON is taken as never checked.
Read: the empty cases (no manager found: no check, the loop rests `check_hours`; a filter name
not known: Outdated; tool `limit` 0: 1; a hold on a failed manager's package: refused).

Found, in the code: the line at the top said "1 updates (brew 1)". Now "1 update" (its own
words, `by_count`), in English and Chinese.

Tests: Windows 10 unit + 3 plugin passed; clippy clean.

### Round 3: the docs against the code (not clean)

Read: README, `design-updates.md`, `design-batch-1210.md`, the words, the manifest. Found:

1. Design: the source column was to show "brew's tap"; the code shows the cask mark (and apt's
   suite, dnf's repository). Design fixed.
2. The note on `i` and the README said "the manager still upgrades it with `U`", but npm's `U`
   named only packages not held. One rule now, for every manager: holding only hides a package
   here, and `U` upgrades everything the manager has newer (most managers' "upgrade all" cannot
   leave one out). Code, words (en, zh), README and design say so; the plugin test holds
   `@demo/cli`, and `U` on npm still names it; `i` again says "Released".
3. Batch design: "winget's PowerShell module when present" (not used); now "scoop's objects as
   JSON; winget's table, read from the right".

Tests: Windows 10 unit + 3 plugin passed; clippy clean.

### Round 4: error paths, locks and timeouts (clean, 1 of 3)

Read: `check`, `check_one`, `due`, `rest_for`, `act`, the kit's `Program::run` as used (a manager
past 60 s is ended and its row says so), the order locks are taken (`kept`, `checking`,
`rechecks`: never two at once; no lock held while UnifyTerm is told), the winget table's edges
(the header and spinner before the dashes are skipped; `< 1.2` versions; a cut-off id with `…`
is not plain and is left out), the release notes. Nothing found.

Tests: `cargo xtask check --tag updates-v0.1.0` passed (after `updates/docs/release-0.1.0.md`
was written); Windows workspace `cargo test --workspace --locked --no-fail-fast`: 38 test
binaries, 708 passed, 0 failed; `cargo fmt --all --check` 0; workspace clippy `-D warnings`
clean.

### Round 5: the mechanisms run, the same each time (clean, 2 of 3)

New ignored test `an_upgrade_s_manager_is_checked_again_a_minute_later`: after `u` on an npm
package, npm is not asked again within 55 s, is asked again by 60.4 s, and brew is not: passed
(60.39 s). Already held by tests: `R` asks every manager again; `check_hours` decides a check at
the start; a manager's setting names its program or turns it off; a run for agents asks no
manager.

Repeatability: 3 runs on each system, each 10 unit + 3 plugin passed (Windows 0.87–0.92 s,
Linux 0.82 s each, macOS 1.06–1.21 s). Rows come in one order (managers in a fixed order,
packages as the manager gave them; serde_json keeps keys sorted).

### Round 6: others' words, and the real managers again (clean, 3 of 3)

Read: where a manager's words go. Package ids reach a cell, the agent's text and a tab's command
only when plain (no blank, no shell character, no leading `-`; `cmd /c` sees no `& | % ^`);
npm, brew, scoop, choco, apt, dnf, cargo and rustup names are their ids; a winget name is one
line of its table, so it cannot add a line to an agent's text. The tool marks the names as data.
Nothing found.

Real managers, each count against the manager's own:

| System | Plugin | The manager itself |
|---|---|---|
| Windows | winget 38, scoop 9, npm 4, rustup 0 | winget "38 升级可用", npm 4 |
| Linux | apt 72, npm 2, rustup 0 | apt 72, npm 2 |
| macOS | brew 195, npm 12, rustup 0 | brew 195 (formulae not pinned + casks), npm 12 |

updates 0.1.0: accepted (rounds 4, 5, 6).

Seen on the Mac, not this plugin's: brew warns that the UnifyTerm cask in the newdee tap uses
`depends_on macos:` with a string, which brew deprecates (`Casks/unifyterm.rb:20`).

## queues 0.1.0 (new)

### Before the rounds

- The window, the model and the tools: written here. The engines: Kafka (rdkafka), RabbitMQ
  (management HTTP API, ureq) and RocketMQ (rocketmq-rust) each by a helper agent against a real
  server in docker, then read and merged here:
  - Kafka 3.9.1 (KRaft, SASL PLAIN): 19 of 19 engine tests, twice; a group's offsets the same
    after 2 reads and 2 peeks; the peek group never shows on the cluster.
  - RabbitMQ 4.4.1: every real-server engine test passed.
  - RocketMQ 5.3.2: 13 of 13, three runs; `billing`'s offsets the same after the peeks. Two
    faults of rocketmq-protocol 1.1 met and worked around without own protocol code: topic stats
    fail on a Java broker (no `topicPutTps`: offsets asked queue by queue, 32 at a time); a Java
    client's running info cannot be read (`cachedMsgSizeInMiB`: the member stays empty).
  - `#![recursion_limit = "256"]` in `main.rs`: proving the RocketMQ admin client `Send` goes past
    128 (the crate itself uses 256).
- Found in discovery's round 6 and fixed here: each message was kept up to 1 MiB though the
  details show 64 KiB; now `MESSAGE_MOST` is 64 KiB.
- README, release notes, design as built: written.

### Round 1: invariants at every entry: nothing produced, committed or changed (clean, 1 of 3)

- Read: every engine's calls. Kafka: `enable.auto.commit` and `enable.auto.offset.store` false
  (a unit test checks the config), no commit call, a group's offsets by `committed_offsets`
  (OffsetFetch) from a client that never subscribes; producing and creating topics only in the
  tests' fixtures. RocketMQ: pulls by offset, no offset update. RabbitMQ: GETs, and one POST,
  `get` with `ack_requeue_true`, only from `P` (whose action carries `confirm`) and never for
  agents (`peek_is_harmless`). A run for agents: one gate refuses `action/run` and `sources/*`.
- Tests: `agents_read_the_lag_and_are_refused_a_rabbitmq_peek` now also adds a connection from a
  run for agents: refused, "Agents only read", and no `connections.json` written. `cargo test -p
  unifyterm-queues`: 52 unit (7 real-server ones ignored), 3 plugin passed; clippy clean.

### Round 2: edges and hostile input: names from the server (not clean; count back to 0)

- Read: the model's numbers (`model.rs`): a never-committed offset (below 0) is not counted, an
  offset past the end gives lag 0 (`saturating_sub`, then `try_from` to 0), sums saturate, a
  rate is none when the count went back. No fault there.
- **Fault (code)**: names from the server reached the terminal and the row ids as they came. A
  RabbitMQ queue or virtual host may be named with any text: an escape (`\u{1b}]0;…\u{7}`) went
  into the table's cells and the details' titles; `\u{1f}`, the row id's separator, split the
  id into more parts, so that row's details answered "gone". Only the peeked messages' keys were
  put on one line (`main.rs`), nothing else.
  - Alone or shared: shared by all three engines and every name (topics, virtual hosts, groups,
    partitions, members, states, config values, headers). Kafka (topic names `[a-zA-Z0-9._-]`)
    and RocketMQ (`[%|a-zA-Z0-9_-]`) limit topic names, but not group ids, client ids, hosts or
    headers.
  - Structure or edge: structure. No place said "text from the server is cleaned here". Fixed
    once where it comes in: `engines::plain_read` on every read (`main.rs`, the one
    `client.read`), `plain_messages` on both peeks (`main.rs`, `tools.rs`). Names: the kit's
    `one_line` only (spaces and length kept, as they address the server: a peek, a page). Other
    words: also cut at 512.
  - New faults it could bring: a name that held control characters no longer matches the
    server's, so its peek fails with the server's "not found" (said in README). Names without
    them are unchanged: `plain` writes only when `one_line` changed something, and the tests
    with ordinary names (`a_window_shows_…`, `agents_read_…`) pass unchanged.
- Tests added: unit `names_from_the_server_are_kept_plain_and_whole` (escapes, `\u{1f}`, a
  right-to-left override and a bell replaced; " eu west " kept with its spaces; a 300-character
  group name not cut; a 612-character state cut to 512 + `…`; headers). Plugin
  `a_queue_named_to_harm_the_terminal_is_shown_plain`: the pretend RabbitMQ lists
  `evil\u{1b}]0;owned\u{7}\u{1f}x\ny`; the row shows `evil�]0;owned��x y`, every row id has at
  most 4 parts, no cell holds `\u{1b}` or `\u{7}`, its details open.
- Mechanism check: without `.map(engines::plain_read)` the plugin test fails (no such row in
  20 s); with it, it passes in 0.16 s.
- Run: 53 unit, 4 plugin passed; clippy clean. README "Safe by default" and design §7 say it.

### Round 3: error paths: what a failed connection is said as (not clean)

- Read: how each engine words a connection that fails. Kafka: "no broker answered at X" when
  librdkafka saw the broker down, "… within N s" only on a timeout. RocketMQ: "no RocketMQ name
  server or broker answered at X". RabbitMQ: "no answer from X within 10 s" for a refused
  connection, a reset, an unexpected end and no route alike.
- **Fault (code)**: RabbitMQ's words for a refusal were not true. A closed port refuses at once;
  the row said the plugin waited 10 s. Kept from before the rounds as an open item, fixed now.
  - Alone or shared: alone. The other two engines claim no wait for a refusal (read above).
  - Structure or edge: edge, fixed in place in `rabbitmq::unreached`. Timeout, or `TimedOut`:
    "no answer from X within N s". Refused, or `ConnectionFailed`: "nothing took the connection
    at X: is the management plugin on, at this port?". Reset, aborted, not connected, unexpected
    end: "X closed the connection: is it the management plugin's address, with http or https as
    it wants?". No route: "X cannot be reached from here". Other I/O: the error on one line.
  - New faults it could bring: none seen. Each case was "no answer" before and gets its own
    words now. Errors that are not I/O (TLS, an unknown host, a bad address) keep their arms.
- Tests: unit `a_connection_refused_closed_or_unanswered_is_said_as_such` (6 errors, 4 wordings);
  unit `a_closed_port_says_nothing_took_the_connection` and plugin
  `a_connection_that_does_not_answer_…` (port 9) against real closed ports: Windows gives
  `ConnectionFailed` or `ConnectionRefused`, both said as "nothing took the connection".
- Run: 53 unit, 4 plugin passed; clippy clean.

### Round 4: the final code on real servers, repeated (clean, 1 of 3)

- Servers (made-up names and passwords, docker in WSL, host network):
  - Kafka 3.9.1 (KRaft), a plaintext listener and a SASL PLAIN listener.
  - RabbitMQ 4 with management. The fixture: vhost `shop` (`orders` with 3 messages: text, JSON
    with headers and a time, 4 bytes; `payments` with policy `shop-limits` and the consumer
    `billing-worker-1`, kept by a pika script; `shipments` quorum; `reminders` TTL 600000), and
    `audit-log` in `/`. Under host networking, RabbitMQ's own start of epmd fails
    (`nodistribution`); `epmd -daemon` before `rabbitmq-server` starts it. That is the test
    environment, not the plugin.
  - RocketMQ 5.3.2: a name server, broker `broker-a`. Topic `orders` 4 queues, 240 messages with
    keys and tags; `billing` consumed then left 40 behind; `audit` a push consumer online.
- Windows: `cargo test -p unifyterm-queues -- --include-ignored --test-threads=1` 3 times: 60
  unit (the 7 real-server tests among them) and 4 plugin passed each time (23.8 s, 22.9 s, and the
  first run 12.8 s for the 7 alone).
- Linux (WSL, the same servers): the build with librdkafka from source (cmake, perl) took 1 m 5 s;
  3 runs, 60 + 4 passed each time (15.7 to 16.8 s).
- macOS: not run. The Mac's disk had 113 MB free of 461 GB; the build stopped with "No space left
  on device (os error 28)" while compiling `rocketmq-client-rust`. Not the code: the error is the
  disk's. The test build there (3.9 GB, mine) was removed, leaving 3.9 GB free; the Mac's own
  files were not touched. macOS is built and checked by the release's CI.
- Checked: the RabbitMQ peek put the messages back (orders still 3 after each run); `billing`'s
  offsets unchanged by the peeks (the RocketMQ test checks it).

### Round 5: static consistency, and the docs against the code (not clean; count back to 0)

- Words: 112 declared, 112 used (each `words.<name>` searched in `main.rs`, `tools.rs`,
  `kept.rs`, the engines). Settings: `connections` (8 fields), `refresh_seconds` (10, 5 to 600),
  `lag_warn` (1000), `peek_count` (20, 1 to 500), `kcat`, `mqadmin`, and `locale` (read by the
  kit's `Hello`): all read, defaults and limits as the README says. Bounds: 10 s a request, 30 s
  a read, 2,000 topics and groups, 64 KiB, 500: as the README and design say. Filters, trend (4
  reads), internal topics (Kafka `__*`, RabbitMQ `amq.*` or flagged, RocketMQ system, `%RETRY%`,
  `%DLQ%`): as said. An older host without `person/confirm`: `ask_person` gives none, the peek is
  refused.
- **Fault (code)**: `T` on Kafka ran `kcat -L -b <address>` only. On a connection with TLS or
  SASL, kcat tried plaintext and could not connect: the tab showed a failure for every secured
  cluster.
  - Alone or shared: RocketMQ's `mqadmin` takes the ACL keys from its own config file (no
    argument for them), and RabbitMQ opens a page in the browser (the browser asks). Only Kafka
    left settings out that the tool cannot find by itself.
  - Structure or edge: structure. The settings the plugin connects with (`kafka::settings_of`)
    were known only to the engine; the tab made its own, shorter list. Fixed: `kcat_arguments`
    takes kcat's `-X` arguments from `settings_of` itself (the protocol, mechanism, user, TLS
    checks; never the password), so the two cannot drift. The password stays out, as in db's
    `T`: kcat cannot ask for one, so it is `sasl.password` in kcat's own config (README).
  - Found with it: a topic or group named with a leading `-` was passed after `-t`/`-g`, where
    a tool may read it as an option. Now it is not passed and the cluster's view opens, as db
    does with such values.
  - New faults it could bring: a plaintext connection now gets `-X security.protocol=PLAINTEXT`,
    the same as kcat's default. A kcat config file's own settings for that cluster are
    overridden by the plugin's, which are the settings the plugin reads that cluster with.
- Tests: unit `kcat_is_given_the_protocol_mechanism_and_user_but_never_the_password` (SASL_SSL
  with SCRAM-SHA-512 and insecure TLS: 5 settings, no password; plaintext: 1 setting). Plugin
  `t_on_a_secured_kafka_gives_kcat_its_settings_but_not_the_password` (the action's tab command,
  exactly). Mechanism check: without the `extend` line, the plugin test fails.
- Run: 54 unit, 5 plugin passed; clippy clean. README `T` row and design §4 say it.

### Round 6: concurrency, resources and time outs (clean, 1 of 3)

- Read: `with_client`. One slot a connection; a second caller tries the lock every 50 ms until its
  own deadline, then says "busy"; a poisoned lock is taken over; a client whose connection
  changed is dropped; after an error the client is dropped and the next call connects anew; a
  panic in an engine is turned into an error (`unpanicked`). `close` takes the slot out of the
  map; a call still holding it finishes and its client is dropped with it. `read_all` reads the
  connections side by side in scoped threads, each by its own deadline.
- Experiment (a test written for this round and not kept): one server that takes connections
  and never answers, named as a Kafka, a RabbitMQ and a RocketMQ connection, reads every 5 s.
  - Each was "failing" after 10.1 to 10.3 s (the 10 s a request), in true words: "no broker
    answered at … within 10 s"; "RocketMQ at … did not answer in time (transport.response.
    timeout …)"; "no answer from http://… within 10 s".
  - After 70 s: 20 connections taken, 3 still open (one attempt in progress for each engine),
    17 closed by the plugin. No sockets left behind.
- No fault found. Not run again on the other systems: no code changed since round 4's runs but
  round 5's (`T` and its tests, run here: 54 unit, 5 plugin).

### Round 7: the same input gives the same output; the final code on real servers (clean, 2 of 3)

- New plugin test `two_runs_on_the_same_answers_give_the_same_rows`: three plugin processes in a
  row on the same pretend RabbitMQ; the topics and groups rows of each, as JSON, compared whole.
  Separate processes, because Rust's `HashMap` order changes from one process to the next.
- It failed 1 of 3 times on Windows, 1 of 3 on Linux, then 8 of 15 on Windows. The two JSON
  texts were 956 characters each and differed only in the connection row's `state`, the time of
  the read ("2026-12-10 20:16:45" against "…:46"). That cell is the time by design (README:
  "The state: when read"). The fault was the test's expectation: it counts (rule: an error in
  the check). The test now takes that cell out of the comparison and checks it is a time
  (`%Y-%m-%d %H:%M:%S`). After that: 15 of 15 passed on Windows, 5 of 5 on Linux. The rest of
  the rows (ids, order, every other cell) were the same in all 18 failed and passed runs.
- The final code with the real servers (Kafka, RabbitMQ, RocketMQ as in round 4), `--include-
  ignored --test-threads=1`: Windows 3 runs, 61 unit passed each (22.9 to 23.8 s); Linux 3 runs,
  61 unit passed each (15.2 to 16.1 s). Plugin tests: 6, passed in every run but the 2 failures
  above. Clippy clean.

### Round 8: the mechanisms run: a setting changed changes what the plugin does (clean, 3 of 3)

- Mutations, each alone, the whole suite run after each:
  - `lag_warn` ignored: `a_window_shows_…` fails (it sets 2 and expects lag 5 "lagging").
  - `peek_count` ignored, and `refresh_seconds` ignored: **every test still passed**. The code
    read both (round 5), but no test showed either one taking effect.
- So the behaviour was checked first, by hand through a new test: the code was right (no code
  fault; the gap was in the tests, which counts). New plugin test
  `peek_count_and_refresh_seconds_take_effect`. The pretend RabbitMQ now keeps each request's
  body. With `peek_count` 7, `P` asks RabbitMQ for `"count": 7`. With `refresh_seconds` 1 (below
  the least, 5), the next read comes after 5.06 s, between 4 s and 9 s, with no `R`.
- The test against mutations: `peek_count` ignored: fails at once (the default 20 asked).
  `refresh_seconds` ignored: fails after 9.35 s (the default 10 s). The least not applied (1 s):
  fails ("read again after 1.006768s"). Unchanged code: passes in 5.06 s.
- `p` and `P` build the same `Peek` with `self.peek_count` (`main.rs`), so the value reaches
  Kafka and RocketMQ's peeks too.
- Run: Windows 54 unit and 7 plugin passed; Linux the plugin tests 3 times, 7 passed each
  (5.07 s each). Clippy clean.

queues 0.1.0: accepted (rounds 6, 7, 8). Not run on macOS (the Mac's disk was full, round 4):
the release's CI builds and checks the macOS programs.

## jobs 0.1.0 (new)

### Before the rounds

- Real admins in docker: XXL-Job 3.2.0 and 2.4.2 on one MySQL 8, each with a made-up executor
  (a small Python program speaking the executor's protocol: `/run`, `/log`, `api/registry`,
  `api/callback`) and four made-up jobs (`demoJobHandler` with parameter `region=eu-test`,
  `failingJobHandler`, `slowJobHandler`, a stopped one).
- Found while building, against the real admins, and built in (design §7):
  - 2.4.2 answers 3.x's login path (`auth/doLogin`) with a redirect to its login page, not 404:
    the first build said "no XXL-Job admin". Either answer now means "not this version".
  - 3.2.0 keeps one session a user: a second login of `admin` ended the first (2.4.2 kept both).
    The plugin now stops logging in when its session ends twice within 10 minutes.
  - 3.2.0 answers a refusal for want of the admin role with code 203, as it answers "not
    logged in": only the words "not login" mean logged out. Before, a user without the admin
    role would have been logged in again and again.
  - A user without the admin role cannot list the executors (both versions), and in 3.x not the
    jobs and runs of all executors: said as such.
- Tests: 14 unit, 7 plugin (a pretend admin answering as 3.2 and 2.4 do: their logins, code 203,
  redirects, paging, a log in two parts, trigger), 2 against the real admins (ignored unless
  `UT_JOBS_ADMINS` is set).

### Round 1: invariants at every entry: the only change is a run confirmed; a parameter never reaches an agent (not clean; count at 0)

- Each entry that reads or sends a job's parameter (`rg executor_param|password|cookie`):
  - The details of a job and of a run leave it out in a run for agents (`for_tools`).
  - `jobs_run`'s question shows it to the person; the answer does not repeat it.
  - Requests made: login, the three lists, `logDetailCat`, `trigger`. Only `trigger` changes
    anything, reached from `r` (the window confirms) and `jobs_run` (after a yes in that run).
  - A run for agents refuses `action/run` and `sources/*` before anything else.
  - The password goes in the login form only; the test's admin records every other request,
    and none holds it.
- **Fault (code)**: the run's log, and the executor's message, often repeat the parameter. XXL-
  Job's own sample handlers log it, and so does the made-up executor ("start demoJobHandler
  with parameter: region=eu-test", read on both real admins). Agents read logs through a run's
  details and `jobs_log`, so they read the parameter, against the README ("never given to
  agents").
  - Common or one place: common to every text from the executor that agents read (the log in
    details and in `jobs_log`, the handle message). The trigger message holds no parameter
    (checked on both admins).
  - Structure or edge: structure. The assumption "a parameter is only in its field" is false.
    The fix is one shared step at the outputs to agents: `for_agents` hides each parameter of
    the admin's jobs, and the run's own, whole and line by line (lines of 4 characters or more),
    as `‹parameter›`.
  - New faults it could bring: the window is unchanged (`for_agents` returns the text as it is
    there). A short value (`1`, `true`) would hide common words, hence the 4-character least.
    A parameter repeated inside another word is hidden too; acceptable for agents.
- Tests: unit `parameters_are_hidden_whole_and_line_by_line`; plugin: the pretend run 101's log
  repeats `region=eu-test`, and agents read `start with parameter: ‹parameter›` through
  `jobs_log` and the run's details. Mutation: `for_agents` made a no-op fails the plugin test.
  After the fix: 14 unit, 7 plugin passed; clippy clean.

### Round 2: edges and degenerate input (not clean; count at 0)

- Checked, no fault:
  - Times: both real admins write `2026-12-10T13:11:08.000+00:00` (the 2.4.2 container's clock
    was in CST, the JSON in UTC): read as RFC 3339.
  - Order: both versions' mappers sort runs by `trigger_time DESC` and jobs by `id DESC`, so
    paging runs newest first and stopping at the cutoff reads exactly the last `runs_hours`.
  - A run whose job is gone shows `#id`; a run not triggered has no log request; a log loop
    ends on `end`, an empty part, or a line number that does not move; `r`, `L` on a row that
    is not a job say "Choose a job"; an admin with nothing lists nothing.
- **Fault (code) 1**: pages are asked by offset. A run added between two pages moves the rest
  down, and the next page begins with runs already read: the same row id twice (a busy admin
  has more than 500 runs a day and new ones every few seconds).
  - Common or one place: common to the three lists (executors, jobs, runs): one shared
    `list`, fixed there.
  - Structure or edge: an edge of paging. Each id is kept once, and the next page starts after
    the rows given (not after the rows kept), so none is skipped either.
  - New faults: fewer than 500 rows: one page, as before.
- **Fault (code) 2**: an executor whose addresses are written by hand (`addressType` 1) was
  said to have "1 online". Those addresses are what the person wrote; whether they are up is
  not known. Now "1 written by hand", and the details' heading says so. One place: the
  executor row and its two headings, through one function.
- Tests: plugin `runs_added_between_pages_are_listed_once_and_hand_written_addresses_are_said_so`
  (600 runs, 3 added after the first page: 600 rows, each once; pages asked at 0 and 500).
  Mutation: the "once" check off fails it ("no run listed twice"). 14 unit, 8 plugin passed;
  clippy clean.

### Round 3: error paths, resources and time outs (not clean; count at 0)

- New plugin test `an_admin_that_does_not_answer_says_so_and_its_connections_close`: a server
  that takes connections and never answers. The admin's state says "no answer from
  http://127.0.0.1:…/xxl-job-admin within 10 s" after 10.4 s (between 9 s and 20 s asked). Each
  connection the plugin opened is closed after: read to its end (the request it sent, then
  EOF), none waiting. (The test's first form read one byte and took the request's bytes for an
  open connection: the test's error, fixed in it.)
- Checked, no fault: a missing `password_env` variable, a secret gone, and a refused login are
  each said in the admin's state; a request waits at most 8 s (`ASKED_WITHIN`) for the admin's
  one client, then says "still answering another request"; an admin changed while read is read
  again at once (the wake comes after the read); a panic in the client is an error.
- **Fault (docs)**: the README said the log is read "up to 1 MiB", as if a longer log showed its
  first 1 MiB. The executor sends the log from the line asked to its end in one answer, and one
  answer may hold 16 MiB: a log over 16 MiB is not read at all. The code says so ("The log
  could not be read: the answer from … is over 16 MiB"); the README, the release notes and the
  design now say it too. One place each (`rg "1 MiB"`).
- Test: the pretend run 102's log is 17 MiB; its details say it is over 16 MiB. 14 unit,
  9 plugin passed (10.7 s); clippy clean.

### Round 4: static consistency, and the docs against the code (not clean; count at 0)

- Every word declared in `words.rs` is used (110 of 110), and none used is missing; every
  setting the README names is read (`admins`, `refresh_seconds` 10 to 3600, `runs_hours` 1 to
  168, `locale`). The README's UnifyTerm versions match the code's (0.21 sources, 0.22 agents,
  0.25 tree and numbers, 0.26 `L`, 0.32 counts, 0.30 `person/confirm`).
- **Fault (docs) 1**: the README said the admin's error messages are "cut to their first line".
  The code puts them on one line, cuts them at 300 characters, and drops what follows `###`
  and the exception's class. The README now says that.
- **Fault (docs) 2**: design §7 says it lists what changed from the plan, and left out two: the
  admins are read in the background while the window runs (the plan: while a jobs view shows),
  and a failed last run makes the row red (the plan: a colored time cell). Both added.
- Tests, on Linux this time (WSL Ubuntu, the commit before these fixes; the code is the same):
  clippy clean; 2 runs, each 14 unit, 9 plugin and 2 against the real admins
  (`--include-ignored --test-threads=1`, 133 s) passed. Windows: 14 unit, 9 plugin passed.

### Round 5: the mechanisms run (not clean; count at 0)

- Mutations, each alone, with new tests where none would fail:
  - `runs_hours` ignored: no test failed. New `runs_hours_and_refresh_seconds_take_effect`
    (48 hours lists the run of 26 hours ago). With the mutation: fails ("not read in time").
  - `refresh_seconds` ignored: the same test (1 s, below the least, reads again after 10 s,
    between 8 s and 12 s): fails ("not read again" in 15 s). The least not applied: fails
    ("read again after 956 ms").
  - The host's version: new `an_older_unifyterm_is_offered_what_it_can_draw` (0.40: four
    views, keys r L T R; 0.25: no `job_runs`, no `L`, the tree; 0.21: no agents, no components).
  - The code was right in each: the gaps were in the tests (they count).
- Same input, same output: new `three_runs_on_the_same_admin_give_the_same_rows`, three
  processes on one pretend admin, the jobs and runs rows and counts as JSON (over 1,000
  characters), equal; 5 of 5 runs passed.
- **Fault (code)**: CI runs `cargo fmt --check`, and the jobs code had 78 places rustfmt would
  change: CI would have failed. Common: the whole workspace checked; one more place, in
  queues' tests (a test's assert written on one line). Both formatted (`cargo fmt`), no
  behaviour changed: jobs 14 unit, 12 plugin passed; queues 7 plugin passed. The workspace's
  `cargo fmt --check` and `cargo clippy --workspace --all-targets -- -D warnings` (as CI runs
  them) are clean now. From here each round runs both.

### Round 6: concurrency, locks and the order things happen in (not clean; count at 0)

- Tests first, on 9ffbb3c: Windows `cargo fmt --check` 0 places, `clippy -D warnings` 0; 3 runs,
  each 14 unit, 12 plugin (27 s) and 2 against the real admins (134 s) passed.
- Review: requests are answered one at a time (`kit/src/rpc.rs` `serve` loop), so two `sources/*`
  never race; the one thread besides is the background read. Locks held together: `known` then
  `added` (`facts`, `read_if_old`); no other pair, so no lock order can deadlock.
- **Fault (code)**: `R`, or a change of an admin in the admins view, clears `paused` while a
  background read runs. When that read then finds its session taken, it pauses the admin
  again, and the read `R` asked for skips it: the admin keeps saying "another login…" until a
  second `R`. (A change also could have its read written over by the old read.)
  - Common or one place: the two writers of `paused` other than the read (`R` and
    `changed_admins`): both now go through one `read_again`.
  - Structure or edge: structure. A read's result was written with nothing to say whether
    the person asked again meanwhile. Now `read_again` counts each `R` and change while it
    holds `known`; a read holds `known` while it compares the count it began with, pauses, and
    writes: either it writes before (and `read_again` clears after), or it sees a new count and
    lets its result go (the read asked for follows).
  - New faults: locks taken together are `known` then `paused` in both places, and nowhere the
    other way. A result let go means no new read shown for one read: the woken read follows
    at once. `R` with no read under way: as before.
- Test `reading_again_while_a_read_finds_its_session_taken_reads_again`: the pretend admin
  ends the first two logins' sessions and answers "not logged in" in 1.5 s; `R`, then `R`
  again while that answer is on its way. Before the fix: fails ("not read after the second R",
  logins stayed 2). After: 5 of 5 passed (1.7 s). The first form of the test passed before
  the fix: a session lost twice in one request says "keeps asking to log in", not "taken"; the
  test now has a read that logged in again first, as the real admin does.
- After the fix, Windows: fmt 0, clippy 0; 14 unit, 13 plugin, 2 real passed.

### Round 7: what agents get, and what the person is asked (not clean; count at 0)

- Tests first, on 4565a8a, Linux (WSL): clippy clean; 14 unit, 13 plugin (25.7 s), 2 real
  (133 s) passed.
- **Fault (code) 1**: `jobs_run` showed the person the first 500 characters of a parameter an
  agent gave, and sent the whole. An agent could put what the person should not miss after
  character 500. XXL-Job keeps a run's parameter in `executor_param varchar(512)` (both
  admins' databases, strict SQL mode), so a longer one cannot be written with the run (that
  part is from the schema: not tried, since a login then would have ended the Linux run's
  session).
  - Common or one place: both ways to run (`r` and `jobs_run`) go through `run_once`, which
    now refuses over 512 characters (`parameter_fits`); `jobs_run` also checks before asking,
    and shows the whole parameter.
  - Structure or edge: edge (a limit chosen without the admin's own).
- **Fault (code) 2**: `jobs_log` hid the parameters of the admin's jobs, and the run's own only
  when the run was among those read. A run older than `runs_hours`, run once with its own
  parameter, gave its log with that parameter. Now `jobs_log` gives the logs of runs read only
  (as its description says agents find them: in the runs view); an older run is refused with
  why. One place: the window's details are of rows read already.
  - Structure or edge: structure (the hiding needs the run's parameter; a log fetched by id
    alone did not have it).
- New faults: a parameter of 512 characters or fewer, and the runs read, behave as before
  (the agents test unchanged and passing).
- Tests: `jobs_log` of run 100 (26 hours ago) is refused; new
  `a_parameter_is_shown_whole_and_one_longer_than_xxl_job_keeps_is_refused_before_asking`
  (512: shown whole, with its end; 513: refused, no question, nothing sent). Mutations: the
  limit doubled fails it; the log of any run fails the agents test ("The log of run 100…").
  fmt 0, clippy `-D warnings` 0; 14 unit, 14 plugin passed. README, release notes, design
  updated.

### Round 8: the real admins check round 7's claims; repeated runs (clean; count 1)

- On the real admins (nothing else logged in as `admin` then): the report job triggered with
  a parameter of 512 and of 513 characters. Both versions answer `code 200` ("Success" on
  3.2) to both; a run row is written for 512 only, and each admin's log says `Data too long
  for column 'executor_param'` (3.2: 7 times, 2.4: 14 times in 5 minutes). So a longer
  parameter is accepted and then lost silently: round 7's limit holds, now from data.
- Tests on 9a85404: Linux 2 runs, each clippy clean, 14 unit, 14 plugin (25.9 s), 2 real
  (133 s) passed. Windows, pretend admin only, while Linux ran: 1 of 3 runs failed in
  `a_window_shows_executors_jobs_runs_and_logs` at the 17 MiB log.
- That failure, not a fault of the plugin (evidence):
  - Its text, kept from a second run (my first command kept 3 lines only): "The log could
    not be read: http://127.0.0.1:…/xxl-job-admin: io: Peer disconnected". The pretend admin
    (the test's server) ended the connection before its 17 MiB answer was read; the plugin
    said so, as it should.
  - The pretend admin dropped each socket right after writing. Inference: on Windows that
    close can reset the connection while data is still under way.
  - Before the change: 3 of 12 full runs failed (alone: 0 of 10; under CPU load, 4 side by
    side: 0 of 4). After the test's server closes gracefully (flush, shut its writing, read
    to the end): 0 of 20 full runs failed (at 25 % a run, 0 of 20 has a chance of 0.3 %). The
    plugin's code did not change.
  - Common or one place: only this test expects the reason a 17 MiB answer is refused
    (queues' pretend server sends small answers; rss's 8 MiB test checks "could not be read"
    only).
  - The check hardened: `jobs-repeat.ps1` keeps each run's whole output in a file, and
    failures are found case-sensitively (twice this round `-match` took "0 failed" for
    "FAILED").
- After, on 10c4d56, Windows: fmt 0, clippy 0; 14 unit, 14 plugin, 2 real (134 s) passed.
- Review (static, rounds 6–7's changes): 112 words declared, 112 used; `PARAMETER_SHOWN`
  gone; the settings' and the added admins never share a name (`admins()` keeps the
  settings' one). No fault.

### Round 9: degenerate input and saved state (not clean; count at 0)

- What no test touched: a read cut at 2,000 rows, a broken `added.json`, no admin at all.
- **Fault (code)**: when a read stops at 2,000 jobs or runs, only the admin's details said so,
  and with one admin there is no admin row to open: the person saw 2,000 runs as if they were
  all (the README's "at most 2,000" sat in a settings comment only).
  - One place: the admin row's conditions in `job_rows`, and `admin_state` (shared with the
    admins view).
  - Structure or edge: edge (the cut was kept, not shown where it is seen).
  - Now the admin row shows when its read was cut, one admin too, not red, its state "read
    …; the first 2,000 jobs or runs only". New faults: an admin not cut, no error, alone:
    no admin row, as before (the window test's 6 rows unchanged).
- New test `a_cut_read_a_broken_saved_file_and_no_admins_say_so`: 2,001 runs, 2,000 listed,
  the admin row's state ends with the words above, no tone; `added.json` written as
  `{ not json`: put aside (one `added.json…` file, the original gone), the settings' admin
  read; no admins: jobs and runs list 0 rows, and `jobs_log` says "No admin is set up".
  Mutation: the row not shown when cut fails it (no admin row in 20 s). 1.3 s.
- README (the jobs view) and design (§7) say it.
- Tests on 7c618ec: Linux clippy clean; 14 unit, 15 plugin (26.5 s), 2 real (133 s) passed.
  Windows, pretend admin, 5 runs: 0 failed.

### Round 10: mechanisms (language), and the error path of saving (clean; count 1)

- The language: new `the_words_follow_unifyterm_s_language_and_the_setting_over_it` (UnifyTerm
  `zh-CN`: filters 全部/失败/正在执行/已停止, "1 个在线", "成功"; English UnifyTerm with
  `locale = "zh-CN"`: Chinese; Chinese UnifyTerm with `locale = "en"`: English). Mutation: the
  language ignored fails it.
- Saving: new `an_admin_that_cannot_be_saved_is_not_added` (`added.json` a folder: the add is
  refused naming `added.json`, the admins view lists 0, nothing read, 0 logins). Mutation:
  the undo after a failed save removed fails it.
- Review: `T`'s pages (`jobinfo?jobGroup=`, `joblog?jobGroup=&jobId=`) checked on both real
  admins before; the admin's address is trimmed the same in `page_of` and the client. No
  fault: the code was right; only tests were added.
- Tests on aca1071, Windows: fmt 0, clippy `-D warnings` 0; 14 unit, 17 plugin (30.8 s), 2
  real (134 s) passed.

### Round 11: the client's loops, and what the real admins send (not clean; count at 0)

- `log`'s loop ends: `from` grows by one line or more each request, and 1 MiB and the time
  limit bound it. A 512/513 trigger, logs and names were asked of both real admins.
- **Fault (code, safety)**: both real admins give a run's log HTML-escaped in `logDetailCat`
  (the parameter `a<b & "c" 'd'` logged by the executor reads `a&lt;b &amp; &quot;c&quot;
  &#39;d&#39;`, 3.2 run 42 and 2.4 run 43). The plugin showed that text as is (`&lt;` to the
  person), and `hide()` looked for the parameter as written: a parameter with `&`, `<`, `>`,
  `"` or `'` was given to agents unhidden in logs.
  - Root: the client's assumption that `logDetailCat` gives the log as written. The pretend
    admin sent it raw, so no test could see it.
  - Common or one place: other texts from the admin: `trigger_msg` and `handle_msg` go through
    `message_text`, which reads entities; the JSON fields are stored and given as written (a
    job's name saved as `made-up <b> & co` through each admin's own `jobinfo/update` reads
    back so, then the old name saved again). So the log alone.
  - Structure or edge: structure: fixed where the log enters (`xxl::log` reads each part's
    entities, `unescaped`, shared with `message_text`), so the details, `jobs_log` and the
    hiding all get the log as written. `&amp;` is read last: a log's own `&lt;` stays `&lt;`.
  - New faults: a log without entities is unchanged; the 1 MiB is counted on the text as
    written (an entity never spans parts: parts are whole lines).
- Tests: the pretend admin now escapes logs as both versions do; the report's parameter is
  `region=eu-test&key=<k1>`; run 103's log says `calling invoice service <made-up> & co`.
  Before the fix: the window test (shown escaped) and the agents test (the parameter not
  hidden) failed; after: 14 unit (with `unescaped("…&amp;lt;")` → `&lt;`), 17 plugin passed;
  fmt 0, clippy 0.
- The real test now runs the report once with `region=eu-test&key=<k1> "q"`: the window's
  details say it as written, and `jobs_log` of that run says `‹parameter›`, without `k1` or
  `&lt;`. With the old client (no `unescaped`) it fails on real 3.2 ("…with parameter:" not as
  written, real.rs:192).
- Tests on 8550723: Linux clippy clean; 14 unit, 17 plugin, 2 real (133.7 s) passed.
  Windows (with the new real test): fmt 0, clippy 0; 14 unit, 17 plugin (31.9 s), 2 real
  (134.6 s) passed.

### Round 12: what agents read after the text is cleaned (not clean; count at 0)

- **Fault (code, safety)**: `hide()` looked for a parameter as written, in text already
  cleaned by `plain_lines` (a tab or another control character becomes `�`, a line break
  of another kind `\n`). A parameter holding a tab, repeated in a log, did not match and
  reached agents.
  - Common or one place: every text agents read of a run goes through `for_agents` → `hide`
    (details and `jobs_log`); the parameter fields are left out of both details for agents
    (`main.rs:1000`, `:1075`). One place.
  - Structure or edge: edge (the cleaning and the matching not done on the same form).
    Now each parameter is looked for as written and as cleaned (the same `plain_lines`),
    whole and line by line; ties in length are sorted by text, so `dedup` removes repeats.
  - New faults: a parameter without such characters gives the same parts as before (its
    cleaned form is the same string, removed by `dedup`).
- Test: `parameters_are_hidden_whole_and_line_by_line` adds a log line with a tab, cleaned, and
  the parameter `key=made-up\tkey`: hidden. Mutation: the cleaned form left out fails it.
  14 unit, 17 plugin passed; clippy 0.
- Other texts agents read: the job details' last 5 runs show time, result and address only.
- Tests on 5ece460: Linux clippy clean; 14 unit, 17 plugin (27.4 s), 2 real (133.8 s)
  passed. Windows: fmt 0, clippy 0; 14 unit, 17 plugin (30.9 s), 2 real (134.7 s) passed.

### Round 13: the docs against the code after rounds 8–12 (not clean; count at 0)

- **Fault (docs)**: design §7 says it lists what was adapted, and missed three: logs come
  HTML-escaped and are read as written (round 11); both versions answer `success` to a
  parameter over 512 characters and write no run (round 8's data); a parameter is looked for
  as written and as cleaned (round 12). The README's text paragraph did not say logs are shown
  as written; the release notes said neither that nor that a cut read says so (round 9).
  All four added (`rg -i "escap|as written|cleaned"` over README, notes, design).
- `cargo xtask check --tag jobs-v0.1.0` passes (version 0.1.0, notes the file). The code did
  not change since 5ece460 (tested on both systems in round 12).

### Round 14: code correctness: panics, arithmetic, loops (clean; count 1)

- No `unwrap`/`expect` outside tests (one `expect("JSON")` in a `kept.rs` test). Slices:
  `message_text` cuts at positions `find` gave of ASCII `<`/`>`; `log` cuts at a char
  boundary and `LOG_MOST - log.len()` cannot go below 0 (it returns before `log` passes 1 MiB).
  `took_text` of a negative span says `0 ms`; times are chrono's range, so `done - at` cannot
  overflow. `ask()` tries twice then says "keeps asking to log in"; `R` makes a new client
  (`relogged` none again). `list` ends by page size, total, `keep` or 2,000.
- Tests on d93daad, Windows, 2 runs: fmt 0, clippy `-D warnings` 0; each 14 unit, 17 plugin
  (30.9 s, 31.1 s), 2 real (134.7 s, 134.8 s) passed.

### Round 15: repeatability across runs and systems (clean; count 2)

- Order: rows are sorted stably (`run_rows`: newest first; admins in their fixed order), so
  only the admin's own order of runs started in the same second could change the output. Both
  real databases have such ties (3 runs in one second each); the admin's query
  (`ORDER BY trigger_time DESC LIMIT …`) gives them in the same order (ids 9,8,7,6,5,4) for
  `LIMIT 0,500` and `LIMIT 5,500`, both versions (a backward scan of `I_trigger_time`). No
  fault.
- Tests on d93daad: Windows, pretend admin, 10 runs: 0 failed (plugin 10.6–10.8 s). Linux,
  2 runs: clippy clean; each 14 unit, 17 plugin (27.4 s, 27.1 s), 2 real (133.7 s, 133.9 s)
  passed. `three_runs_on_the_same_admin_give_the_same_rows` passed in every run (30 of 30
  across this round's and round 14's runs).

### Round 16: wrong input to the tools (clean; count 3)

- New `tools_given_wrong_input_say_what_is_needed`, two admins (`shop`, `depot`): `jobs_log`
  without `admin` says "There is more than one admin: name one"; an unknown admin "No admin
  named nowhere"; a run `"abc"` or `1.5` "Give the run's id"; `-1` "not among the runs read";
  `jobs_run` without a job "Give the job's id", job 99 names it; an unknown tool `no tool
  "nothing"`. A run's id as text (`"103"`) is read, on the admin named. Nothing triggered.
  The code was right in each: a test was added, no fault.
- Tests on 32fe9e2, Windows: fmt 0, clippy `-D warnings` 0; 14 unit, 18 plugin (30.9 s),
  2 real (135.1 s) passed. Linux on df92e00 (the same code and tests): clippy clean; 14 unit,
  18 plugin (27.1 s), 2 real (133.8 s) passed.

Three clean rounds in a row (14, 15, 16): jobs 0.1.0 is accepted. Before the release:
`cargo xtask check --tag jobs-v0.1.0` passed (round 13); the privacy scan runs on the
whole batch before the push.
## telegram 0.1.0

The plugin speaks Telegram's protocol through grammers 0.12 (design: `docs/design-telegram.md`).
The tests use a made-up account (`fake.rs`, on only with `UT_TELEGRAM_FAKE=1`); one test, ignored
by default, reaches Telegram's servers with a session that has no keys.

### Round 1: logic and invariants: the sign-in states and the send (faults; not counted)

Read `main.rs` (the actions by state), `real.rs` (send) and `fake.rs` (arrivals). Six faults in
the code:

1. `c` (code) while signed in called `sign_in` with no login token: it failed with "no code
   asked", which sent a new code and reconnected without the session, ending the signed-in
   state. Fix: `c` and `p` signed in are refused ("Signed in already"); `c` while the cloud
   password is asked says to press `p`.
2. `R` while the code or the password was awaited called `resume(true)`, which reconnected with
   the old (or no) session and lost the login token. Fix: `R` tries the session again only when
   it failed or ended; during a sign-in it says the state.
3. The account removed and added again in one run: `watching` stayed true, so the new
   connection's news were never watched. Fix: `watching` is reset before each connection
   (`resume`, `send_code`). The fake's watch thread now ends when a new connection begins (its
   number), and starts after the arrivals already there.
4. Every send error said "may or may not have been sent", also when Telegram refused it (an RPC
   error: nothing sent). Fix: `NotSent` for an RPC refusal ("Telegram did not take it, so it was
   not sent (FLOOD_WAIT_30)"); other errors (connection, time out) keep "may or may not".
5. `a` with a message id that is not a number said "no media". Fix: "No message x1 in the chat".
6. The proxy took `socks5h://`, which grammers does not speak (`tcp.rs` matches `"socks5"`
   only): the connection failed with an unclear error. Fix: `socks5://` only, as the README says.

Kind: 1, 2 and 3 are one fault in the structure: the actions did not look at the state. The fix
puts the state in one place (`act` matches the action with the state). 4–6 are missed edges.
New faults assessed: the chats actions (`r`, `a`, `m`, `p`) go through `act_on_chats`
unchanged; `R` signed in and with no account behave as before (tested).

Tests added: signed in, `c`/`p` refused and no new connection; `R` while the code is awaited
keeps the state, `p` then says no password is asked; refused vs lost send; a bad message id;
remove and add again in the same run, then one arrival told once.

Tests on the fixed code, Windows: fmt 0, workspace clippy `-D warnings` 0; telegram 7 unit,
10 plugin (11.5 s) passed. Real Telegram (ignored test, run by hand): connected, made a key and
was told "session ended" in 5.7 s.

### Round 2: code correctness: errors, resources, concurrency in `real.rs` (faults; not counted)

Read `real.rs` against grammers 0.12's source (`sender_pool.rs`, `updates_receiver.rs`). Calls
reconnect by themselves: a request to a data center with no live connection makes one
(`process_request` › `create_connection`). The `told` callback runs in a tokio task; it only
queues the arrival and wakes the plugin's thread (no `block_on` inside the runtime). Two faults
in the code:

1. The updates loop returned at its first error. After the network was away (a laptop asleep),
   grammers asks for the difference, the connection cannot be made, `next()` fails, and no news
   came for the rest of the run, with nothing said. grammers keeps the stream's place after an
   error, so `next()` may be called again. Fix: the loop ends only when the channel is closed
   (`Dropped`: the connection replaced or closed) or the session ended (RPC 401); other errors
   wait 2 s, doubling to 60 s, and ask again.
2. A download that failed or ran out of time left part of the file in the media folder; each `p`
   downloaded the same file again. Fix: a guard removes the file unless the download ended; a
   file there with the message's size is shown without a download.

Kind: both missed edges in `real.rs`, nowhere else (the fake's watch cannot fail; no other
plugin streams). New faults assessed: a 401 or a closed channel still ends the loop (as
before); the loop's waits do not hold any lock; a file of another size is downloaded again.

Tests: a unit test for the guard (removed when dropped, kept when the download ended). Windows:
clippy `-D warnings` 0; 8 unit, 10 plugin (12.2 s) passed; real Telegram 5.3 s passed. The
updates' retry against a real network loss is not tested here (no account in the tests); it is
checked in the real-account acceptance (the network turned off and on while signed in).

### Round 3: static consistency: what the docs say against the code and the protocol (faults; not counted)

Each claim of `telegram/README.md` checked against the code, and the agents' parts against
UnifyTerm v0.40.0's source (`crates/plugin/src/tools.rs`, `made.rs`, `confirm.rs`,
`docs/plan-plugins.md` 16.2). Three faults:

1. The design and the README said UnifyTerm asks the person before an agent's first read of
   the chats. It does not: `"agents": "read"` gives the view to every agent of `ut mcp`, and a
   made read tool returns before the call is opened for `person/confirm` (`tools.rs` line 125
   comes before `open_for`), so the plugin could not ask either. The person's private messages
   were open to any agent. Root: the design rested on a belief about the host that was not
   true. Fix (in the plugin, no protocol change): the view no longer says `agents: read`; the
   plugin's own read-only tools `telegram_chats` and `telegram_messages` ask the person
   (`person/confirm`, UnifyTerm 0.30) before an agent's first call in a run; yes holds for the
   run; no or "cannot ask" reads nothing (Telegram is not even reached). `telegram_draft` asks
   the same way. The README, the release notes, the root README and the design say so.
2. The tool was named `telegram_draft`; UnifyTerm lists a plugin's tool as
   `<plugin>_<name>`, so agents saw `telegram_telegram_draft`. Fix: `draft` (and `chats`,
   `messages`). Searched all plugins' `tools.rs` for a name with its plugin's prefix: only this
   one.
3. A file's own name was kept whole: a long name (Telegram allows long ones; a Chinese
   character is 3 bytes) passed the 255 bytes a name may have on macOS and Linux, and the
   download failed. Fix: at most 120 bytes, cut at a character's end, its extension kept.

Kind: 1 is a fault in the design (a false premise), fixed at its root; 2 and 3 are missed edges.
New faults assessed: a run for the window is unchanged (the tools exist only for `ut mcp`); the
host's list requests (`items/list`, `thread/get`) still answer in a run for agents; the ask
waits at most 2 minutes and the tools say `waitSeconds` 150 so the host waits for it.

Tests: `agents_read_only_after_the_person_says_yes_once_a_run` (the view has no `agents`; the
tools are `chats`, `messages`, `draft`; no: each call refused and asked again, Telegram not
called; cannot ask: refused) and `agents_given_yes_read_the_chats_and_a_chat_s_messages`
(rows with tags and the archived only in Archived, a limit with "3 more", a query, messages
with the quote and the photo line, a limit of 1, asked once in the run); the draft test now
goes through the ask. Unit test for long names. Windows: fmt 0, workspace clippy 0; telegram
8 unit, 11 plugin (11.6 s) passed.

### Round 4: mechanisms alive: a changed input changes the output (clean; count 1)

- `proxy` reaches the connection: the real test with `UT_TELEGRAM_PROXY=socks5://127.0.0.1:9`
  (nothing listens) gave "request error: Proxy server unreachable" in 5.3 s; without it the
  same test reaches Telegram (round 2). `mark_read_on_open` off: opening an unread chat marks
  nothing (`plugin.rs` asserts no `mark_read`); on: one `mark_read` (settings test).
- The tab's count had no test. New test `the_tab_s_count_is_the_unread_chats_neither_muted_nor_archived`:
  1 at the start (Ann's chat; the muted channel's 5 and the archived friend's 1 left out); 2
  after a message in the team's chat; 1 after `m` on Ann's chat; arrivals in the archived and
  the muted chat are not told. The plugin's code was right. For it the fake now keeps unread
  counts (an arrival adds one, marking read clears).
- Faults found, all in the tests' side (not counted, with the evidence):
  1. The arrivals test failed 1 run in 3 under the whole suite, never alone (3 of 3). The
     fake's calls log of a failing run (written for this) showed the arrivals of lines 2 and 3,
     not line 1: the fake read the arrivals file while the test was writing line 1, the half
     line did not parse, and was counted as read. The fake now reads only lines ending in a
     line break. 
  2. The fake counted arrivals from the start of the watch (round 1); grammers keeps updates
     from the connection on (`Connected.updates` holds them until watched), so the fake now
     counts from the connection, as grammers does.
  3. Hardened: the tests replace the fake's account file whole (written beside, then renamed),
     so the fake, which reads it at each call, never reads half of it.
  Why these are not the plugin's faults: the failing part is the fake (on only with
  `UT_TELEGRAM_FAKE=1`, used by the tests) and the tests' helper; the plugin's code did not
  change in this round; the calls log points at the half line. That grammers buffers updates
  from the connection is read from its source, not tested against Telegram.
- Tests after the fixes, Windows: fmt 0, workspace clippy 0; 17 runs of the whole telegram
  suite (12, then 5 more after hardening): 0 failed (8 unit, 12 plugin, 11.4–12.2 s each).

### Round 5: boundaries and broken kept state (faults; not counted)

Checked: an account file that does not parse or has `api_id` 0 loads as none (no account; `a`
adds again); fields are trimmed by the kit before `api_id` is read; an empty chat list and a
chat with no messages give empty lists (the tools' slice starts at 0). Two faults in the code:

1. `x` removed the account but left its drafts (`drafts/<chat>.txt`) and its downloaded files
   (`media/`) on disk: another account added later showed the old account's draft in a chat of
   the same id, and the old messages' files stayed for up to 7 days. Fix: `kept::forget`
   removes both on `x`; the drafts shown are forgotten too. The README says so.
2. A kept session that could not be read (not as the plugin wrote it) showed "the kept session:
   expected value at line 1 column 1", and `R` repeated it: nothing said what to do. Fix:
   `Refused::SessionUnreadable` (real: the JSON does not parse; fake: not its form), said as
   "The session kept cannot be read: x removes the account, a adds it again".

Kind: both missed edges. New faults assessed: `forget` runs after the account file is removed,
and its failure is written to stderr, not refused (the account is gone either way); the
window's draft poll finds the folder gone and lists nothing; a session that parses goes on as
before (the real test reaches Telegram).

Tests: the sign-in test now puts a draft and a downloaded file before `x` and finds both gone;
the session test adds a session secret "not a session" and reads the new state. Windows: fmt 0,
workspace clippy 0; 8 unit, 12 plugin (12.2 s) passed.

### Round 6: three systems and repeated runs (fault; not counted)

On 88b3549:

- Linux (WSL Ubuntu 26.04, a fresh clone): clippy 0; the tests twice, each 8 unit and 12 plugin
  passed (11.2 s each); the real test reached Telegram (5.5 s). The release's musl build
  (`--release --target x86_64-unknown-linux-musl`) built a static-pie program (9.9 MB unstripped).
- macOS (aarch64, the Mac's temporary clone; 12 GB free): clippy 0; the tests twice, each 8 unit
  and 12 plugin passed (12.1 s, 11.7 s). The real test failed: "Telegram did not answer within
  8s". The Mac reaches neither of Telegram's two addresses tried (`nc` to 149.154.167.51:443 and
  149.154.175.53:443: no answer); it uses a proxy at 127.0.0.1 (HTTP and SOCKS5 on one port).
  With `UT_TELEGRAM_PROXY=socks5://127.0.0.1:<that port>` the real test passed (8.05 s). So the
  failure was the network, not the code.
- `ut plugin check` (ut 0.39.0) on the Windows build, 3 runs: the same output each time (SHA-256
  equal once the `hello N ms` line is dropped); `preview` is left out under 0.39, as it should be
  (from 0.40).

The fault the Mac showed: where Telegram is blocked the account's state said only "Telegram did
not answer within 8s". Nothing said a SOCKS5 proxy was needed, and UnifyTerm's proxy there was
`http://…`, which the plugin leaves unused without a word. Fix: `client::Unreached` marks "not
reached" (a time out, or an error of grammers' connection, not an RPC refusal); with no proxy in
use, the state adds how to set one, and names the proxy left unused when it is not SOCKS5
(without its user and password). Kind: a missed edge. New faults assessed: Telegram's refusals
(RPC errors) stay as they were (tested: no hint); a SOCKS5 proxy in use gives no hint; the send's
"may or may not have been sent" is unchanged (a lost connection is still not `NotSent`).

Tests: `telegram_not_reached_says_to_set_a_socks5_proxy_unless_one_is_used` (no proxy: the
hint; an HTTP proxy with a user and password: named without them; a SOCKS5 proxy: no hint; a
refusal: no hint); the settings unit test checks the proxy left and its user removed. Windows:
fmt 0, workspace clippy 0; 8 unit, 13 plugin (12.3 s) passed; real Telegram 4.3 s passed.

### Round 7: concurrency and resources in `main.rs` (fault; not counted)

- Locks: no guard is held across a call to Telegram or a request to UnifyTerm; `set_state`
  drops the state's guard before telling. The kit answers requests one at a time on one thread
  (`rpc.rs` 377–406); the threads beside it are the start's `resume` (once), the arrivals reader,
  the drafts poll and the code sender after `a`. The arrivals reader and a request may read the
  chats at once: grammers' calls from two threads each `block_on` their own future (allowed on
  a multi-thread runtime).
- A race looked for: two connections made at once, the news watched on the replaced one. Not
  reachable now (requests are serial; `R` reconnects only when failed or signed out, after the
  start's `resume` ended). Hardened anyway: a `connecting` lock around making and watching a
  connection (`resume` tries it and leaves when another is connecting; `send_code` waits; a
  poisoned lock is taken over, as `guard` does).
- Drafts written by an agent's run are whole when the window reads them (`write_whole`: written
  beside, renamed); the file beside ends in `.new` and is not taken for a draft.
- Accepted, not changed: the drafts poll looks from the newest change it saw; a draft renamed in
  after the scan with an older time is not told by `view/changed` (the chats list shows its tag
  at the next read). Two agents' drafts in the same 2 s are needed for it.
- Fault: old downloads were removed only when the window started, so in a window open for more
  than a week the files stayed, though the README says 7 days. Fix: each preview removes the
  week-old files first. Kind: a missed edge. New faults assessed: the file being previewed is new
  or reused (its time is its download's, under a week); a folder that is missing is passed over.
- Tests: the preview test puts a file 8 days old in the media folder after the start (so the
  start's clearing cannot be what removes it) and finds it gone after `p`. Windows: fmt 0,
  workspace clippy 0; 5 runs of the suite before this fix (lock only) 0 failed; after it, 8 unit,
  13 plugin (11.4 s) passed.

### Round 8: each invariant at every entry (fault; not counted)

Invariants and the entries that reach them:

| Invariant | Entries checked | Result |
|---|---|---|
| Nothing sent without the person's Enter and confirm | `action/run` reply, answer (the host asks: `asks` in `ut plugin check`); a run for agents refuses `action/run`; the tools write a draft file only | held |
| Agents read nothing before the person's yes | the tools `chats`, `messages`, `draft`; and `items/list`, `thread/get`, `file/get` in a run for agents | **not held** at the last three |
| No account secret shown | the entry (phone masked), states, notes, stderr lines, tool answers | held; `Me.phone` was kept and never read |
| Others' names on one line | rows, the chat's title, authors, notes, the tools' lines, file names | held |
| Archived only in Archived; the count and notes leave out muted and archived | `Filter::holds`, `badge`, `arrivals` | held (tests of rounds 4) |
| At most 4,096 characters sent or drafted; at most 50 MB downloaded | `send`, `draft`, `download` (real and fake) | held |

Fault: in a run for agents, `items/list`, `thread/get` and `file/get` were answered without the
person's yes. UnifyTerm 0.40 sends them for agents only to a view that says `agents: read`, which
this one no longer does, so no agent reaches them today; but the invariant was not kept by the
plugin at those entries, and any other client of the plugin, or a later UnifyTerm, could. Taken
as a fault (when in doubt, the code's). Fix: before the yes, a run for agents refuses those three
("Agents read the chats through telegram_chats and telegram_messages, once the person says
yes"); after it, they are answered (the tools call the same code directly). Also removed
`Me.phone` (written, never read). Kind: a missed entry of an invariant. New faults assessed: the
window's run is unchanged (`for_tools` is false there); the tools do not go through `answer`, so
they are not refused.

Tests: a run for agents before a yes: the three refused, Telegram not asked; after a yes in the
same run, `items/list` gives the 5 chats. Windows: workspace clippy 0; 8 unit, 13 plugin
(12.4 s) passed.

### Round 9: static consistency after rounds 3–8 (faults; not counted)

- Words: 87 keys in `words.rs`, each looked for as `.key` in the other sources: one never read,
  `not_signed_in` (removed). Settings: `messages`, `chats`, `mark_read_on_open`, `proxy` each read
  (`Settings::read`); `locale` is read by the kit (`Hello::read`: the settings' over UnifyTerm's),
  as the README says.
- The README's claims checked again against the code changed since round 3 (the agents' tools,
  `x` removing drafts and downloads, the proxy hint, week-old downloads at each preview, the
  file name's 120 bytes): each matches.
- Fault in the docs: the release notes said neither that `x` removes the drafts and downloaded
  files nor that the state says how to set a proxy when Telegram is not reached. Added.
- `cargo xtask check --tag telegram-v0.1.0`: exit 0 (notes `telegram/docs/release-0.1.0.md`).
- Windows: fmt 0, clippy 0; 8 unit, 13 plugin (12.0 s) passed.

### Round 10: error paths of the agents' tools (faults; not counted)

Each argument of `telegram_chats`, `telegram_messages` and `telegram_draft` given wrong: none,
empty, the wrong type, out of range. `limit` 0 or 500 is held to 1–100; a `limit` that is not a
number gives the default 30; a chat id not among the chats says "No chat …"; an empty one asks
for it. Two faults in the code:

1. A filter not written exactly (`groups`, or `Bots`, which is none) was taken as Unread without
   a word (`Filter::named` falls back to the first filter, right for the window, wrong for an
   agent): the agent read the unread chats as if they were the groups. Fix: the tool matches the
   English names in any case, and a name it does not know is refused with the names it knows.
2. A chat id given as a JSON number (`-1001`, as agents often send) was read as no id. Fix: a
   number is taken as the id.

Kind: missed edges of the tools' input. New faults assessed: the window's filters are unchanged
(`Filter::named` is not touched); a text id goes as before.

Tests (in the yes test): `groups` gives the team's chat only; `Bots` is refused naming "Unread,
All, …"; `{"chat": -1001}` reads its messages. Windows: workspace clippy 0; 8 unit, 13 plugin
(12.3 s) passed.

### Round 11: three systems and repeated runs, on 9901a57 (clean; count 1)

- Linux (WSL, a fresh clone): clippy 0; 3 runs, each 8 unit and 13 plugin passed (11.2 s each);
  real Telegram 5.5 s passed.
- macOS (aarch64): clippy 0; 3 runs, each 8 unit and 13 plugin passed (16, 12, 12 s); real
  Telegram through the Mac's SOCKS5 proxy passed.
- Windows: 3 runs, each 8 unit and 13 plugin passed (11.4–11.7 s). `ut plugin check` 3 runs: one
  SHA-256 once the `hello N ms` line is dropped (the same as round 6: the manifest did not change
  since).
- New check (a test, no fault): the chats read twice by an agent's tool give the same words.

### Round 12: boundaries of what Telegram gives (faults; not counted; the count starts again)

Checked: a chat with no messages (empty thread, no subtitle, no `waiting`); a message with
neither words nor media (an empty line); a sticker with no emoji (`[sticker ]`, accepted: it is
what Telegram gives). Two faults in the code:

1. A chat or an author with no name (Telegram gives a deleted account no name) showed an empty
   title or author. Fix: "(no name)" / "（无名称）" for an empty title, a message's author, and
   so a note's title and the tools' lines.
2. A contact, a poll, a place or dice was said in English in every language (`[poll]` under
   zh-CN): `Media::Other` carried an English word. Fix: `OtherKind` (contact, poll, place, dice,
   unknown), said by the words of the person's language.

Kind: missed edges. New faults assessed: a named chat is said as before (`one_line`); the
Saved Messages chat keeps its own name; the files of a message are unchanged (`Other` has
none). Also removed the tests' unused `in_folder`.

Tests (the language test): a nameless chat whose last message is a poll by a nameless member:
English "(no name)", "[poll]", the author "(no name)"; Chinese "（无名称）", "[投票]". Windows:
workspace clippy 0; 8 unit, 13 plugin (11.6 s) passed.

### Round 13: mechanisms alive, by breaking each (clean; count 1)

Each mechanism broken in the source on af2fd94, the test that should see it run, the file put
back (`git checkout`; the tree clean after):

| Broken | Test | Result |
|---|---|---|
| the person's yes skipped (`allowed` always yes) | `agents_read_only_after_the_person_says_yes_once_a_run` | failed: caught |
| `x` keeps drafts and downloads | `signing_in_takes_the_code_…` | caught |
| the tab's count takes muted chats | `the_tab_s_count_is_…` | caught |
| no week-old clearing at a preview | `media_are_previewed_…` | caught |
| no proxy hint | `telegram_not_reached_says_…` | caught |
| lists answered to agents before a yes | `agents_given_yes_read_…` | caught |
| a refused send not told from a lost one | `replies_are_sent_as_written_…` | caught |
| "(no name)" dropped | `the_words_follow_unifyterm_s_language` | caught |
| the tool's filter matched in its case only | `agents_given_yes_read_…` | caught |
| notes told for muted chats | `a_new_message_is_told_once_…` | caught |

10 of 10 caught. No fault found.

### Round 14: code correctness of `real.rs` since round 2 (fault; not counted)

Read `git diff 3e7d2fe..HEAD -- telegram/src/real.rs` against grammers' `InvocationError`
(`errors.rs` 186–225). Fault: every error of grammers but an RPC refusal was taken as "Telegram
not reached", so a session storage error, a reply that does not parse, a bad data center or a
transport status (404: no key; 429: too many connections) got the proxy hint, which would send
the person after a proxy for nothing. Fix: only `Io` (a connection refused, reset, or a proxy not
there) and no answer in time are `Unreached`. Kind: an assumption too wide; one place
(`unreached`). New faults assessed: the send still tells a refusal (RPC) from the rest; the
updates loop's own matching is separate and unchanged.

Tests on 80dd6da:
- Windows: clippy 0; 8 unit, 13 plugin (11.6 s) passed; the real test through a SOCKS5 port where
  nothing listens: "request error: Proxy server unreachable", no hint (a proxy is in use).
- macOS: 2 runs, each 8 unit and 13 plugin passed (17, 12 s). The real test with no proxy (the
  Mac cannot reach Telegram itself): failed as expected, its state "Telegram did not answer within
  8s. Where Telegram is blocked, set a SOCKS5 proxy: proxy = "socks5://host:port" under
  [plugins.telegram.settings]" (the hint, through grammers, not the fake). Through the Mac's
  SOCKS5 proxy: passed.

### Round 15: three systems, repeated, on 80dd6da (clean; count 1)

- Linux (fresh clone at 8c1ad13, the same code): clippy 0; 3 runs, each 8 unit and 13 plugin
  passed (11.2 s each); real Telegram 6.3 s passed.
- macOS: clippy 0; 3 runs, each 8 unit and 13 plugin passed (13, 13, 12 s); real Telegram through
  the SOCKS5 proxy passed.
- Windows: 5 runs, 0 failed (13 plugin in 11.40–11.55 s).
- No fault found.

### Round 16: static consistency after rounds 12 and 14 (fault in the docs; not counted)

- Words: 93 keys, each read. `Refused`, `OtherKind` and `Media` variants each made (clippy would
  say otherwise). `cargo xtask check --tag telegram-v0.1.0`: exit 0. `plugins.json` has no
  telegram entry yet, as for updates, queues and jobs: the release's CI writes it on main
  (`release.yml` 127–150).
- Fault: the catalog's descriptions in `telegram/Cargo.toml` (what `ut plugin search` shows, in
  English and Chinese) said agents read and leave drafts, not that they do so only after the
  person's yes. Fixed in both. With it, "unread first" / "未读的在前" (read as an order; the chats
  keep Telegram's order, the Unread filter opens first) is now "the unread ones" / "opening on
  the unread ones" in the catalog, the README, the root README and `main.rs`.
- Windows: fmt 0, clippy 0; 8 unit, 13 plugin passed.

### Round 17: invariants, at every way in (clean; count 1)

Three invariants, each traced to where it is enforced and to a test:

| Invariant | Enforced | Test |
|---|---|---|
| No agent sends, marks read, or changes the account | `answer()` refuses `action/run` and `sources/*` in a tools run, before and after a yes (main.rs 1200); a tools run opens a chat without marking it read (715) | before a yes: `agents_given_yes_…`; after a yes: added to `agents_read_only_…` |
| Nothing of the chats reaches an agent before the person's yes | `tools::call` asks first for each of the 3 tools (tools.rs 69–71); `answer()` refuses lists, chats and files before a yes (main.rs 1204) | `agents_read_only_…`, `agents_given_yes_…` |
| The session is a UnifyTerm secret, never a file | the only writes are `set_secret` (main.rs 402), drafts (`write_whole`, kept.rs 102) and downloads | `signing_in_…` checks the secret and every file for the session and the password |

- A "no" is asked again at the next call (stated and tested); it is the design (the person may
  change their mind), not a fault.
- The added check breaks as it should: with the read-only refusal made to hold only before a yes,
  `agents_read_only_…` fails; put back, it passes.
- Windows: fmt 0, clippy 0; 8 unit, 13 plugin (11.7 s) passed. No fault found.

### Round 18: kept state and settings at their edges (fault in the code's comments; not counted)

- Settings: `messages` and `chats` are held to 1–100 and 1–1000 (`hello.number`, unit test
  `settings_are_bounded_and_only_a_socks5_proxy_is_taken` gives 500 and 0); a proxy with spaces is trimmed.
- Kept state, read in `kept.rs` (inference from the code, not run): a broken `account.json` is no
  account (unit test); a draft file that is not UTF-8, or only spaces, is no draft; a file in
  `drafts/` not named `<number>.txt` is passed over; `drafts` or `media` being a file makes the
  write or the download fail with its error said, nothing else.
- Fault: comments that say what the code does not. All 124 doc comments listed with the line they
  sit on (a script); one sat on the wrong item: "Where media are downloaded." on `forget` (it was
  `media_folder`'s, and `forget` went in between in round 5). And since round 12, `Chat.title`
  and `Msg.author` said empty only for Saved Messages / the person's own, not for a deleted
  account. Fixed all three. Kind: comments left behind by edits.
- Windows: fmt 0, clippy 0; 8 unit, 13 plugin (11.7 s) passed.

### Round 19: three systems, repeated, on 58140dc (clean; count 1)

- Linux (fresh clone): clippy 0; 3 runs, each 8 unit and 13 plugin passed (11.2 s each); real
  Telegram 4.5 s passed.
- macOS: clippy 0; 3 runs, each 8 unit and 13 plugin passed (16, 12, 12 s); real Telegram
  through the SOCKS5 proxy passed.
- Windows: 3 runs, 0 failed (11.65–11.73 s). `ut plugin check` 3 runs: one SHA-256 (the same as
  rounds 6 and 11: the manifest is unchanged; round 16 changed the catalog's words in
  `Cargo.toml`, which the check does not read).
- No fault found.

### Round 20: concurrency and single-use values (fault; not counted)

Read every lock in `main.rs` and `real.rs` (15 places) for what each holds across a call to
Telegram, and every value a call to grammers takes.

- Locks: `sign_in` holds `login` across its call (≤ the act time); only `connect` also takes
  `login`, and it runs under `connecting`, which a sign-in in progress cannot need (a code exists
  only after `send_code`). No two locks are taken in opposite orders. `resume` and `send_code`
  share `connecting` (round 7).
- Fault: grammers' `check_password` takes the password token by value. `password()` took it out
  first, so a try that timed out or lost its connection dropped it; the state still asked for the
  password, but every next try said "No cloud password is asked" and the person had to start over
  with a new code. (`sign_in` borrows its token, so a code can be tried again; only the password
  had this.) Kind: a missed edge of a single-use value. Fix: the question has three states, not
  asked / its token held / its token spent; a try after a spent token asks Telegram for a new one
  (`account.getPassword`, as grammers itself does, through the public `PasswordToken::new`).
  New faults assessed: a wrong password still keeps the token Telegram gave back; a new code
  (`request_code`) or a new connection resets the question; signing in ends it.
- Tests: a unit test of the three states (`a_password_token_spent_by_a_try_without_answer_…`);
  the sign-in test now loses one password try ("timed out", the state still asks for the
  password) and the next try signs in (the fake keeps the question, as Telegram does). The real
  `account.getPassword` path needs a real account with a cloud password: left to the sign-in by
  the person.
- Windows: fmt 0, clippy 0; 9 unit, 13 plugin (11.5 s) passed.

### Round 21: mechanisms alive, by breaking the newer code (clean; count 1)

Each broken in the source on 23d3df9, its test run, the file put back:

| Broken | Test | Result |
|---|---|---|
| a spent password token forgets the question (round 20's fault back) | unit `a_password_token_spent_…` | caught |
| the fake drops the question on a lost try (the same fault, where the plugin test sees it) | `signing_in_takes_…` | caught |
| a chat id given as a number taken as none | `agents_given_yes_…` | caught |
| "(no name)" said as nothing | `the_words_follow_…` | caught |
| a poll said in English under zh-CN | `the_words_follow_…` | caught |
| a reply over 4096 characters let through | `replies_are_sent_…` | caught |
| the tools' `limit` not held to 100 | none | NOT caught: a test gap |

- The fake mutation was first put after `called()`, which returns before it on a lost call, so it
  changed nothing (my mutation, not the test); put before, it is caught.
- The `limit` gap is in the tests (no test gave more than 100; the code holds it): a unit test
  `a_limit_is_held_to_1_to_100_…` added (0, 7, 500, -3, "12", 2.5, null); with the bound broken
  it fails. No fault in the code or the docs: the round counts.
- Windows: fmt 0, clippy 0; 10 unit, 13 plugin (11.5 s) passed.

### Round 22: three systems, repeated, on c12b479 (clean; count 2)

- Linux (fresh clone): clippy 0; 3 runs, each 10 unit and 13 plugin passed (11.2 s each); real
  Telegram 6.7 s passed.
- macOS: clippy 0; 3 runs, each 10 unit and 13 plugin passed (18, 12, 12 s); real Telegram
  through the SOCKS5 proxy passed.
- Windows: 3 runs, 0 failed (11.46–11.61 s); real Telegram 4.6 s passed. `ut plugin check` 3
  runs: one SHA-256, the same as rounds 6, 11 and 19.
- No fault found.

### Round 23: the docs' claims against the code after rounds 10–22 (fault in the docs; not counted)

Read the README, the release notes and the design doc line by line against the code: the tools'
words (`limit` 30, at most 100 and the `messages` setting: tools.rs 157, 197), a code entered
after a restart (`c` sends a new one: main.rs 482), what agents may do, the 8 s reads, the
filters, the media lines, the sign-in steps.

- Fault: the release notes said a new message is told for a chat "that is not muted", the code's
  comment on `watch` said the same, and the design doc said the tab's count is the unread chats
  "not muted"; the code also leaves out archived chats in both (`chat.muted || chat.archived`,
  and the count's filter). The README already said both. Fixed the three.
- `cargo xtask check --tag telegram-v0.1.0`: exit 0. Windows: fmt 0; 10 unit, 13 plugin passed.
- The design doc read whole after that (the same angle, the same round): two more claims the
  code does not keep, fixed: new messages told "in an unmuted chat" (archived ones are not told
  either); media downloaded "only on `p`" (opening or copying a file with `t` downloads it too).
  Its media line now names contacts, polls, places and dice (round 12). Lines over 100 characters
  rewrapped in the design and the README (0 left outside tables).

### Round 24: edges of what Telegram gives, run (clean; count 1)

A new test, `no_chats_many_chats_and_names_that_would_move_the_cursor`:
- An account with no chats: the state is the person's name, 0 chats read, All and Unread empty;
  an agent's `telegram_chats` gives the header line only.
- 150 chats, `limit` 500: the header, 100 chats, and "50 more: …".
- A chat named `Evil ESC[2J U+202E Name LF Next` and an author `Bo ESC]0;x BEL`: the agent reads
  `Evil�[2J�Name Next` and `Bo�]0;x�:`; no ESC or U+202E anywhere in what it is given.
- Its first run failed on my guess of the state's words ("Signed in", "0 chats"): the state of a
  signed-in account is the person's name and the count is a field of its own (main.rs 912, 916).
  The test's expectation was wrong, not the code: fixed in the test; the round counts.
- Message bodies keep their characters other than line breaks (`plain_breaks`), as feishu's
  do (its tools.rs 219: names through `one_line`; 224: bodies through `plain_breaks`):
  UnifyTerm draws a body, and an agent reads it as text. Not a fault.
- Windows: fmt 0, clippy 0; 10 unit, 14 plugin (11.5 s) passed.

### Round 25: does the fake keep the real client's contract (fault; not counted)

Each method of `Telegram` compared, `real.rs` against `fake.rs`: what state a failed call
leaves (the sign-in steps' tokens since round 20), which errors are typed (`Refused`, `NotSent`,
`Unreached`), and the words of each refusal. The states and the types match.

- Fault: the plugin's own refusals were worded in English inside the clients and shown as they
  were, in every language: the download refusals ("the file has 60000000 bytes; at most 52428800
  are downloaded", in raw bytes, "the message has no media", "no message N in the chat") and the
  time out "Telegram did not answer within 8s", which a person behind a blocked network reads
  before the hint in their own language (round 14's Mac run). Kind: a missed edge of a structure
  already there (sign-in refusals are typed and worded in `words.rs`). Fix: `Unreached` is
  `NoAnswer { seconds }` or `Failed(grammers' words)`; a new `NoDownload` (no such message,
  nothing to download, too big); `Plugin::said` words them, and `answer()` passes every method's
  error through it (lists, a chat, actions, files, the account), as do the account's state
  (`trouble`), the send's "may or may not" and the agents' tools. Telegram's and grammers' own
  words stay as they are (they cannot be translated).
- The same kind elsewhere, left for the person to decide (it changes plugins accepted in this
  batch and one released): jobs `xxl.rs` 388 "{} did not answer in time", github `show.rs` 598,
  kit `rpc.rs` 267 word refusals of their own in English below the words layer.
- New faults assessed: an error not of the plugin's own is passed on unchanged (`worded` keeps
  it, with its type, for the code above that tells refusals apart); the proxy hint still keys on
  `Unreached` (checked before the wording). The fake gained `unanswered` (calls with no answer
  in time).
- Tests: the preview test now reads "The file has 57.2 MB: at most 50.0 MB is downloaded",
  "nothing to preview", "No message 99 in the chat" (a file asked of a message not there); the
  language test reads "文件有 57.2 MB：最多下载 50.0 MB" and, with `me` unanswered, the state
  "Telegram 在 8 秒内没有回答" with the hint. Real Telegram on Windows: the session-ended state as
  before (5.7 s); a dead SOCKS5 port: grammers' "request error: Proxy server unreachable".
- Windows: fmt 0, clippy 0; 10 unit, 14 plugin (11.4 s) passed.
- In the same round: the state joined the trouble and the proxy hint with ". " in every language
  ("…没有回答. 如果…"). The join is now a word (`with_hint`: ". " / "。"); the language test reads
  "Telegram 在 8 秒内没有回答。如果所在网络封锁了 Telegram". Windows: 10 unit, 14 plugin passed.
- Still in round 25, the sites left: six places put an error into a status or the state with
  `{error:#}` directly (main.rs: the session's secret, keeping the session, the chats read after
  signing in, the account removed, the arrivals read twice), so a time out there was still said
  in English. All go through `said` now (0 `{error:#}` left outside `said` but the client that
  could not start). Test: signed in, the chats unanswered, the status line under zh-CN is
  "Telegram 在 8 秒内没有回答"; with the site after signing in put back, it fails. (Its first
  version read notices once for 2 s and missed it: my test, fixed to wait for it.)
- Windows: clippy 0; 10 unit, 14 plugin passed.

### Round 26: three systems, repeated, on 0e7e16b (fault; not counted)

- Linux (fresh clone): clippy 0; 3 runs, each 10 unit and 14 plugin passed (11.2 s each); real
  Telegram 4.5 s passed. Windows: 3 runs, 0 failed (11.50–11.78 s); `ut plugin check` 3 runs:
  one SHA-256, as before. macOS: clippy 0; 3 runs, each 10 unit and 14 plugin passed.
- Fault, found on macOS: the real test through the Mac's SOCKS5 proxy failed, "Telegram did not
  answer within 8s", with the proxy's port open. Run 6 more times: 4 passed (5.6–7.6 s), 2 failed
  at 8 s (8.9, 10.8 s). Cause: grammers makes the connection at the first call after `connect`,
  and that call (`me`, in `resume`) had the 8 s bound of a read, which assumes a connection
  made; through a proxy, making it (SOCKS5, TCP, and a key for a session without one) took
  about as long as the bound. A person behind a slow proxy would see the window start with "did
  not answer" one time in three. Kind: a wrong assumption, in one place (the other first call
  after a connect, `request_code`, has the act's bound). Fix: the first call has a bound of its
  own, 30 s (about 3 times the slowest seen), not the act's (minutes), so a blocked network
  still says how to set a proxy within half a minute. The README says it.
- After the fix (2378c11), macOS: 8 runs through the proxy, 8 passed (4.1–8.9 s; 3 of them over
  8 s); with no proxy, the state after 31 s: "Telegram did not answer within 30s. Where Telegram
  is blocked…". Windows: clippy 0; 10 unit, 14 plugin passed.
- What is inference: that a kept session's resume (it has its keys, so no new key) takes less
  than the test's no-key session; it still makes the connection through the proxy, so the same
  bound applies.

### Round 27: mechanisms alive for rounds 25–26, and the words (clean; count 1)

- Words: 96 keys, each read (a script, as in round 9).
- Broken one at a time on 44b910f, the file put back after:

| Broken | Test | Result |
|---|---|---|
| `answer()` passes errors on unworded | `media_are_previewed_…` | caught |
| the account's state unworded | `the_words_follow_…` | caught |
| "nothing to preview" said in English | `media_are_previewed_…` | caught |
| the zh join of trouble and hint made ". " | `the_words_follow_…` | caught |
| the agents' tools' errors unworded | none | NOT caught: a test gap |

- The gap is in the tests: in English the worded sentence and the error's own are the same, and
  no agents' run was in Chinese. Added: a zh-CN run for agents whose `messages` read gets no
  answer in time is told "Telegram 在 8 秒内没有回答" (the test helper `start_asking_in` takes
  the language). With the tools' wording broken, it fails. No fault in the code: the round
  counts.
- The connection's 30 s bound cannot be broken offline (the fake has no network); round 26's
  runs through the proxy are its check.
- Windows: fmt 0, clippy 0; 10 unit, 14 plugin (11.5 s) passed.

### Round 28: three systems, repeated, on 0dbe6d4 (clean; count 2)

- Linux (fresh clone): clippy 0; 3 runs, each 10 unit and 14 plugin passed (11.2 s each); real
  Telegram 6.5 s passed.
- macOS: clippy 0; 3 runs, each 10 unit and 14 plugin passed (14, 12, 12 s); real Telegram
  through the SOCKS5 proxy 3 runs, 3 passed (10.1, 7.3, 8.2 s: two over the old 8 s bound).
- Windows: 3 runs, 0 failed (11.41–11.51 s); real Telegram 6.0 s passed; `ut plugin check` 3
  runs: one SHA-256, as in rounds 6–26.
- No fault found.

### Round 29: the invariants after round 25's change to `answer()` (clean; count 3)

`answer()` now gathers each method's result and words it at the end. Read: the two refusals for
a run for agents still come first (main.rs 1234, 1238); an error not of the plugin's own leaves
`worded` as the same object, so `Refusal::from` still sees its type. Each enforcement point
broken on 9668864, the file put back after:

| Broken | Test | Result |
|---|---|---|
| `sources/*` let through in a run for agents | `agents_given_yes_…` | caught |
| `action/run` (send, mark read) let through | `agents_given_yes_…` | caught |
| a file given before a yes | `agents_given_yes_…` | caught |
| `telegram_draft` without asking the person | `agents_read_only_…` | caught |
| a run for agents marks a chat read on opening it | none | NOT caught: a test gap |
| the session also written to a file | `signing_in_…` | caught |

- The gap is in the tests: `mark_read_on_open` was never on in a run for agents. Added: with it
  on, an agent reading Ann's unread chat marks nothing read (0 `mark_read` calls); with the
  guard broken, it fails. No fault in the code: the round counts. (The test helper
  `start_asking_with` takes the settings.)
- Windows: fmt 0, clippy 0; 10 unit, 14 plugin (11.6 s) passed.
- Count: rounds 27, 28, 29 clean in a row: three. telegram 0.1.0 accepted (offline and against
  Telegram's servers without an account). The checks with the person's own account (sign in with
  a code on Windows and macOS, a reply to Saved Messages only, the network off and on, sign out)
  are left for the person.

## Before the release: the whole workspace (2026-12-11)

`cargo test --workspace` before merging found one failure, in xtask's rule
`unsafe_code_is_denied_and_allowed_in_one_place_only`: `allow(unsafe_code)` in
`jobs/tests/plugin.rs`, `jobs/tests/real.rs` and `telegram/tests/plugin.rs`, each to call
`std::env::set_var` (unsafe in Rust 2024). The acceptance rounds ran each plugin's own tests, not
xtask's: the rule was never run on them. Kind: the same in both plugins (a test needing a variable
in the plugin's environment); UnifyTerm's test client starts a plugin with arguments only.

- jobs: the made-up admin's password is now the package's description, read through
  `password_env = "CARGO_PKG_DESCRIPTION"` (cargo gives it to every test and to what the test
  starts), so no test sets a variable; the ignored real test reads the reader's password from
  `UT_JOBS_READER_PASSWORD`, set by whoever runs it (UT_JOBS_READER names only the user now).
- telegram: the made-up account is turned on by the argument `--made-up-account`, which the
  tests give and UnifyTerm never does, instead of the variable `UT_TELEGRAM_FAKE`. The real test
  (no argument) still reaches Telegram's servers ("The session ended…", 4.3 s): the made-up
  account stays off.
- After: fmt 0; workspace clippy 0; `cargo test --workspace`: 46 test binaries, 0 failed
  (xtask 13 passed); jobs 14 unit + 18 plugin, telegram 10 unit + 14 plugin passed; `ut plugin
  check` of both release builds clean.

## Before the tags: jobs' accent (2026-12-11)

Building the next plugin, `ut plugin check` said "accent unknown" for jobs 0.1.0: its manifest's
accent was `orange`, which UnifyTerm reads as no accent (it knows red, green, yellow, blue, magenta,
cyan). Kind: no check read the accent (`ut plugin check` prints it, and no round treated the line as
a failure). Fixed: jobs' accent is `yellow`; xtask's new rule
`every_manifest_s_accent_is_a_color_unifyterm_knows` reads each plugin's accent (it failed on jobs
before the fix: `[("jobs/src/main.rs", "orange")]`). After: xtask 14 passed, jobs 14 unit + 18 plugin
passed, `ut plugin check` of jobs' release build: "accent yellow". Commit ad69c90 on main.
