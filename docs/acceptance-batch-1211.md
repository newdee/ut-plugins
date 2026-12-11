# Acceptance: the 2026-12-11 batch

Plugins: elasticsearch 0.1.0, loki 0.1.0 (on the shared log window, `logwin`), checks 0.1.0,
syslog 0.1.0, nats 0.1.0, kafka, rabbitmq and rocketmq 0.1.0 (queues split, one product a plugin),
gsc 0.1.0, and queues 0.2.0 as its last release. Designs: `docs/design-logs.md`,
`docs/design-checks.md`, `docs/design-syslog.md` and each plugin's own. One release for all, after
every plugin has three clean rounds in a row.

Rules: each round reads the code from another angle and runs the tests; a fault in the code or
the docs restarts the count; a fault in a test's expectation, the test harness or the
environment does not, with the evidence written here. Machines: Windows 11 (this one), Linux
(WSL Ubuntu 26.04), the Mac (macOS, aarch64). Every name in tests and here is made up.

## syslog 0.1.0 (new)

### Before the rounds

- Windows: 11 unit and 9 plugin tests passed, among them this machine's own event logs (read
  only; 6.3 s in a debug build, under the 15 s bound); clippy clean.
- Linux (WSL): 9 unit, 8 plugin and the real test passed: `logger -p user.err` wrote a made-up
  line, the plugin's search and the agents' tool found it as an error.
- The Mac: 9 unit, 8 plugin and the real test passed, after one fix of the test: macOS's `logger`
  writes every priority as a `Default` record (measured: `err`, `crit` and `warning` all came out
  `Default`), which the plugin reads as info. The test expected an error: a wrong expectation,
  not the code.
- Fixed on the way: `systemctl` missing stopped the whole journal reader (it only gives a unit's
  state); clippy on Linux found the Windows-only parts unused there (allowed off Windows; the
  Windows build checks them whole).

### Round 1: claims against the code (not clean)

Read: `main.rs`, `journal.rs`, `words.rs`, the design. Found:

1. Code: a user unit (`_SYSTEMD_USER_UNIT`) and a command (`_COMM`) were listed as identifiers,
   so their log asked `journalctl -t <name>`, which matches nothing for them. Root: the source's
   kind did not keep the field it came from. Now one table, `FIELDS`, gives each field its kind and
   its order (system units, user units, identifiers, commands), and the log matches each kind by
   its own field (`-u`, `--user-unit`, `-t`, `_COMM=`). Test
   `each_kind_of_source_shows_its_own_lines` (fails on the old code: the kind was "identifier").
2. Code: a `system` setting not known (`made-up`) said "Cannot read Windows event logs". Now
   "Cannot read the system log: There is no made-up log on this machine; the setting system is
   windows, journal or macos". Test `a_system_not_known_is_said`.
3. Design: said the Windows reader queries many channels at once
   (`EvtQueryTolerateQueryErrors`); it reads one at a time. Said macOS shows subsystems under
   processes; it is flat. Said warnings make a row yellow; a note does, errors red. Said Quiet is
   "nothing"; it is no errors or warnings. Said "10,000 kept while following" and "at most 4 tools
   at once": neither exists. Said the Windows test checks a second read; it does not. All
   rewritten as the code is.

Tests after the fixes: Windows 11 unit, 11 plugin passed; clippy and fmt clean.

### Round 2: error paths, resources, time (not clean)

Read: `windows.rs`, `macos.rs`, `main.rs`'s reading and following threads. Found:

1. Code: the Windows read stopped at its 15 s bound without a word: every channel after the bound
   was listed with no errors, and the status line said nothing (macOS's reader marks the same
   case as cut; the journal's fails whole and says so). Now the read counts the channels it did
   not reach and the status line says "Out of time: N channels' errors not read". Test
   `a_read_out_of_time_says_so` (a bound already passed: every channel listed is counted; 30 s:
   no note).

Checked and kept, with numbers:

- Following all sources on Windows lists the channels every 2 s: 1,240 channels, 185 ms a time
  (debug and release alike: the time is the API's), about 9% of one core while that log is shown.
- Each record handle `EvtNext` gives is wrapped at once and closed when dropped, kept or not;
  publishers' handles are closed with their renderer, one a channel read.
- A closed log's thread ends within 100 ms while it waits (it checks every 100 ms), or when the
  read in progress ends (15 s at most), telling nothing more; `stop` ends them all and the
  reading thread (its channel's sender dropped).
- `log show` past its bound is stopped (`following.stop()`), and the read says cut.

Tests: Windows 12 unit, 11 plugin; Linux 9 unit, 10 plugin, real 1; clippy clean on both.

### Round 3: bounds and damaged input (not clean)

Found:

1. Code: over 500 sources, the journal kept the first 500 in rank order (units first), so a
   failing identifier could drop off the sources view while its errors were counted. A journal
   lists every unit it ever saw: WSL here lists 25, but each `systemd-run` adds a transient
   `run-u….service` that stays for months. Now, over the bound, the sources with errors or
   warnings are kept first, then the quiet, in rank order again. Unit test
   `over_the_most_sources_the_quiet_are_left_out` (510 quiet units and 1 failing identifier: the
   identifier is kept; under the bound nothing changes).
2. Code: a `range` setting not among the search's five (90) was titled "90 min" in Chinese too.
   Now a word, "{minutes} 分钟". Checked in `the_window_speaks_chinese_when_the_person_does`.

Checked and kept: an empty journal (no sources, counts 0, no errors, a log that tells nothing:
`an_empty_journal_and_a_damaged_record_show_nothing_wrong`); a record without its time left out
and the next read; `log show`'s text lines (not JSON) skipped; a message over 16 KiB cut at a
character; the tool's `minutes` and `most` clamped (0 to 1; over to 1,440 and 500; not numbers:
the defaults); an item id without its kind or a search number not kept: "It is gone: read again".

Tests: Windows 13 unit, 12 plugin; Linux 10 unit, 11 plugin, real 1; clippy clean on both.

### Round 4: each mechanism changes what is shown (not clean)

New test `read_again_finds_a_new_error_and_a_reopened_log_starts_after_its_last_line`: a record
written after the first read is found after `R` (the 60 s timer is later than the test's 20 s
wait, so only `R` can do it); a log reopened with `since` tells only the line after it (without
`since`, both lines come in one batch and the test fails). Already shown by earlier tests: each
setting (`system`, `journalctl`, `systemctl`, `log`, `agents_lines`, `range`) changes what the
plugin reads or says; the search's least level becomes `-p 3`; a source's kind its match.

Found:

1. Docs (code comments): `group.rs` said a short `0x1f` is set aside as an id; it needs 8 letters
   and digits, so it is `#x#f` (a number each side). Said dots, colons and dashes join numbers;
   commas do too. Rewritten, and the unit test holds both (`flags 0x1f, 1,024 items`). A
   leftover block from an earlier edit removed.

Tests: Windows 13 unit, 13 plugin; Linux 10 unit, 12 plugin, real 1; the Mac 10 unit, 12
plugin, real 1; clippy clean on all three.

### Round 5: the same input, the same output; invariants at every entry (clean, 1 of 3)

- New test `the_same_journal_is_shown_the_same_byte_for_byte`: two runs over one journal, every
  row of both tables as sent and every row's details, compared as text: equal (8 texts: 3 sources' and 3 groups' details, the
  2 tables).
  Maps are written sorted (serde_json without `preserve_order`, checked with `cargo tree`);
  group ids are a fixed-key hash, the same in every run of one build.
- Invariants, by search over `src`: nothing writes, clears or rotates a log (no `--rotate`,
  `--vacuum`, `--flush`, `EvtClearLog`, `EvtExportLog`); every reader caps a message
  (`capped_message`: journal, macOS, Windows) and the journal's and Windows' fields
  (`hit::capped`); macOS keeps 8 named fields only, small by construction.
- A run for agents reads nothing until asked: no call of `journalctl` in its first second (added
  to `agents_read_lines_when_the_person_says_yes`); acting there is refused.
- Lines are told oldest first on the first read and on each follow (`rev()` of newest-first).

No fault found. Tests: Windows 13 unit, 14 plugin; Linux 10 unit, 13 plugin, real 1; clippy
clean on both.

### Round 6: the XML reader, and the host's own check (clean, 2 of 3)

- `winxml.rs` read against the records' schema: a named `Data` kept by name, nameless ones and
  nested `UserData` values in order; entities (`&lt;`, `&amp;`, `&#10;`) and CDATA kept as text;
  times with 7 fraction digits read (`2026-12-10T22:40:21.7039205Z`); a record without a channel
  or a time is no line; the machine's name (`Computer`) not kept; no external entity is
  expanded (quick-xml has none). No fault.
- `ut plugin check -- target/release/unifyterm-syslog.exe` (UnifyTerm 0.39.0 here): hello 23 ms;
  3 views, 3 actions (`l`, `e`, `R`), tools `syslog_read` (made by UnifyTerm) and
  `syslog_lines` (read only); nothing left out.

Tests: Windows 13 unit, 14 plugin; the Mac 10 unit, 13 plugin, real 1; clippy clean on both.

### Round 7: what the person sees of this machine's real logs (not clean)

The sources view over this Windows machine's own event logs, row by row. Found:

1. Code: 216 channels were listed as "written in the last 24 hours", most of them empty: a
   channel's file is written each time its service starts, records or not
   (`Microsoft-AppV-Client/Admin`: 0 records, written at 09:39 today). `Get-WinEvent -ListLog *`
   agrees: 214 written in 24 hours, 49 with records. Now a channel with no records is not listed
   (the main four always are).
2. Code: a product with a single channel had a row of its own above it: 179 product rows for 216
   channels. Now a product is folded only with two channels or more here; one alone is a row with
   its whole name. Unit test `a_product_with_two_channels_or_more_is_folded`.

After: 52 channel rows and 1 product row (was 216 and 179). The real failures stand out:
`Microsoft-Windows-WMI-Activity/Operational` 451 errors, `Microsoft-Windows-Store/Operational`
117, `StateRepository` 50. Security says "Only an administrator may read it" (not an
administrator here); System's details give its records and size. These now hold in
`windows_own_event_logs_are_read`: every product row has two channels or more, Security is read
or says why not, System's details have records and a size in MB. Design updated.

Tests: Windows 14 unit, 14 plugin; clippy clean.

### Round 8: what the person sees of Linux's and macOS's real logs (not clean)

The real test now prints what it shows (`--nocapture`), and how long the first read took.

- Linux (WSL): 27 sources (25 units, then the identifiers `kernel` and the test's own), 54 error
  groups, read at once (0.4 s for the whole test).
- The Mac: 73 sources, about 500 error groups of the last hour; the read takes 4.4 to 4.6 s in a
  release build (5.5 s in a debug one), nearly all of it `log show`'s own: run alone it gives
  82,263 errors and faults of one hour in 4.3 s. The newest 20,000 are kept, and the status line
  says the rest was cut.

Found:

1. Code: a kernel's report on Linux holds blank lines at warning priority; each made an error
   group with no message (a blank row, 6 times). Now a trouble without words is neither counted
   nor grouped. Checked in `an_empty_journal_and_a_damaged_record_show_nothing_wrong` (fails on
   the old code: a second, blank row).
2. Code: macOS writes a task's id in angle brackets (`Task <60DED161-…>.1 failed`); `<` and `>`
   were not among an id's punctuation, so each task was a group of its own. Now they are: the
   Mac's groups of the hour went from 515 to 497. Unit test in `numbers_ids_and_times_are_set_aside`.
3. Test only: `logger` without `-t` tags the line with the login name; the real test now tags it
   `ut-syslog-test`.

Kept as they are: a kernel's register dump comes one record a line (`RAX: # RBX: # RCX: #`), each
grouped with its like across reports; joining a report's lines would need the journal to say
where a report ends, which it does not.

Tests: Windows 14 unit, 14 plugin; Linux 10 unit, 13 plugin, real 1; the Mac 10 unit, 13
plugin, real 1 (debug and release); clippy clean on all three.

### Round 9: what is published against the code (not clean)

Written: `syslog/README.md`, `syslog/docs/release-0.1.0.md`. Each claim read against the code:
the settings and their bounds (`range` 1 to 10,080, `refresh_seconds` 30 to 3,600,
`agents_lines`, `system`, the programs), the tool's bounds (1,440 minutes, 500 lines), the keys,
the UnifyTerm versions (the log's volume came in 0.26, the person's confirm in 0.30, the
filters' counts in 0.32: UnifyTerm's `docs/plan-plugins.md` §20). `cargo xtask check --tag
syslog-v0.1.0`: passes.

Found:

1. Docs: the catalog's words (`Cargo.toml`, English and Chinese) said "the last day's errors and
   warnings"; on macOS it is the last hour. Rewritten in both.
2. Docs (caught while writing): a first draft of the README said every bound is said when met;
   the 5,000 lines of a log are not. Written as it is.

Tests: Windows 14 unit, 14 plugin (no code changed since round 8).

### Round 10: the same tests again and again, and under load (clean, 1 of 3)

- The plugin tests 5 times in a row on Windows: 14 of 14 each time, 6.34 to 6.59 s.
- 3 copies of the plugin test program at once (one machine's cores shared): 14 of 14 in each,
  6.77 to 6.93 s.
- The tests' own timing read for races. One, in the test only: "a closed log is read no more"
  counted the pretend journalctl's calls just after `log/close`. A follow read that had passed
  its check a moment before could still be written down after that count. This was found by
  reading and never seen to fail. The test now waits 500 ms before it counts. A fault of the
  test, not of the code: the round counts. The other waits are bounds on something that must
  not happen (1 s with no read for agents; 2.5 s of no lines from an empty journal), and a slow
  machine only makes them pass more easily.

Tests: Windows 14 unit, 14 plugin (and the runs above); Linux 10 unit, 13 plugin, real 1;
clippy clean on both.

### Round 11: the plans of a log, in both languages (clean, 2 of 3)

Read again: how each item becomes what a log asks for (`plan_of`: none, a source, a product, an
error, a search), and how each reader follows from its newest line (journal `--since @s.µs`,
Windows' XPath to the millisecond, macOS `--start` to the second, each cut back to the newest
millisecond and its lines told there kept by id). The tables' filters and the search's choices
come back in the window's language and are matched against the same words.

New check in `the_window_speaks_chinese_when_the_person_does`: a search made with the Chinese
choices ("6 小时", "错误") and a text in another case ("DB-7") is titled
"made-up-api.service · DB-7 · 最近 6 小时" and tells the two errors and not the warning. It fails
if either choice is not understood (the warning comes in, or the title says 90 minutes).

No fault found. Tests: Windows 14 unit, 14 plugin; the Mac 10 unit, 13 plugin, real 1; clippy
clean on both.

### Round 12: the workspace around it (clean, 3 of 3)

syslog touched the workspace's `Cargo.toml` (a member, and the comment on where `unsafe` is
allowed) and xtask's test of it (a second place, `syslog/src/windows.rs`). On Windows:

- `cargo clippy --workspace --all-targets --locked -- -D warnings`: clean (75 s).
- `cargo test --workspace --locked --no-fail-fast`: 63 suites, 965 passed, 0 failed (459 s).
- `cargo fmt --all --check`: clean.

No fault found. **syslog 0.1.0: accepted** (rounds 10, 11, 12 clean in a row).

## kafka, rabbitmq, rocketmq 0.1.0 (new) and queues 0.2.0 (its last): the split

### Before the rounds

- What moved: queues' window, model, tools and engines became the library `ut-queuewin` (git
  moves: the history follows). Each engine is behind a cargo feature of its name; each plugin is
  a `main` that names its `Product` (name, title, icon, version, engines). queues 0.2.0 turns all
  three on and its status line says where it went.
- Each plugin carries only its own client, measured with `cargo tree -p <package> -e normal`:
  kafka has rdkafka and no ureq or rocketmq-client; rabbitmq has ureq only; rocketmq has
  rocketmq-client only; queues has all three.
- `cargo clippy -p <package> --all-targets -- -D warnings` for each of the four plugins and the
  library alone (five feature sets): clean, after two fixes on the way (`manifest_of` past 100
  lines: the actions split out; `vhost` unused without RabbitMQ: allowed there).
- A fact of the build, not the code: kafka alone builds OpenSSL from source, which needs Perl;
  this shell had none on PATH. Scoop's Perl (already installed) on PATH for these runs.
- `ut plugin check` (UnifyTerm 0.39) on each: hello 32 to 35 ms, nothing left out; fields as
  designed (kafka: no vhost; rabbitmq: no SASL; rocketmq: no TLS, no SASL, no vhost; queues: all,
  with the engine choice).
- Tests: queuewin 54 unit (7 real-server ones ignored without servers); rabbitmq 6 plugin (moved
  from queues, held to the RabbitMQ plugin), kafka 3, rocketmq 3, queues 1.

### Round 1: what each plugin says against what it is (not clean)

- Read: every word, every field, action and tool per product; the READMEs, release notes and
  design against the code; the `cargo xtask check --tag` of the four tags.
- **Fault (code)**: the RabbitMQ plugin called its queues "Topics": the main view's title, the
  groups' column, the numbers above the table, the connection's details, the status line
  ("3 topics") and the Messages details' "Topic". queues showed one word for three engines; a
  plugin of RabbitMQ alone shows queues only.
  - One spot or common: every place that names the topics view's rows (6 places), fixed together
    through `topics_word()` and `queues_only()`; Kafka's and RocketMQ's words do not change.
  - Structure or edge: an edge of the split (the words were chosen for three engines).
  - New faults: none seen; the view's id stays `topics` (the agents' read tool keeps its name).
    Tests: the RabbitMQ plugin's view, column and numbers say "Queues"; queues' and Kafka's
    tests are unchanged and pass.
- Words: 125 declared (counted in `words.rs`), each used at least once (searched in `lib.rs`,
  `tools.rs`, `words.rs`).
- Also checked: `ut plugin remove` takes the plugin's settings out too, so the READMEs and the
  queues notes now say to copy the connections first.

### Round 2: each plugin as built, against a real server (clean, 1 of 3)

- Why this angle: the engines' code did not change, but each plugin is now built with one
  feature. A library another engine pulled in before (such as a TLS provider) could be missing
  only at run time.
- Servers (WSL docker, host network, made-up names and passwords): Kafka 3.9.1 (KRaft) with
  `orders` (2 partitions, 3 messages); RabbitMQ 4 with management, vhost `shop`, `orders` with 3
  messages; RocketMQ 5.3.2, name server and `broker-a`, `orders` (2 queues, 3 messages).
- New tests, `tests/real.rs` in each plugin (skipped without `KAFKA_TEST_ADDRESS`,
  `RABBITMQ_TEST_ADDRESS`, `ROCKETMQ_TEST_ADDRESS`): the plugin lists `orders` and peeks.
  Windows, each binary alone: kafka "3 messages of orders" (0.43 s); rocketmq "3 messages of
  orders" (1.04 s); rabbitmq "3 messages next to be delivered from orders (put back, marked
  redelivered)", backlog 3 before and 3 after a new read (1.45 s).
- Clippy on the five feature sets: 0 errors. Tests: queuewin 54, rabbitmq 6, kafka 3 + 1,
  rocketmq 3 + 1, queues 1, rabbitmq real 1: all passed (30 s with the builds).

### Round 3: Linux, each package built alone, against the real servers (clean, 2 of 3)

- Why this angle: the release builds each package alone with `-p`; Windows' runs share one
  target folder, where another package's features could have filled a gap. A clean Linux clone
  (WSL, Ubuntu, commit 35aa02e) builds each package on its own.
- `cargo clippy -p <package> --all-targets --locked -- -D warnings` for kafka, rabbitmq,
  rocketmq, queues and ut-queuewin: exit 0 each.
- `cargo test -p <package> --locked` with the real servers set: rabbitmq 6 + 1 real ("3 messages
  next to be delivered from orders (put back, marked redelivered); backlog 3 before and after",
  1.46 s); rocketmq 3 + 1 real ("3 messages of orders", 0.26 s); queues 1; ut-queuewin 54 (7
  ignored); kafka 3 + 1 real ("3 messages of orders", 0.36 s). All 334 s.
- A fault of the check, not the code: the first run's output kept only its tail, which cut
  kafka's lines; kafka was run again alone from the same clone (the numbers above).

## nats 0.1.0 (new), the fourth engine of ut-queuewin

### Before the rounds

- Decided at building (docs/design-nats.md §2): nats is an engine of `ut-queuewin`, not a window
  of its own, by the batch's rule 1. A stream is a topic with no partitions (its backlog the
  largest pending of its consumers, else its messages); a consumer is a group with one offset
  on its stream, whose end is that offset plus its pending, so its lag is its pending.
- The shared window changed, so the split's count above stops at 2 of 3 for the code it covered:
  from here the rounds hold all five queue plugins and the library together.
  - `Group.facts` (a consumer's ack pending, redelivered, config) and `Target.creds` (a `.creds`
    file's path) are new; the other engines give none.
  - A plugin of one engine names its things in that engine's words through one place,
    `nouns()`: RabbitMQ queues; NATS streams, consumers, sequences, subjects. It replaced
    `queues_only()`.
  - Neither RabbitMQ nor NATS shows the Partitions column (topics) or the Partition column
    (messages) any more: they were zeros and blanks. The RabbitMQ plugin's test now holds this.
  - The peek tool offers `partition` only for engines with partitions.
- `cargo tree -p unifyterm-nats -e normal`: async-nats and no rdkafka, ureq or rocketmq-client;
  queues has no async-nats.
- Clippy `-D warnings` on the six packages: 0. On the way: `jetstream::new` starts a task and
  panicked outside the runtime (found by the first real test; now made inside it);
  `manifest_of` past 100 lines (the messages view split out); `terminal` past 100 lines (the
  NATS arguments split out); `left` unused with NATS alone (now built only with the others).
- Real servers (WSL docker, made-up secrets): nats 2.12 with JetStream, user `demo`; nats 2.11
  with a token; nats 2.12 without JetStream.
  - Engine test (makes `ut_test_orders`, 5 messages, a pull consumer that read none): backlog 5,
    lag 5, peek of 3 gives "order 5, 4, 3" with the subject as key, lag still 5 after; the stream
    deleted after. Both servers.
  - Failures said: wrong password "refused the user, password, token or creds (authorization
    violation)", without the password; no JetStream "JetStream is not on for this account";
    nothing listening "did not answer". Found on the way: the client said "authorization
    violation" three times (now each part once), and Windows says "connection refused" in its
    own language, so the wording now follows the client's kind of failure, not its text.
  - The plugin as built (`nats/tests/real.rs`): "3 messages of orders" on both servers.
- `ut plugin check`: fields name, address, user, password, tls, creds; views 流 and 消费者;
  no partition columns; hello 49 ms (614 ms the first run of a new file: the system's scan).
- `cargo xtask check --tag nats-v0.1.0`: passed.
- Tests: ut-queuewin 61 (9 real ignored), nats 3 + 1, kafka 3 + 1, rabbitmq 6 + 1, rocketmq
  3 + 1, queues 1: all passed. fmt clean.

### Round 1 (the five queue plugins and ut-queuewin): what is said against what is (not clean)

- Read: the words (137 declared, 125 before and 12 for NATS; each used at least once, searched in
  `lib.rs`, `tools.rs`, `words.rs`); `check()` for each engine; the settings read (`kcat`,
  `mqadmin`, `nats_cli`); design-nats, design-queues and the batch design against the code.
- **Fault (code)**: NATS's peek gave the newest message first; Kafka, RocketMQ and RabbitMQ give
  the oldest first (Kafka sorts by partition and offset; RocketMQ pulls each queue upward;
  RabbitMQ gives the next to be delivered first).
  - One spot or common: one spot, but its cause is common: `Client::peek` never said in which
    order. Its doc now says oldest first for every engine; NATS reverses what it gathered.
  - Structure or edge: a missing contract (the trait), fixed there; the engine follows it.
  - New faults: none seen. The real test now holds "order 3, 4, 5" with sequences 3, 4, 5; the
    other engines' code did not change.
- Docs: the batch design gained §5 (NATS an engine of `ut-queuewin`, not in queues 0.2.0) and the
  words line; design-queues names the fourth engine; design-nats says `paused` and the order.
- Clippy on the six packages: 0. Tests: ut-queuewin 61 (9 ignored) + the 2 NATS real ones on
  nats 2.12, nats 3 + 1, kafka 3 + 1, rabbitmq 6 + 1, rocketmq 3 + 1, queues 1: all passed.

### Round 2: change the server, see the read change (not clean)

- Why this angle: a field that is read but never moves would pass round 1. Each step changes a
  real server and checks the next read (nats 2.12, user `demo`; made-up secrets).
- New real tests (`QUEUES_TEST_NATS*`, renamed from `NATS_TEST_*` to the library's
  `QUEUES_TEST_<ENGINE>` like the other engines' tests):
  - Two of five messages fetched and acknowledged: the consumer's lag 5, then 3; the stream's
    backlog 3 and out/s counter 2. A stream at its 4-message limit: "100% full"; sealed: "sealed,
    100% full". A `KV_` stream: internal; `ut_test_work`: not. Everything made is deleted.
  - TLS (nats 2.12 on a self-signed certificate, a token): `insecure` connects and reads; `on`
    is refused.
  - A creds file that is not there: "the creds file made-up-missing.creds cannot be read",
    before any server is asked.
- **Fault (code)**: the first run of the NATS tests side by side failed one read with "stream not
  found": a stream deleted between the list and its consumers failed the whole read.
  - One spot or common: the same gap (an item deleted between listing it and reading its
    details) in each engine: NATS (seen); RocketMQ (topic configs, then each queue's offsets: one
    queue's error failed the whole read); Kafka already skips a partition whose marks fail;
    RabbitMQ reads queues in one call (no gap).
  - Structure or edge: an edge of the reads (a race). Fixed in both: an item the server says is
    gone (NATS error code 10059; RocketMQ's "topic not exist", 17) is left out, as if listed a
    moment later.
  - New faults: none seen. Unit test: code 10059 found down an error's chain, 10014 (consumer not
    found) not taken for it. The NATS tests side by side, 5 runs: 12 passed each.
  - RocketMQ's real test: its topics half (the changed path; `orders` with 4 queues, 200
    messages, built as its fixture documents) passes; its groups half needs a fixture never built
    here (a partly consumed `billing`, an online `audit`): a gap of the environment, not the code.
    The rocketmq plugin's real test passes ("3 messages of orders").
- **Fault (code)**: with several engines in one build (the library's tests; queues does not
  have NATS), rustls has two crypto providers and async-nats's TLS panicked choosing one. A
  panic in a plugin is a crash. Now the NATS engine names ring as the process's provider before
  it connects.
  - One spot or common: Kafka (OpenSSL) and RocketMQ (no TLS) do not use rustls; RabbitMQ's
    ureq hands its provider in. One spot.
- **Fault (code)**: an untrusted certificate was said as "did not answer" (the client carries
  rustls's error as an IO error). Now: "its TLS certificate is not trusted here (…); TLS insecure
  takes any certificate (a test server's own)".
- A note of the build: the linker's "PDB not found" for OpenSSL's objects (Kafka's vendored
  OpenSSL has no debug files) is a note of the toolchain, not a fault.
- Clippy on the six packages: 0. Tests: ut-queuewin 63 (11 real ignored) and its 5 NATS real
  ones (13 with the unit ones: all passed), nats 3 + 1, kafka 3 + 1, rabbitmq 6 + 1, rocketmq
  3 + 1, queues 1.

### Round 3: who a row is, and in what order (not clean)

- Why this angle: a row's id carries its history (the chart), its details and `T`; two things
  with one id, or rows that move between reads, show wrong numbers without an error.
- **Fault (code)**: a NATS consumer's name is unique only in its stream, but its row id was
  `g␟connection␟␟name`: two streams' consumers `billing` shared one row id, one chart and one
  details page.
  - One spot or common: groups only, NATS only. Kafka's and RocketMQ's group names are the
    cluster's; RabbitMQ's group is its queue, unique in its vhost, which is in the id; topics'
    names are unique in every engine.
  - Structure or edge: structure: the id assumed a group's name is unique past the vhost. A group
    now has a `scope` (NATS: its stream); `group_space()` puts the scope or the vhost in the id
    and the shown name: `orders/billing`, `audit/billing`. The consumer's own name stays last in
    the id, so `T` passes it to `nats consumer info` unchanged.
  - New faults: none seen; the other engines give no scope, so their ids and names are as
    before (the existing test of `eu/orders` passes). Tests: a unit test (distinct ids, the
    names, the id's parts); the plugin's real test with a second stream `audit` and its own
    `billing`: two rows, `g␟real␟audit␟billing` "audit/billing" (lag 1) and
    `g␟real␟orders␟billing` "orders/billing" (lag 3), on nats 2.12 and 2.11.
- **Fault (code)**: NATS lists streams in no set order (`orders` came before `audit`); Kafka sorts
  by name, RocketMQ reads a sorted map, RabbitMQ's API sorts. Rows could move between reads. NATS
  now sorts streams and each stream's consumers by name; the real test holds the order.
- Clippy on the six packages: 0. Tests: as round 2, all passed; the NATS real ones (13 with the
  unit ones) passed. fmt clean.

### Round 4: odd and outsized input (not clean)

- Why this angle: the earlier rounds used small, tidy streams. Real ones have deleted messages,
  big bodies, nothing in them, and past 2,000 of them.
- New real tests on nats 2.12 (memory streams, deleted after): `ut_test_gaps` (10 messages, 8
  and 9 deleted): a peek of 3 gives sequences 6, 7, 10; a peek of 20 gives the 8 there, no
  further than the first. A 100,000-byte body: 65,536 bytes kept, size 100,000. An empty stream
  and a purged one: no message; the purged one's backlog 0 and in/s counter 2.
- **Fault (code)**: past 2,000 streams, the read kept the first 2,000 the server listed, then
  sorted them. NATS lists in no set order, so which streams were shown could change from read to
  read. Now all are listed, sorted by name, then cut; a stream's consumers the same way.
  - One spot or common: the same cut in every engine. Kafka sorts topics and groups before it
    cuts; RocketMQ sorts the names first; RabbitMQ asks its API for `sort=name` and keeps groups
    in a sorted map. NATS only.
  - Structure or edge: an edge (the order of a step). Memory: every stream's info is held for
    one read (about a kilobyte each); the read's 30 s bound stays.
  - New faults: none seen. Test: 2,001 streams (made in 0.3 s), the read keeps 2,000 in 0.13 s,
    cut, and exactly the first 2,000 of the server's own name list.
- A fault of the test, not the code: the cut test first ran on the server the other tests use;
  while it held 2,001 streams, their streams fell past the cut and two of them failed. It now
  has a server of its own (nats 2.11, `QUEUES_TEST_NATS_MANY`). Then 3 runs of all 15 NATS tests
  side by side: 15 passed each.
- Clippy on the six packages: 0. Tests: ut-queuewin 63 (13 real ignored), nats 3 + 1, kafka
  3 + 1, rabbitmq 6 + 1, rocketmq 3 + 1, queues 1: all passed.

### Round 5: another system, each package built alone (clean, 1 of 3)

- Why this angle: a package built alone turns on only its own features (nats alone, queues
  without nats); Linux has other TLS and socket errors than Windows.
- WSL (Ubuntu), commit 923e583, `scratchpad/split-linux.sh`: clippy `-D warnings` and every
  test of each of the six packages, one package at a time, with the real servers named (Kafka
  3.9, RabbitMQ 4, RocketMQ 5.3, nats 2.12 and 2.11, a nats without JetStream, a nats with TLS).
- Clippy: 0 for all six. Tests: nats 3 + 1 real ("3 messages of orders; 2 consumers named
  billing"), kafka 3 + 1, rabbitmq 6 + 1 (backlog 3 before and after the peek), rocketmq 3 + 1
  (20 messages), queues 1, ut-queuewin 63; then its 15 NATS tests with the real servers side by
  side: 15 passed (cut: 2,000 of 2,001 read in 0.13 s). Linux's words: "Connection refused (os
  error 111)" read as did not answer; "CaUsedAsEndEntity" as not trusted. Took 159 s.
- Found: nothing.

### Round 6: resources and error paths (not clean)

- Why this angle: the clients each hold a runtime, threads and sockets; a read failing half way
  must give them all back, in a bounded time.
- Measured (Linux, `a_dropped_client_leaves_nothing_behind`): 30 NATS clients made, read and
  dropped: threads 2 before and 2 after, open files 8 before and 8 after.
- **Fault (code), by reading**: `Nats::connect` built its runtime, and when the connection then
  failed (a wrong password, no answer) the runtime was dropped as it was, not with the bounded
  shutdown `Drop for Nats` uses. A tokio runtime dropped as it is waits for its blocking work:
  the client looks up host names there, and a lookup may take the system tens of seconds, so a
  failed connect could take that long past its time. The same in `Rocketmq::connect` (its
  `RuntimeOwner` dropped without `shutdown_background` when starting or the first call failed).
  - One spot or common: every engine's runtime. Kafka's is a current-thread runtime with timers
    only (no lookups); telegram's lives as long as the plugin. NATS and RocketMQ only.
  - Structure or edge: structure (the shutdown was tied to the client, not to the runtime). Now
    a type that owns the runtime (`Owned`, in each engine) shuts it down, bounded, whenever it is
    let go, so every path gets it; the clients' own `Drop` keep only what is theirs (RocketMQ's
    goodbye to the name server).
  - New faults: none seen; behaviour when all goes well is unchanged (the same shutdown, from the
    owning type). Test `a_connection_that_fails_half_way_is_let_go_in_time` (192.0.2.1, 1 s):
    failed and let go in 1.0 s. A slow lookup itself cannot be made in a test; that it no longer
    waits is read from tokio's `shutdown_timeout` (inference).
- After the change: clippy 0 on the six packages; ut-queuewin 63 + 16 NATS real; RocketMQ real
  plugin test (20 messages) and the closed port (2 passed in 2.1 s); kafka, rabbitmq, nats,
  queues as before.

### Round 7: the same input, the same output (clean, 1 of 3)

- Why this angle: the window and agents compare one read with the next; a manifest or a read
  that changed by itself would show as a change that is not there.
- `ut plugin check` (UnifyTerm 0.39) of each of the five plugins, 3 times; the output less its
  timing line, hashed: nats 894948a5e201 ×3 (28 lines), kafka effd15e586c2 ×3, rabbitmq
  043dba9b4a1d ×3, rocketmq 58db4e94c83b ×3, queues eea8c5baf287 ×3.
- The 16 NATS tests against the real servers one at a time, and the nats plugin's real test, 3
  times; what they print (less timings and OS error numbers) hashed: f642d7894b2b ×3, 9 lines
  each; 16 + 1 passed each time.
- Found: nothing.

### Round 8: each setting reaches what is shown; the pages say what the code does (clean, 2 of 3)

- Why this angle: a setting read but never used, or a page that names other bounds, looks fine
  in every other test.
- The settings the window reads (`queuewin/src/lib.rs`): `connections`, `refresh_seconds` (10;
  5 to 600), `lag_warn` (1000), `peek_count` (20; 1 to 500), and `kcat` / `nats_cli` /
  `mqadmin` for `T`. The four READMEs and queues' name the same defaults and bounds (15 lines
  found, none other).
- Changed, against the real nats 2.12 (new `the_settings_change_what_is_shown`): `peek_count` 2:
  "2 messages of orders", 2 rows; `lag_warn` 0: `orders/billing` (3 unread) in Lagging; 1000:
  not. `nats_cli` named: `T` runs it (`t_opens_the_nats_cli_without_the_password`). The other
  engines' settings go through the same code (`Plugin::greeted`).
- Found: nothing (the new test is a test; nothing in the code changed).

### Round 9: macOS, each package built alone (clean, 3 of 3)

- Why this angle: the Mac (aarch64) builds the clients with its own toolchain and sockets;
  rounds 5 to 8 ran on Windows and Linux only.
- The Mac, commit 6c084ab cloned to a temporary folder: clippy
  `-D warnings` and every test, one package at a time: nats 3 (+2 real, skipped: no server
  reachable from there), kafka 3 + 1, rabbitmq 6 + 1, rocketmq 3 + 1, queues 1, ut-queuewin 64
  (with `a_connection_that_fails_half_way_is_let_go_in_time` on macOS's network); clippy 0 for
  all six. Took 414 s. The clone and logs were removed after, the pane closed.
- Found: nothing.

**The queue family (ut-queuewin, nats, kafka, rabbitmq, rocketmq, queues 0.2.0) is accepted:
rounds 7, 8 and 9 clean in a row.**

## gsc 0.1.0

Built on the design ([design-gsc.md](design-gsc.md)), with three decisions at building recorded
there: ring signs the token (jsonwebtoken 12 signs only with aws-lc-rs or `rsa`, which has
RUSTSEC-2023-0071); the chart has one axis (clicks this period and the period before's, laid on
the same days); the pretend Google is named by a test-only argument, as the tests cannot set an
environment variable without `unsafe`. The tests make the service account's RSA key at run time:
no key is kept in the repository.

### Round 1: the pages against the code; what each row says (not clean)

- Why this angle: the first look at new code: does each word, setting and page claim have code
  behind it, and does the window say what it means.
- Words: 98, each used outside `words.rs` (counted). Settings read: `period` (28; 1 to 480),
  `refresh_seconds` (3600; 600 to 86400): as the README says. `ut plugin check`: 5 views (keys
  as sources; sites, queries, pages with a chart; sitemaps), actions `R`, `T`, `i`, tools
  `gsc_read` and `gsc_query`; no key taken first (`ut_testkit::taken_in`). `cargo xtask check
  --tag gsc-v0.1.0`: passed.
- **Fault (code)**: narrowed by a filter or a search, every property still showed, with nothing
  under it (Rising showed the blog with no rising search). Now a property (and a key) with nothing
  kept under it is left out when narrowed; unfiltered, every property shows (the one that could
  not be read, yellow).
  - One spot or common: the three tree views of this plugin (queries, pages, sitemaps) and the
    keys' rows of all four; one pair of helpers (`push_property`, `push_under`) now. checks
    builds its groups from the kept rows already; the queue window's connection rows are its
    state and stay.
  - Structure or edge: an edge of each view's loop.
- **Fault (code)**: when Google's token address did not answer at all, the key was said to be
  "refused". Now an answer that refuses says "Google refused the key of …" with Google's words;
  no answer says "Google did not answer (…)". The same type (`Unanswered`) for every request.
  - One spot or common: the token, and the API's get and post: all three now.
- New faults: none seen. Tests added: filters leave out empty properties, unfiltered all show
  (`searches_and_pages_rise_fall_are_new_or_near_the_top`); `no_answer_from_google_is_not_a_refusal`
  (a closed port). Clippy 0; 13 unit and 7 plugin tests passed (2.4 s).

### Round 2: what each setting and state reaches (not clean)

- Why this angle: round 1 read the code; this one changes an input and checks the output moves.
- New test `the_period_the_token_s_life_and_an_edited_key_reach_google`:
  - `period` 7: the totals asked are exactly today-6..today and today-13..today-7 (Pacific Time);
    the chart has 7 points (28 before).
  - A token given for 301 s is asked again on the next read after 1.1 s (5 minutes' margin):
    tokens 1 then 2.
  - A key edited to one Google refuses is refused with Google's words ("Invalid JWT Signature");
    `keys.json` still names the secret kept before.
- **Fault (code)**: a read that failed emptied the window until the next good read (an hour by
  default). A refused token replaced the key's properties with nothing; one failed request (the
  pages, say) left that part empty. Now a failed read keeps what was read before: a key refused
  keeps its properties and its row says why; each part of a property that fails (totals, days,
  searches, pages, countries, devices, sitemaps) keeps its last rows, the property yellow, Google's
  words in its details.
  - One spot or common: the key's read and each of a property's 10 requests: all now. The queue
    window already keeps its last snapshot on failure (`queuewin/src/lib.rs` `read_one`, the
    `Err` arm only sets the state); gsc now does the same.
  - Structure or edge: structure: the read built a fresh value and dropped the last; now each part
    is new or the last one.
  - New faults: a part never read and failing stays empty (as before). Test:
    `a_failed_read_keeps_what_was_read_before` (the pretend Google fails page queries with 500,
    then refuses tokens).
- **Fault (docs)**: `design-gsc.md` said the sitemaps view shows pages "indexed", against its own
  API table and the code (Google no longer fills it). Fixed.
- Numbers in the README and design checked against the constants: 20 s, 1,000 rows, 50
  properties, 8 at once, period 28 (1 to 480), refresh 3,600 (600 to 86,400), 20 %, 8 to 20.
- Clippy 0; 13 unit and 9 plugin tests passed (2.4 s).

### Round 3: error paths, locks and threads (not clean)

- Why this angle: rounds 1 and 2 checked words and inputs; this one reads the code for what runs
  at the same time: the background read against the person's key changes.
- **Fault (code)**: the views list what was read, by key. A read running while a key was removed
  wrote the removed key back when it ended: its properties showed again until the next read (an
  hour by default), and the status line counted them. Now the read, when it stores what it read,
  keeps only the keys still kept, checked under the lock that removing takes after it drops the
  key (so either order of the two ends right).
  - Test `a_key_removed_while_it_is_read_stays_removed`: the pretend Google answers each query in
    150 ms; the key is removed after the read's first query. With the fix the last status is "No
    key yet" and the sites view is empty; with the fix taken out (checked once) the last status
    was "3 properties · 150 clicks (-33%) · 1 sitemap error": the test sees the fault.
  - One spot or common: gsc's read is the only writer of `reads`. The queue window keeps its last
    reads by connection too, but shows rows by the connections kept now (`facts` iterates
    `self.connections()`), so an entry left over is never shown: not this fault.
  - Structure or edge: an edge of the read's end.
- Smaller, same look: changing a key dropped the token just made for the new key too, so the next
  read asked Google for another. Now only the old key's tokens are dropped. (One request more; not
  a fault a person sees: noted, not counted.)
- Looked at and fine: the token cache (two reads at once may both ask Google for a token; both
  are good); `asked` (cleared at each read, at most 64); `inspected` (grows only by `i` presses);
  no lock held while Google is asked (`reading` only, which the person's own asks do not take).
- Clippy 0; 13 unit and 10 plugin tests passed (4.2 s).

### Round 4: limits and odd inputs (not clean)

- Why this angle: the earlier rounds used three properties and the default period; this one
  pushes each limit to its end.
- **Fault (code)**: `period` went up to 480 days, but Google keeps 16 months (at least 485 days):
  the period before then lay mostly past what Google keeps, so it read as nearly nothing and every
  search showed as rising or new. Now `period` is 1 to 240 (both periods in 480 days); an agent's
  single query (`gsc_query` `days`) still covers up to 480. Unit test: the longest period and the
  one before end exactly 480 days back; a period of 1 is today against yesterday.
  - One spot or common: the two users of the limit (the setting and the tool), now two named
    limits (`DAYS_MOST`, `PERIOD_MOST = DAYS_MOST / 2`).
- **Fault (code)**: a key with more than 50 properties was cut without a word: `KeyRead.cut` was
  set and never read (round 1's count of words missed it, as it was a field). Now `listed` keeps
  how many Google lists; the key's state and the status line say "50 of 53 properties (the first
  by address)". Test `a_key_with_more_than_50_properties_says_how_many_are_read` (the pretend
  Google lists 50 made-up properties more, in reverse order).
  - The test's first expectation was wrong, not the code: `sc-domain:` sorts after `https://`, so
    the shop's domain property is past the cut. The test now says so.
- **Fault (docs)**: the design said the period setting is "7, 28 or 90 days"; the code takes any
  number in its range. Fixed, with the 240 limit and why.
- Looked at and fine: `whole()` (agent numbers: 0 to 1, too big to the most, text parsed, words to
  the default; unit test); 0 properties ("0 properties", and the add note says to add the email);
  a property with no data (totals 0, no change shown).
- Clippy 0; 15 unit and 11 plugin tests passed (3.7 s).

### Round 5: every field read; every sentence in the person's language (not clean)

- Why this angle: round 1 counted words but not fields, and round 4 found a field set and never
  read. This round counts each field's reads (41 fields of `model.rs` and `google.rs`) and looks
  for the plugin's own sentences outside `words.rs`.
- **Fault (code)**: `Key.project` was read only by `Debug`. Removed.
- **Fault (code)**: `google.rs` wrote 11 of the plugin's own sentences in English only: the key's
  refusals ("this is not a service account's key … make a JSON key for a service account in Google
  Cloud's IAM"), "Google did not answer (…)", "Google said 500", and others. A Chinese window
  showed them in English. Now `Google` and `Key::read` take `&Words`; the 11 are in `words.rs`
  in both languages. Unit test: the Chinese refusal of an `authorized_user` key, word for word.
  - One spot or common: searched every plugin of this batch for its own sentences built outside
    its words (`bail!`, `anyhow!`, `context` with a sentence). Found, and fixed in the same way:
    syslog's "log show took too long: choose a shorter range" (macOS) and "the channels cannot be
    listed (error N)" (Windows), beside words the same backends already took as fields
    (`EventLogs { denied, unreadable, … }`). Now `MacLog.too_long` and `EventLogs.unlisted`.
    Not changed, by a rule now written in `design-batch-1211.md` (item 6): checks' probe results
    ("connected", "no such host", "TLS: …") sit beside the library's and the system's own error
    words in one text, as a network tool prints them; errors only a program sees (an unknown view,
    method or tool argument) stay English, in every plugin.
  - Structure or edge: structure: the modules that talk to Google had no words; now they do.
- Clippy 0 on gsc and syslog. gsc: 15 unit and 11 plugin tests passed; syslog: 28 passed
  (Windows). syslog on Linux and macOS: in the next rounds.

### Round 6: Linux, and the same output each time (clean, 1 of 3)

- Why this angle: rounds 1 to 5 ran on Windows only; syslog's change touches its Linux build (its
  words module is only partly used there). Also: is each output the same run after run.
- Review: gsc has no code for one system (`cfg`) and no file path but the plugin's folder; the
  pretend Google is bound to 127.0.0.1 and reached without the proxy on every system. syslog's
  `unlisted` word is Windows-only: its words module allows dead code off Windows, as before.
- Linux (WSL, commit bd52ce1, each package alone): fmt 0; clippy 0 for gsc and syslog; gsc 15
  unit and 11 plugin tests passed 3 runs of 3 (3.72 s, 3.46 s, 3.62 s); syslog 28 passed. 48 s.
- `ut plugin check` (Windows) output without its timing line, SHA-256, 3 runs: gsc
  89c4e24b6d3d ×3; syslog 87d8518dd9b1 ×3.
- `cargo test -p xtask`: 14 passed (one `unsafe` place per plugin allowed, catalog, zh words).
  `cargo xtask check --tag gsc-v0.1.0` and `--tag syslog-v0.1.0`: passed.
- Not the code: the first Linux run failed with "No space left on device": the WSL clone sat on
  `/tmp`, a 16 GB tmpfs, and its build filled it. The clone moved to the WSL disk (`~/utf-linux`);
  every result above is the run after the move, code unchanged (bd52ce1 both times).

### Round 7: macOS (clean, 2 of 3)

- Why this angle: syslog's macOS backend changed in round 5 (`MacLog.too_long`), and gsc's
  signing (ring) and its pretend Google had run on Windows and Linux only.
- Review: `MacLog` is made in one place (`system_of`), which now gives it `words.too_long`; its
  only use is the search that ran out of time with nothing found. gsc's Pacific Time comes from
  chrono-tz's own table, not the system's, so it is the same on every system.
- macOS (aarch64, commit 882c8bf, a fresh clone in a temporary folder): fmt 0; clippy output 0
  lines for gsc and syslog; gsc 15 unit and 11 plugin tests passed 3 runs of 3 (4.41 s, 4.17 s,
  4.10 s); syslog 28 passed. 58 s.
- The clone and its logs removed; the pane closed.

### Round 8: what could leak, and what agents may do (clean, 3 of 3)

- Why this angle: gsc holds a private key; the rounds before checked what it shows, not what it
  must never show.
- Review: no `println`, `eprintln` or `dbg!` in gsc; `Key`'s `Debug` shows the email only; the
  key is read from UnifyTerm's secrets each time a token is asked for and never kept in a file
  (`keys.json` keeps the secret's name: checked by the add test). The pretend Google checks the
  assertion's signature and its `iss`, `scope` (read only), `aud` and `exp`. A run for agents
  refuses actions and every `sources/*` (test `agents_read_and_query_and_change_nothing`).
- New test `nothing_the_plugin_says_holds_the_private_key`: one session, then 46,000 bytes of
  what the plugin said (4 views under all 14 filters, the details of up to 6 rows of each, the
  keys, the agents' tool, the notices, and the refusals of a key Google does not know and of one
  not JSON) hold none of the 52 lines of the 2 private keys, nor "PRIVATE KEY".
  - The test sees a leak: with the refusal changed to say the key's JSON (checked once, then put
    back), the run failed at the first add, showing the key. The key is made by the test at run
    time.
- Not the code (test only): two doc comments in `tests/plugin.rs` were in the wrong order.
  Swapped.
- Clippy 0; 15 unit and 12 plugin tests passed (3.7 s).

gsc 0.1.0: accepted (rounds 6, 7 and 8 clean in a row). The real Search Console is not checked:
only the person's own Google Cloud project and properties can do that (as aws 0.1.0).
syslog's change of round 5 ran on all three systems (rounds 5 to 7: 28 tests each), with
`ut plugin check` the same 3 runs of 3.

## elasticsearch 0.1.0 and loki 0.1.0 (new), on the shared log window `ut-logwin`

### Before the rounds

Built at ace14a3 (elasticsearch), 2f8e497 (loki) and 1873772 (logwin) on the design
(`design-logs.md`). These had no rounds until here: a note of mine once called them accepted, with
no record behind it; this section is their record. Real servers in WSL docker: Elasticsearch 8
and 9, OpenSearch 3, Loki 3 and 2.9 (made-up logs of three made-up services).

### Round 1: the pages against the code (not clean)

- Why this angle: the first look; README and release notes written now, every claim in them and
  in the design checked against the code.
- **Fault (code)**: two words declared and never used in logwin: `search_here_hint` and
  `read_at`. Removed. The same count over the engines' words: every one used (logwin reads
  their hints).
- **Fault (code)**: Loki's connection row put the number of labels under the column "Values".
  Now it counts the values shown (not internal), as the column says; a label's row its own.
  Test: the connection row shows 3 (env=lab, api, worker).
- **Fault (docs)**: `design-logs.md` said "each request 15 s" (the code: a background read 30 s,
  details 8 s, a search 30 s; no 15 anywhere); listed 4 of the 7 level fields and 4 of the 7
  source fields, and none of the message-start forms (`[WARN]`, `level=error`, `error:`); said a
  connection row searches `*` (Loki's cannot: a stream selector needs a label); said the live view
  keeps 10,000 lines (UnifyTerm keeps them, its `log_lines`; the plugin keeps none); did not
  say why Loki 3 and 2.9 differ (the `categorize-labels` header). All fixed.
  - One spot or common: the design's other numbers checked against the constants: ranges
    15 m to 7 days, most 500 (50 to 5,000), 20 searches, 2 s, 3 failures, 50 around, 2,000
    targets, 200 fields and listed values, 8 at once: as the code.
- README claims checked: tls `on` or `insecure`; a connection in the settings refused in the
  window ("It is in the settings: change it there"); the status line (connections, failed, the
  last search's hits); "500 of 12,345 hits, the newest"; `c` on Elasticsearch (the same index and
  source field), on Loki (the same stream, 7 days either side).
- Clippy 0 on ut-logwin, unifyterm-elasticsearch and unifyterm-loki; tests on Windows: logwin 4,
  elasticsearch 11 + 1 + 6, loki 9 + 1 + 9 passed (the real servers' tests skip here: they run in
  the Linux round). `cargo xtask check` for both tags: passed.

### Round 2: real servers on Linux; each setting reaches what it changes (clean, 1 of 3)

- Why this angle: round 1 read the pages; this one runs against the real servers and checks that
  each setting and field has a test that changes it and sees the result.
- Each setting or field, and the test that moves it: `tenant` (sent as `X-Scope-OrgID`, and the
  connection read before it is added: loki `a_tenant_is_sent_and_a_connection_is_read_before_it_is_added`);
  `time_field` (changed to `event.created`, the search sorts and ranges by it: elasticsearch
  plugin test at the edit); `agents_search` (no: refused and nothing searched; yes: 2 hits; no
  window to ask: refused; `"free"`: 2 hits and nobody asked: `agents_search_only_when_the_person_says_yes`);
  `tls` (`insecure` reaches `disable_verification`, by `Connection::insecure`; only `on` and
  `insecure` taken: connection unit test); a connection in the settings (refused in the window);
  `refresh_seconds` (the wait of the watch loop, and the age a run for agents reads again at).
- Linux (WSL, commit d4c06e9, each package alone): fmt 0; clippy 0 on ut-logwin,
  unifyterm-elasticsearch and unifyterm-loki; tests: logwin 4, elasticsearch 11 + 6 and its real
  test against Elasticsearch 8, Elasticsearch 9 and OpenSearch 3 (8.0 s), loki 9 + 9 and its real
  test against Loki 3 (2.8 s) and Loki 2.9 (2.8 s): all passed. 34 s.
- Not the code: the first run's real Elasticsearch test failed to connect: my script asked docker
  for the containers' addresses, but these test servers run on the host's network (ports 45301,
  45302, 45303), so it had none ("invalid IP"). The script now names the ports and checks each
  answers (200) before the tests; the rerun is the one above, the code unchanged.

### Round 3: threads, streams and error paths; the same output each time (clean, 2 of 3)

- Why this angle: rounds 1 and 2 read the pages and drove the settings; this one reads what runs
  at the same time (background reads, followed searches, kept searches) and repeats the runs.
- Review:
  - A followed search runs on its own thread with a flag; `log/close` clears the flag and drops
    the stream, the plugin's end clears every flag; the thread checks it each 100 ms and between
    searches (each at most 30 s). Three failures in a row end the log, saying why.
  - A connection removed while it is read: its late result is stored but never shown (`facts`
    lists the connections kept now), and the next read drops it (`known.retain`).
  - The searches file is written under the searches' lock; a failed write is the action's error.
  - Not changed, noted: a followed search asks for the newest `most` lines each 2 s; more new
    lines than that in 2 s leave a gap, as any tail with a limit does.
- Windows, the three packages' tests 3 runs in a row: 8 results of 8 passed each time (22 s,
  21 s, 21 s).
- `ut plugin check` without its timing line, SHA-256, 3 runs: elasticsearch 2bb5c511454e ×3;
  loki 903070ee7879 ×3.
- Not the code: my first count of failures matched "0 failed" (PowerShell's `Select-String`
  ignores case); the results themselves say passed.

### Round 4: odd fields and limits, against the real servers (not clean)

- Why this angle: the tests' pretend server answers as a `date` time field does; real indices
  may use other types. This round asks the real servers what the plugin reads in each case.
- **Fault (code)**: a hit's time is taken from its sort value. For a `date_nanos` time field,
  Elasticsearch and OpenSearch give that value in nanoseconds: checked on all three test servers
  with a made-up index (deleted after): `"sort":[1796983200123456789]`. The plugin read it as
  milliseconds: every hit's time some 57,000 years ahead, the log's order and the live view's
  "newer than" wrong. Now the sort asks `"numeric_type": "date"`: the same servers give
  `[1796983200123]`, and the millisecond range still finds the document (total 1).
  - One spot or common: one sort body (`search_body`) serves the search, `c` (around) and the
    live view: all three fixed by it. The time read from `_source` (when no sort value) parses
    RFC 3339 with nanoseconds already. Loki's times are nanoseconds by design and divided.
  - Structure or edge: an edge of the API (a field type) the design did not name.
  - New faults: none seen: `*` over every index (some without `@timestamp`) with the new sort:
    all shards successful on the three servers.
  - Test: the pretend server now answers as a `date_nanos` field does (nanoseconds unless the sort
    asks for a date). With the fix taken out (checked once), 2 tests failed
    (`a_search_is_a_log_with_its_levels_and_a_table_of_its_hits`,
    `a_followed_search_tells_each_new_hit_once_until_closed`); with it, all pass.
- Clippy 0; elasticsearch 11 + 1 + 6 passed (Windows).

### Round 5: the fix on Linux against the real servers; odd documents (clean, 1 of 3)

- Why this angle: round 4 changed the sort that every search sends; this round runs it against
  the three real servers on Linux, and asks what else an odd document could do.
- Review: a document without the time field cannot come back: the search, `c` (around) and the
  live view each filter a range on the time field. A range in milliseconds on a `date_nanos`
  field finds the document (round 4, the three servers). The sort value is now milliseconds for
  `date` and `date_nanos` alike.
- Linux (WSL, commit 3ed2986): fmt 0; clippy 0 on the three; tests: logwin 4, elasticsearch 11 +
  1 + 6 and its real test (Elasticsearch 8, 9, OpenSearch 3: 7.9 s), loki 9 + 1 + 9 and its real
  test (Loki 3: 2.8 s; Loki 2.9: 2.8 s): all passed. 35 s.

### Round 6: macOS (clean, 2 of 3)

- Why this angle: rounds 4 and 5 ran Windows and Linux; this one runs the third system, three
  times in a row, with a shell that names a proxy (`all_proxy`), as a person's may.
- macOS (aarch64, a clone in a temporary folder, commit faef063; the log plugins' code as at
  36877fd): clippy 0 lines on ut-logwin, unifyterm-elasticsearch and unifyterm-loki; their tests
  three runs in a row with checks': 11 results of 11 passed each time. The real-server tests
  skip there (the test servers run in WSL).

### Round 7: damaged and edge inputs (not clean)

- Why this angle: rounds 5 and 6 ran the systems; this one feeds what a person or a disk could
  leave: a damaged file, a file edited by hand, values at the ends.
- A file that is not JSON (searches, connections): kit's `state::load` moves it aside and starts
  without it (kit's own tests). Kept connections are normalized and checked when read.
- **Fault (code)**: a kept search is taken as written. `r` and the live view run the newest one
  again, and `e` opens filled with it: a hand-edited `"most": 1000000` would be sent as the
  search's size (Elasticsearch refuses past its result window, Loki past its 5,000 default).
  - One spot or common: the files the four plugins of this section keep, read: connections
    (normalized), searches (not); checks' kept checks are normalized (`every`, `timeout`), its
    history is trimmed at the next run of each check and read only for the last 24 hours.
    Edge: a check at reading left out.
  - Fixed: `Searches::bounded` puts each kept search's most within 50 and 5,000 when the file is
    read. Unit test `a_kept_search_s_most_is_bounded_when_read` (0, 1,000,000, 700 give 50,
    5,000, 700).
- Also checked, no fault: `minutes` saturates (`minutes_millis`), so a huge one is the whole
  past, no overflow; a record's id holds the time and a counter, so ids made after a restart do
  not meet kept ones.
- Windows: clippy 0 on the three; all their tests passed.

### Round 8: the three systems at the fix (clean, 1 of 3)

- Why this angle: round 7 changed what is read from the searches file; this one runs every
  test on the three systems at that commit, three times on two of them.
- Windows (0bc59b9): the four packages' tests, three runs: 11 results of 11 passed each time
  (33 s, 24 s, 24 s).
- Linux (WSL, 0bc59b9): fmt 0; clippy 0 on the three; logwin 10 + 4, elasticsearch 11 + 1 + 6
  and real (Elasticsearch 8, 9, OpenSearch 3: 7.9 s), loki 9 + 1 and real (Loki 3: 2.8 s;
  Loki 2.9: 2.8 s): all passed. 35 s.
- macOS (0bc59b9): three runs, 11 of 11 each; clippy 0 lines on the three.

### Round 9: same input, same output; the pages and the code agree (clean, 2 of 3)

- Why this angle: round 8 ran the systems; this one asks whether the output repeats, and whether
  each word and field is used, after rounds 4 to 7 changed the code.
- `ut plugin check` without its timing line, SHA-256, 3 runs (1516062): elasticsearch
  2bb5c511454e ×3, loki 903070ee7879 ×3: the same as round 3 (the fixes since change no
  manifest).
- Words: 110 in logwin's table, each used by logwin, elasticsearch or loki. Fields: 65 in the
  three, each read.
- The code is as tested in round 8: no `.rs` file changed between 0bc59b9 and 1516062.

### Round 10: error paths and bounds (not clean)

- Why this angle: rounds 8 and 9 ran the systems and compared output; this one reads what
  happens when an answer is too big, slow, or refused.
- **Fault (docs and words)**: an answer over 64 MiB is refused (logwin's `ANSWER_MOST`): a search
  of 5,000 hits of 13 KB each meets it. The design's bounds and the READMEs did not name it, and
  the message said only "over 64 MiB", not what to do. Now the design and both READMEs name it,
  and the message says to ask for fewer hits ("搜索时把最多条数调小"). The words test checks the
  two languages' placeholders.
- Checked, no fault: each request has its time (`timeout_global`), ureq bounds its own name
  lookup (a thread and `recv_timeout` in ureq 3.6), an error status's body is cut to 300
  characters, a refused search says the server's reason.
- Windows: logwin's tests passed.

### Round 11: the three systems at the latest (clean, 1 of 3)

- Why this angle: round 10 changed a word and the pages; this one runs every test on the three
  systems at that commit.
- Windows (e239e6c): the four packages' tests three runs, 11 of 11 each (29 s, 25 s, 25 s);
  clippy 0 lines.
- Linux (WSL, e239e6c): fmt 0; clippy 0 on the three; logwin 10 + 4, elasticsearch 11 + 1 + 6
  and real (Elasticsearch 8, 9, OpenSearch 3: 7.8 s), loki 9 + 1 and real (Loki 3 2.8 s, Loki
  2.9 2.8 s): all passed. 35 s.
- macOS (e239e6c): three runs, 11 of 11 each; clippy 0 lines on the three.

### Round 12: same input, same output; the pages and the code agree (clean, 2 of 3)

- Why this angle: round 11 ran the systems; this one compares output and reads the pages
  against the code after round 10's word and page changes.
- `ut plugin check` without its timing line, SHA-256, 3 runs (c41458a): elasticsearch
  2bb5c511454e ×3, loki 903070ee7879 ×3 (as rounds 3 and 9).
- Words: 110, each used (the changed `too_big` in both languages). Fields: 65, each read.
- The pages: the 64 MiB bound in the design and both READMEs as `ANSWER_MOST` and the words say.
- No file of logwin, elasticsearch or loki changed between e239e6c (round 11's runs) and
  c41458a.

### Round 13: threads and shared state (clean, 3 of 3)

- Why this angle: round 11 ran the systems, round 12 compared output and pages; this one reads
  what runs at once and what each shared value holds after it.
- In the window one thread reads the connections (the loop); `R` and a changed connection only
  wake it, so two reads of one connection never run at once there. A changed connection is
  forgotten before the next read: a read of its old settings that ends late finds no entry and
  is dropped. A removed one: its late result is never shown and the next read drops it. In a
  run for agents, two requests may read at once: both read the same settings, either result is
  right.
- The kept searches: changed and written under one lock; ids hold the time; read bounded
  (round 7). Followed searches: each its own flag, cleared by `log/close` and the plugin's end.
- Windows (70a82fa): 8 results of 8 passed (26 s). Linux (WSL, 70a82fa): fmt 0, clippy 0 on the
  three, all tests and the real ones (Elasticsearch 8, 9, OpenSearch 3; Loki 3 and 2.9) passed;
  33 s.
- **elasticsearch 0.1.0 and loki 0.1.0 (with ut-logwin) accepted**: rounds 11, 12 and 13 clean
  in a row, each from another angle.

## checks 0.1.0 (new)

### Before the rounds

Built at 3b78794 on the design (`design-checks.md`). Like the log plugins it had no rounds until
here; this section is its record.

### Round 1: the pages against the code (not clean)

- Why this angle: the first look; README and release notes written now, each claim in them and
  in the design checked against the code.
- **Fault (docs)**: the design and the new README said the status line shows "up, down,
  expiring"; the code writes how many checks, how many down, how many expiring, and each check of
  the settings that cannot be used. Fixed in both.
- **Fault (docs)**: the design said `R` checks all in the checks view; the manifest puts it in the
  list, checks and certificates views, and gives the domains view its own `R` (read the domains).
  Fixed in both.
- Checked and as the code: the fields and their bounds (`every` 60, 10 to 3600; `timeout` 10, 1
  to 60; `expect` `200-399`; `tls` 443 unless written); the settings `checks`, `slow_ms` (1 to
  60,000), `ca_file`, `rdap_bootstrap`, `whois_server`; a check added runs once and is added even
  when down; down told after 2 in a row (`history.rs`); 30, 7 and 1 days told once each; the
  tab's count is the checks down; 200 checks, 8 at once, 5 redirects, 1 MiB, 64 KiB, 10 s; a
  domain read once a day, again after an hour on failure, the bootstrap once a week. Words: 109,
  each used. Fields: 59, each read (and 65 of the log plugins, each read).
- Tests (Windows): clippy 0; 14 unit and 6 plugin tests passed (3.0 s); the real test against
  the internet (`CHECKS_TEST_REAL=1`: a site's certificate, a domain by RDAP, a `.cn` domain by
  WHOIS) passed in 4.6 s. `cargo xtask check --tag checks-v0.1.0`: passed.

### Round 2: each field and setting changes the outcome; Linux (clean, 1 of 3)

- Why this angle: round 1 read the pages; this one asks, for each field and setting, whether a
  test changes it and sees the outcome move.
- Driven before: `contains`, `group`, `every`, `header` (the made-up token reaches the server),
  `insecure`, `slow_ms`, `ca_file`, `rdap_bootstrap`, `whois_server`. Not driven: `method`,
  `expect`, `timeout`. A new test, `method_expect_and_timeout_change_the_outcome`: HEAD is sent as
  HEAD (and no GET); `expect = "404"` makes a 404 up and the default makes it down ("status 404
  is not 200-399"); a 1 s timeout against a 1.5 s answer is down, 10 s is slow (`slow_ms` 100).
  Two mutants, each checked once and undone: HEAD ignored (the test failed at the methods),
  `expect` ignored (failed: "404 expected").
- Not the code: on Linux, `certificates_are_read_and_judged_with_their_chain` failed once:
  the two certificate notices came in the right words, in the other order ("…:41793 has ended"
  before "…:43227 ends in 19 days"). The test sorted what it got but compared it with a fixed
  order, and sorting these lines compares their ports, which the system picks. Now both sides are
  sorted. The same shape (sorted lines with a port, against a fixed list) searched in every
  plugin's tests: no other.
- Windows: clippy 0; 14 + 7 + 1 passed. Linux (WSL, commit 3ed2986): fmt 0, clippy 0, 14 unit,
  7 plugin, and the real test against the internet (5.1 s): all passed. 8 s.

### Round 3: macOS (not clean)

- Why this angle: the third system, a shell with `all_proxy` set (as a person's may be).
- **Fault (code)**: every HTTP check of 127.0.0.1 was down on macOS: ureq's default takes a proxy
  from the environment (`ALL_PROXY`, `HTTPS_PROXY`, `HTTP_PROXY`); for this machine and private
  addresses the check skipped setting UnifyTerm's proxy but did not say "none", so the
  environment's proxy carried 127.0.0.1 to the proxy's own machine. The domains' agent did the
  same for a bootstrap on this machine. The design says these never go through a proxy; kit's
  `address.rs` states the rule for every plugin.
  - One spot or common: every ureq agent in the repo read (nine): kit, discovery, logwin, jobs,
    queuewin's RabbitMQ, mcp and gsc say `proxy(None)` for this machine on each request; only
    checks (two agents) did not. Edge: a branch left out, the rule itself sound.
  - Fixed: both agents now say `proxy(None)` for this machine and private addresses; elsewhere
    as before (UnifyTerm's proxy when given, else ureq's default).
  - Test: `this_machine_is_reached_without_the_environment_s_proxy` starts the plugin with
    `ALL_PROXY` naming a port that refuses (through `/usr/bin/env`, or `cmd /c set …&&` on
    Windows): a check of 127.0.0.1 is up and the domain is read through the bootstrap on
    127.0.0.1. Each fix taken out once: the test failed (down; then the domain never read).
- **Fault (code)**: on macOS, a HEAD check of 127.0.0.1 was "slow" (over `slow_ms` 100) in three
  runs of three. A check's time began before the plugin made its roots ready (the system's store,
  read from the keychain the first time; then copied for each check), so the time held the
  plugin's own setup. The TLS check had the same: its time began before its roots were parsed,
  and that setup also took from its timeout.
  - One spot or common: the three timed kinds read: http and tls had it; tcp's time holds only
    the lookup and the connection. Structure: where the time starts. Now http starts at the
    request, tls at the lookup (the handshake returns its time), and the tls timeout counts from
    there too.
  - Test: `a_check_s_time_leaves_out_the_roots_made_ready_before`: a `ca_file` of 20,000 copies
    of the CA; a check of this machine, plain and TLS, is up under `slow_ms` 100. With the http
    timer put back (once): "slow"; with the tls timer put back (once): "slow".
  - The design and README now say what the time holds.
- Not the code: on WSL, the new proxy test could not start `env` ("Permission denied"): WSL's PATH
  holds Windows' folders, and an `env` found there is not runnable. The test now names
  `/usr/bin/env`.
- Counted as the code (cause not known): the real test against the internet failed once on
  macOS (7.8 s) and passed in the next four runs; its output was not kept. From now on the
  runs keep it.
- After the fixes: Windows 14 + 9 + 1 passed; Linux (7698210) fmt 0, clippy 0, 14 + 9 and the
  real test passed; macOS (faef063) clippy 0, tests three runs passed.

### Round 4: the three systems; the real test kept (not clean)

- Why this angle: round 3's fixes on every system, and the real test three times with its output
  kept.
- Windows, Linux (0bc59b9), macOS (0bc59b9): every test passed, three runs on Windows and macOS;
  clippy 0; Linux's real test passed (7.1 s).
- macOS real test: passed once, then failed twice: "tls: down". Not the code: the `tls` check of
  `github.com` connects directly (by design: no proxy), and the Mac's direct path to github.com
  timed out in 3 of 5 tries with curl (`--noproxy '*'`: "Connection timed out after 10003
  milliseconds"; the two that answered took 0.10 s to connect), while the `https` check of
  rust-lang.org went through the shell's proxy and passed. Round 3's unkept failure (7.8 s) is
  likely the same; that part is inferred.
- **Fault (docs)**: the README said checks go "through UnifyTerm's proxy or the environment's";
  `tcp` and `tls` checks, WHOIS and an `https` check's certificate connect directly. The README
  and the design now say which go through a proxy and why the others do not.

### Round 5: same input, same output; the pages and the code agree (clean, 1 of 3)

- Why this angle: round 4 ran the systems; this one asks whether the output repeats and whether
  the pages (README and design, changed in rounds 3 and 4) say what the code does.
- `ut plugin check`, SHA-256, 3 runs (1516062): 49a83167a5e5 ×3.
- Words: 109, each used. Fields: 59, each read.
- The pages against the code: `http` and RDAP take UnifyTerm's proxy or the environment's, and
  none for this machine and private addresses (`probe::http`, the domains' agent); `tcp`, `tls`,
  WHOIS (port 43) and an `https` check's certificate open their own connections (`tls::connect`,
  `domains::whois`), no proxy; the time as the pages now say (`probe::http` at the request,
  `tls::handshake` at the lookup, tcp from the lookup).
- The code is as tested in round 4 on the three systems: no `.rs` file changed since 0bc59b9.

### Round 6: error paths and bounds (not clean)

- Why this angle: rounds 4 and 5 ran the systems and compared output; this one reads whether each
  check keeps to its timeout through every step.
- **Fault (code)**: `tcp`, `tls` and WHOIS looked the name up with the system's resolver, which
  keeps no time of ours (a resolver that does not answer held the check past its timeout); each
  address then got the whole timeout (two that do not answer: twice the timeout); and each read
  got the time left once, so a server that sends a byte at a time kept a handshake or a WHOIS
  answer going past it.
  - One spot or common: every lookup and connection in the repo read (`to_socket_addrs`,
    `TcpStream::connect`): ssh's probe already looks up on a thread of its own with one deadline;
    ureq does the same for HTTP; only checks' `tls.rs` (used by tcp, tls and WHOIS) did not.
    Structure: no deadline shared by the steps.
  - Fixed: one deadline (`until`) per check: the lookup on a thread of its own, waited for until
    then; each address tried with the time left; the socket wrapped (`Bounded`) so each read and
    write gets the time left. The design and README say the timeout covers the whole check.
  - Tests: a server that sends a byte each 100 ms for 5 s: a 1 s handshake and a 1 s WHOIS end
    in under 2 s; `connect` with no time left tries nothing ("timed out"). Mutants, once each:
    the wrapper setting no time (both drip tests failed: 5 s), `connect` giving each address
    10 s (failed: "refused" instead of "timed out"). The lookup's bound is not tested: a
    resolver that hangs cannot be made in a test.
- Windows: clippy 0; 17 unit, 9 plugin tests passed.

### Round 7: the three systems; the real test with its details (not clean)

- Why this angle: round 6's deadline on every system, and the real test's failures read from the
  check's own error.
- Windows, Linux, macOS (e239e6c): every test passed (three runs on Windows and macOS); clippy 0.
  Linux real test 6.1 s; Windows real test 26.8 s, 23.8 s, 5.1 s (4.6 s before round 6; the time
  went to the network, as below: inferred).
- The real test now prints a check's details when it is not up. On macOS it failed 3 times in 9:
  "tls: down", error "connection timed out". Not the code: github.com resolves there to one
  address (57.155.223.240, three lookups); the connection to it times out on and off: curl
  without the proxy failed 3 of 5 in round 4 (before round 6's change) and passed 5 of 5 here,
  minutes apart.
- **Fault (code)**: in reading that error, round 6's deadline showed a flaw: a name with several
  addresses gave the first the whole time left, so a first address that does not answer (an IPv6
  one without a route) left none for the next: "down" where it was "slow but up" before. Now
  each address gets an even share of the time left (`share`), the last all of it; one address
  is as before. Unit test `each_address_gets_its_share_of_the_time_left`. An address that does
  not answer cannot be made the same way on the three systems, so the share is tested as a
  function.
- Windows after the fix: clippy 0; 18 unit, 9 plugin tests passed.

### Round 8: the three systems at the fix (clean, 1 of 3)

- Why this angle: round 7 changed the connection's share of the time; this one runs every test
  on the three systems at that commit.
- Windows (c41458a): three runs, 18 + 9 + 1 passed each (4 s each). Linux (WSL, c41458a): fmt 0,
  clippy 0, 18 + 9 and the real test (5.1 s) passed. macOS (c41458a): three runs passed;
  clippy 0 lines.
- Not the code: the real test on macOS failed 2 of 3 runs with the `tls` check of github.com
  "connection timed out" (as rounds 4 and 7: one address, on and off). In every run, failing or
  not, the site check's certificate was read by a direct handshake to www.rust-lang.org:443. The
  test's `tls` check now targets www.rust-lang.org (a9badb0): macOS 5 runs of 5 passed (3.0 s to
  8.1 s), Windows passed (5.1 s).

### Round 9: same output; the pages against the code (not clean)

- Why this angle: round 8 ran the systems; this one compares output and checks each page claim
  changed since round 3 against the code.
- `ut plugin check`, SHA-256, 3 runs (2bb8760): 49a83167a5e5 ×3 (as round 5).
- **Fault (code)**: the README and design say the timeout is the whole check's. An `https` check
  ran its request (up to the timeout) and then a second, direct handshake for its certificate
  with a fresh timeout: up to twice the timeout. Now the certificate's handshake gets only the
  time the request left, none when nothing is left.
  - One spot or common: every step after another in a check read: tcp and tls run one step
    (round 6's deadline); only the https certificate followed a step. Domain reads chain their
    queries (WHOIS root, then the registry's server; RDAP's bootstrap, then the query), each
    10 s as the design says ("RDAP and WHOIS 10 s each"), in the background: as written.
  - Test: `an_https_check_keeps_to_its_timeout_with_its_certificate`: an https check (1 s) of a
    server that sends a byte each 100 ms ends in under 1.6 s (1.01 s). With the fresh timeout put
    back (once): 2.02 s, failed. The test's dripping server first served one connection only,
    so the mutant's second connection was refused at once and the test passed (1.12 s): the
    server now serves each connection (a test fault, found by the mutant).
- Windows: clippy 0; 19 unit, 9 plugin tests passed.

### Round 10: the three systems (clean, 1 of 3)

- Why this angle: round 9 changed the https certificate's time; this one runs every test on the
  three systems at that commit, the real test three times on macOS.
- Windows (6c33f30): three runs, 19 + 9 + 1 passed each (4 s to 5 s); clippy 0; real test 9.1 s.
- Linux (WSL, 6c33f30): fmt 0, clippy 0, 19 + 9 and the real test (9.1 s) passed.
- macOS (6c33f30): three runs passed; clippy 0 lines; real test 3 of 3 (9.3 s, 5.6 s, 4.2 s).
### Round 11: threads and shared state (not clean)

- Why this angle: round 10 ran the systems; this one reads what runs at once: the timer's runs,
  `c`, the list's add, change and remove.
- **Fault (code)**: a check removed while it ran came back in part: removing it dropped its
  history, then the run's end (`take`) made it again (`entry().or_default()`), told "down" for a
  check no longer listed, and a check added later under that name took over its history (its
  changes, "down since", an "up again" notice). The same for a check changed while it ran: the
  old target's outcome went into the changed one's history and notices. Adding had two of the
  same kind: it ran the check before listing it (a failed save left that run's history behind),
  and asked "is the name taken?" outside the lock it listed under (two adds of one name could
  both pass).
  - One spot or common: every writer of the history read: checks' runs (`take`), domains
    (keyed by domain, listed from the checks: a domain no check names is not shown), the
    bootstrap (one value). gsc had this kind in its round 3 (a key removed while read
    reappeared), fixed there; logwin forgets a changed connection and drops a late read (logs
    round 13).
  - Fixed: `take` keeps a run's outcome only if the check is still listed exactly as it ran,
    asked under the history's lock (removing unlists first, then drops the history under that
    lock: lock order history, then the list, nowhere the other way). `add` asks and lists under
    one lock, saves, then runs it once, marked running so the timer leaves that run to it.
  - Test `a_check_removed_while_it_runs_leaves_nothing_behind`: a check down once, `c`, removed
    during that run; nothing told in the 1.8 s after; added again (now up): no "down at" in its
    changes, nothing told. Without the guard (once): failed.
- Windows: clippy 0; 19 unit, 10 plugin tests passed.

### Round 12: the three systems (clean, 1 of 3)

- Why this angle: round 11 changed how runs, adds and removals meet; this one runs every test on
  the three systems at that commit.
- Windows (a13a6cb): three runs, 19 + 10 + 1 passed each (5 s); clippy 0; real test 4.6 s.
- Linux (WSL, a13a6cb): fmt 0, clippy 0, 19 + 10 and real (5.1 s) passed.
- macOS (a13a6cb): three runs passed; clippy 0 lines; real test 3 of 3 (4.0 s, 3.5 s, 8.6 s).
### Round 13: same output; edge inputs (not clean)

- Why this angle: round 12 ran the systems; this one compares output and feeds the ends: no
  checks, too many, a file edited by hand.
- `ut plugin check`, SHA-256, 3 runs (a13a6cb): 49a83167a5e5 ×3.
- **Fault (code)**: the bound of 200 checks held only for adding in the window. The settings'
  `checks` and a hand-edited `checks.json` were taken whole: 300 named checks all ran. Now the
  first 200 are kept (the settings' first, then the file's) and one problem says how many were
  left out ("5 checks past the first 200 left out"), in the status line with the others. The
  README and design say so. Unit test
  `the_settings_give_200_checks_at_most_and_say_how_many_are_left_out` (205: 200 kept, the last
  c199, one problem).
  - One spot or common: the bounds of the design read against every way in: `every` and
    `timeout` are clamped for each check from any source (`normalized`); a body 1 MiB and a WHOIS
    answer 64 KiB are cut where read; the history is trimmed at each run. Only the count of
    checks was not bounded at reading.
- No checks: the status line says "0 checks", the views are empty, the timer runs nothing. A
  file that is not JSON: kit's `state::load` moves it aside.
- Windows: clippy 0; 20 unit, 10 plugin tests passed.

### Round 14: the three systems (clean, 1 of 3)

- Why this angle: round 13 bounded the checks read from the settings and the file; this one runs
  every test on the three systems at that commit.
- Windows (1ad5852): three runs, 20 + 10 + 1 passed each (5 s); clippy 0; real test 4.6 s.
- Linux (WSL, 1ad5852): fmt 0, clippy 0, 20 + 10 and real (6.6 s) passed.
- macOS (1ad5852): three runs passed; clippy 0 lines; real test 8 of 9 (3.0 s to 7.6 s).
- Not the code (inferred from rates): the one failed real run on macOS was the `https` check of
  www.rust-lang.org, "timeout: global" (10 s), a request through the shell's proxy. Through the
  same proxy, curl was over 5 s or failed 1 time in 20 (and 8 of 8 fine just before); the
  request's code for a public host (`probe::http`) did not change since round 6 (round 9 changed
  only what runs after it, the certificate's handshake).

### Round 15: same output; the README claim by claim (clean, 2 of 3)

- Why this angle: round 14 ran the systems; this one compares output and reads every line of the
  README against the code once more, after rounds 3 to 13 changed both.
- `ut plugin check`, SHA-256, 3 runs (f7c257b): 49a83167a5e5 ×3 (the manifest as in round 5).
- Words: 110 (with `past_most`), each used. Fields: 61, each read. `cargo xtask check --tag
  checks-v0.1.0`: passed.
- The README, line by line: the fields and their bounds (`normalized`, `sound`); the settings
  (`slow_ms` 1 to 60,000; `ca_file`; `locale` read by kit over UnifyTerm's language); the
  columns, filters, details and keys as the manifest gives them (`R` in the list, checks and
  certificates; the domains' own `R`); notices (two downs in a row, up again, 30, 7 and 1 days
  once each); the status line; the proxy and direct connections (round 4); the bounds (200 with
  the rest said, 8 at once, 5 redirects, 1 MiB, 64 KiB, 10 s each for RDAP and WHOIS).
- No code changed since round 14's runs (1ad5852 to f7c257b: the record only).

### Round 16: what is written to disk, and by whom (not clean)

- Why this angle: round 11 read the runs and the list in memory; this one reads the writes to
  the plugin's folder: who writes the history, when, from which copy.
- The history is written by the timer (each minute), add, remove, the domains' reads and the
  plugin's end; runs do not write. At the bounds (200 checks, 1,440 points of 44 bytes) the file
  is 12.1 MiB at most, written about once a minute.
- **Fault (code)**: each write copied the history and wrote it outside any lock, so two writes
  could land in the other order: the timer's copy made before a removal, written after the
  removal's, put the removed check's history back on disk. And a check taken out of the
  settings (which has no removal) kept its history in the file forever. Either way a later check
  of that name took over the old history (round 11's kind, on disk).
  - One spot or common: the files the plugin writes read: `checks.json` is written under the
    list's lock by add, change and remove (one at a time); only the history had several writers.
  - Fixed: a save lock held while the history is copied and written (the last write holds the
    latest copy); on start, only the listed checks' history is kept.
  - Test `a_check_taken_out_of_the_settings_leaves_no_history`: started with two checks, then
    with one: the file keeps "kept", not "gone". Without the pruning (once): failed. The save
    lock's order cannot be forced in a test (two writes in one moment): it rests on this reading.
- Windows: clippy 0; 20 unit, 11 plugin tests passed.

### Round 17: the three systems (clean, 1 of 3)

- Why this angle: round 16 changed what is written and kept at start; this one runs every test
  on the three systems at that commit.
- Windows (908d13d): three runs, 20 + 11 + 1 passed each (5 s to 7 s); clippy 0; real test 5.1 s.
- Linux (WSL, 908d13d): fmt 0, clippy 0, 20 + 11 and real (5.1 s) passed.
- macOS (908d13d): three runs passed; clippy 0 lines; real test 3 of 3 (3.5 s to 4.0 s).

### Round 18: same output; the design claim by claim (clean, 2 of 3)

- Why this angle: round 17 ran the systems; this one compares output and reads the design page
  (last read whole in round 1) against the code.
- `ut plugin check`, SHA-256, 3 runs (9c51a53): 49a83167a5e5 ×3.
- The design, section by section: the views' columns and filters (Trouble: red or yellow, not
  trusted, or under 30 days, `view.rs`); a check's details (the last outcome, the certificate,
  the domain with name servers as `servers`, the last 10 changes with how long each lasted); the
  chart's marks (down, up: plugin test); a certificate's details (serial, names, key usage,
  SHA-256); a domain's (registrar, created, changed, ends, statuses, name servers, the WHOIS
  lines); the WHOIS end-date lines (`Registry Expiry Date`, `Expiration Time`, `Expiry Date`,
  `paid-till`); agents (read tools only); the clients (1 MiB only for `contains`, 5 redirects,
  webpki-roots only when the system gives none); the bounds and the proxy (rounds 4 and 13).
- No code changed since round 17's runs (908d13d to 9c51a53: the record only).

### Round 19: the run for agents against the window's run (not clean; logs reopened)

- Why this angle: rounds 11 and 16 read the window's run; this one reads what a run for agents
  (`ut mcp`) takes from the plugin's folder, against what the window's run takes.
- **Fault (code)**: the window's run took `checks.json` through normalizing, `sound`, the settings'
  names and the 200 bound; a run for agents read the same file on its own path with normalizing
  and the names only. A check edited by hand into one that cannot run (or past the bound) was
  left out in the window and listed to agents.
  - One spot or common: every plugin with a run for agents that reads a kept list (`(Some(dir),
    true) =>`, 9 files): ut-logwin had the same split (`connection::check` in the window only).
    jobs already reads through one function for both (`load_added`); db, discovery, gsc, aws,
    ssh and ut-queuewin apply the same rules in both runs.
  - Root: two readers of one file. Fixed by one reader for both runs, as jobs does:
    `model::kept` (checks) and `connection::kept` (ut-logwin).
  - Tests: `agents_see_the_checks_the_window_runs` (checks) and
    `agents_see_the_connections_the_window_reads` (elasticsearch, through ut-logwin): a file edited
    by hand with an unusable entry and one under a settings name; both runs list the same. With
    each old agents' path (once each): failed, "by hand" and "broken" listed to agents.
- ut-logwin changed, so elasticsearch and loki go back into rounds with checks (their acceptance
  in round 13 of the logs stands for the code before this change).
- Windows: fmt clean; checks 20 + 12 + 1, logwin 4 + 1, elasticsearch 12 + 6, loki 9 + 10, all
  passed.

### Round 20: the three systems, checks and the logs (clean, 1 of 3)

- Why this angle: round 19 changed ut-logwin and checks; this one runs every test of the four
  packages on the three systems, and the log plugins against the real servers.
- Windows (7462131): three runs, 11 test binaries passed each (26 s); clippy 0 lines; checks real
  test 5.6 s.
- Linux (WSL, 7462131): fmt 0; clippy 0 for each package; ut-logwin 4 + 10, elasticsearch 12 + 6
  and real (ES 8, ES 9, OpenSearch 3: 7.8 s), loki 9 + 1 and real (Loki 3: 2.8 s; Loki 2.9:
  2.8 s); checks 20 + 12 + 1 real (5.1 s). All passed.
- macOS (7462131): three runs, 11 binaries passed each; clippy 0 lines; checks real test 3 of 3
  (4.0 s to 8.8 s).

### Round 21: same output; round 19's change against the old behaviour (clean, 2 of 3)

- Why this angle: round 20 ran the systems; this one checks round 19 left the window's run as it
  was, and compares output.
- `ut plugin check`, SHA-256, 3 runs each (7cd164a): elasticsearch 2bb5c511454e ×3, loki
  903070ee7879 ×3, checks 49a83167a5e5 ×3: the same as before round 19 (the manifests did not
  change).
- The window's run no longer normalizes at each read of its list: it holds what was normalized
  at start (`model::kept`, `connection::kept`) and what add and change wrote. Each writer
  normalizes and checks first: checks add (`normalized`, line 744, then `sound`), change
  (`normalized` and `sound`, 639); ut-logwin add (`normalized`, 1729, `checked`), change
  (`normalized`, 1641, `checked`). So the list a window lists is the same as before.
- The status-line problems keep their order: the settings' first, then the file's 200 bound.
- No code changed since round 20's runs (7462131 to 7cd164a: the record only).

### Round 22: kept files edited by hand or left behind (not clean)

- Why this angle: rounds 16 and 19 read who writes the kept files and who reads them; this one
  feeds each reader a file past its bounds, and a file with entries no listed check uses.
- **Fault (code)**, the kind round 7 counted in ut-logwin (a kept value not bounded when read):
  - checks `history.json`: a check's points (1,440) and changes (10) were bounded only at its
    next run; until then a file edited by hand was used as is.
  - checks `history.json`: at start only `checks` was pruned (round 16). The certificates,
    domains and notices told of a check taken out stayed in the file for good; a later check of
    that host or domain took over the old "told" marks, so its 30, 7 and 1 day notices were not
    given.
  - ut-logwin `searches.json`: the 20 searches not kept were bounded only at the next search.
  - One spot or common: every kept file of the two: checks `checks.json` (round 19: one reader,
    bounded), `history.json` (here); ut-logwin `connections.json` (round 19), `searches.json`
    (`most` in round 7; the count here). A run for agents read `history.json` raw too.
  - Fixed at the root, one reader each, with the same bounds as the writers:
    `Plugin::history_of` (both runs: only what the listed checks use; each check's points and
    changes bounded, `Kept::bound`) and `Searches::bounded` sharing `trim` with `add`.
  - Tests: `the_history_read_keeps_what_the_checks_use_within_bounds` (2,000 points, 30
    changes, a check, certificate, domain and two notices of a check gone). Mutants, each once:
    no `bound` (failed), certificates kept (failed), certificate notices kept (failed), domain
    notices kept (failed). `a_file_with_too_many_searches_is_bounded_when_read` (40 searches, 4
    kept: 24 stay); without `trim` on read: failed.
- Windows: fmt clean; clippy 0 lines; checks 21 + 12 + 1, logwin 11 + 1, elasticsearch 12 + 6,
  loki 9 + 4, all passed.

### Round 23: the three systems, checks and the logs (clean, 1 of 3)

- Why this angle: round 22 changed both kept-file readers; this one runs every test of the four
  packages on the three systems, and the log plugins against the real servers.
- Windows (387fa70): three runs, 11 test binaries passed each (26 s); checks real test 6.8 s.
- Linux (WSL, 387fa70): fmt 0; clippy 0 for each package; ut-logwin 11 + 4, elasticsearch 12 + 6
  and real (ES 8, ES 9, OpenSearch 3: 7.9 s), loki 9 + 1 and real (Loki 3: 2.8 s; Loki 2.9:
  2.8 s); checks 21 + 12 + 1 real (5.1 s). All passed.
- macOS (387fa70): three runs, 11 binaries passed each; clippy 0 lines; checks real test 3 of 3
  (4.0 s to 4.7 s).

### Round 24: each setting alive (not clean)

- Why this angle: earlier rounds read the code and ran the tests; this one asks, for each field
  and setting, whether a test changes it and sees the output change.
- Counted in the tests and sources: `slow_ms` 14 uses, `ca_file` 4, `insecure` 15, `group` 7,
  `every` 7, `method` 6, `expect` 8, `timeout` 8, `contains` 7, the secret header 11 (a test
  checks the server got it), `locale` in kit's tests. `header_env`: 3, none in a test.
- New test `a_header_from_the_environment_is_sent` (the plugin started with the variable set,
  through `plugin_with_env`, which `plugin_with_proxy` now uses): a check with the variable is
  up and the server got the header; one with a variable not set is down, its error in words.
  With the variable never read (once): failed, "down" not "up".
- **Fault (code)**: the error for a variable not set read "The variable … is not set:
  environment variable not found": the standard library's English words after the plugin's,
  in Chinese too.
  - One spot or common: every `std::env::var` in the plugins' sources (6): db, jobs and
    ut-queuewin drop the library's error first (`.ok()`), files and ut-logwin take `.ok()` too.
    Only checks kept it.
  - Fixed as the others: `.ok().with_context(…)`. The test above says the exact words.
- Windows: checks 21 + 13 + 1, all passed.

### Round 25: the three systems, checks and the logs (clean: checks 1 of 3)

- Why this angle: round 24 changed checks; this one runs every test of the four packages on the
  three systems, and the log plugins against the real servers. For the logs (code unchanged
  since 387fa70) it repeats round 23's angle, so it is not counted for them.
- Windows (3422d68): three runs, 11 test binaries passed each (26 s to 28 s); clippy 0 lines;
  checks real test 5.6 s.
- Linux (WSL, 3422d68): fmt 0; clippy 0 for each package; ut-logwin 11 + 4, elasticsearch 12 + 6
  and real (7.8 s), loki 9 + 1 and real (Loki 3 and 2.9: 2.8 s each); checks 21 + 13 + 1 real
  (6.1 s), with `a_header_from_the_environment_is_sent` through `/usr/bin/env`. All passed.
- macOS (3422d68): three runs, 11 binaries passed each; clippy 0 lines; checks real test 3 of 3
  (3.7 s to 9.3 s).

### Round 26: same output; words, fields and the pages after rounds 19 to 24 (clean: checks 2 of 3, logs 2 of 3)

- Why this angle: round 25 (and 23 for the logs) ran the systems; this one compares output and
  reads the pages against what rounds 19 to 24 changed.
- `ut plugin check`, SHA-256, 3 runs each (a822bca): elasticsearch 2bb5c511454e ×3, loki
  903070ee7879 ×3, checks 49a83167a5e5 ×3.
- Words: checks 110, ut-logwin 110, each used. Fields: checks 61, each read; ut-logwin 65, 63
  read in its folder, `Ask::from` and `Ask::to` read by the engines (`elasticsearch` line 558,
  `loki` line 465): the counter's scope, not dead fields.
- The pages: the searches view "the last 20 searches and those kept" (loki README line 62,
  elasticsearch README, design-logs line 77) is what `Searches::bounded` now also keeps on read;
  the checks README's kept history (24 hours, 1,440 points, 10 changes) is what `Kept::bound`
  keeps on read; `header_env` is in the settings example. Nothing to change.

### Round 27: the same tests again and again (clean: checks 3 of 3, logs 3 of 3; both accepted)

- Why this angle: earlier rounds ran each suite three times; this one looks for tests that pass
  or fail by chance (ports, timing, order), with many runs.
- Windows (010ce78): the four packages, 10 runs in a row: 11 test binaries passed each time, 0
  failed (262 s in all).
- Linux (WSL, 3422d68; 3422d68 to 010ce78 changed only this record): 5 runs in a row, 11
  binaries passed each time, 0 failed.
- macOS: rounds 20, 23 and 25 ran three times each at the latest code changes: 9 of 9 passed.
- checks: rounds 25, 26 and 27 clean in a row: **checks 0.1.0 accepted**.
- elasticsearch and loki (with ut-logwin, last changed in round 22): rounds 23, 26 and 27 clean,
  each from its own angle (round 25 repeated 23's): **elasticsearch 0.1.0 and loki 0.1.0
  accepted** again.

### After the merge: CI on main (27a696f) failed on Linux and macOS

- `xtask` test `unsafe_code_is_denied_and_allowed_in_one_place_only` (added with syslog): it
  listed the files allowing `unsafe` in the order the file system read the folders. NTFS gives
  name order, so it passed on Windows; ext4 and APFS do not, and Linux and macOS read syslog
  before procs. The plugins' tests passed on all three.
- Why the rounds missed it: the Linux and macOS runs of this batch ran each plugin's package,
  not the workspace, so `xtask`'s tests ran on Windows only.
- One spot or common: `read_dir` in xtask (2): `builds` sorts already; `rust_files` did not, and
  its other caller (the accents) does not depend on order. Fixed in `rust_files` (name order).
- Linux (WSL): `cargo test -p xtask` at 27a696f failed (the same assertion); at ad97b89, 3 runs
  of 14 passed. Windows: 14 passed.
- The fault is in a check of the repository, not in a plugin: the plugins' acceptance stands.
  Before tagging: CI on main green.

### Released (2026-12-11)

- Tags from 00a8936 (CI on main green on the three systems), one per push: syslog, nats, kafka,
  rabbitmq, rocketmq, gsc, elasticsearch, loki, checks 0.1.0, then queues 0.2.0. Each Release
  has its notes as the body and 5 files (4 programs and SHA256SUMS); each is in plugins.json
  with its Chinese title.
- Before tagging: every package built for release on Windows and for x86_64-unknown-linux-musl
  in docker (rust:1.100.1, as release.yml), each program greeted once.
- Four release runs failed in their test job and passed when the failed jobs ran again: git
  `a_row_asked_first_leaves_its_own_git_time` (elasticsearch's run), ssh
  `details_show_the_settings_where_they_are_written_and_openssh_s_reading` (checks'), procs'
  two chart tests at `procs/tests/plugin.rs:106` (queues'): tests known to fail under load, not
  in this batch.
- **Open**: ut-queuewin `a_port_where_no_broker_listens_is_said_fast_and_plainly` (kafka's run,
  macOS runner): the plain words were right ("no broker answered at 127.0.0.1:1") but came after
  7.23 s against its 7 s bound (the deadline is 8 s): librdkafka said all brokers were down about
  5 s late there, then the 2 s grace ran. It passed in every run here (Windows, Linux, the Mac)
  and in queues 0.1.2's release, and on the run again. Cause not shown (a slow runner, inferred).
  To look at with ut-queuewin's next release: why macOS can be late, or a bound tied to the
  deadline.