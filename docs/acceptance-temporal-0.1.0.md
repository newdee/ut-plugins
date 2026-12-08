# Acceptance: temporal 0.1.0

Three clean rounds in a row, each from another angle; a fault in the code or the docs found in a
round restarts the count. A fault in a test's expectation or in the environment does not, with
the evidence written here. Machines: Windows 11 (this one); Linux (WSL Ubuntu); the Mac (macOS,
aarch64) for a round. The pretend CLI (`examples/fake_temporal.rs`) answers from made-up worlds;
the real-server test (`tests/server.rs`) runs against `temporal server start-dev` (CLI 1.10.2,
Server 1.32.3) in a temporary folder, with a throwaway Python worker for a stuck activity, all
removed after the last round. Workflow IDs, queues and identities in tests and here are made up.

## Before the rounds: first runs

- Unit tests: 25 of 25 passed (after clippy's pedantic fixes: long functions split, casts made
  explicit, a static `Weak` replaced by `self: &Arc<Self>` methods).
- Integration tests, first run: 13 of 14 passed.
  - Code: a search sent to Temporal replaced the rows read, so a type matched in a different
    case ("SENDEMAIL") found nothing: `STARTS_WITH` is case-sensitive and only a start. Fixed:
    the search looks in what was read (any case, anywhere in an ID or type) and adds what
    Temporal finds by the start, each run once (`searched`).
- Real server (`tests/server.rs`, with `TEMPORAL_TEST_CLI` and `TEMPORAL_TEST_STUCK`): passed
  the first time (6.3 s): three workflows read, details and timeline, the queue with no worker
  red, writes refused while off, signal, cancel and terminate checked with the CLI, a write to
  the ended run refused, the terminate reason read by `temporal_workflow`, and the stuck
  activity's lane `retrying` with its attempt and `card_declined` in the label.
- Reading the design against the code: ten places where the code had gone another way (an
  `address` field; search; no input in details; numbers over 7 days, not 24 h; the writes
  identity from the fields; profile typed; the timeline label carrying attempt and failure; no
  `y`; counts from the lists; the default connection's Web UI). The design now says what the
  code does, and why. The design's "output read up to 32 MiB" was not so (kit reads all); it now
  says the server's own history limits bound it.
- README: it said UnifyTerm 0.15; the design (and `person/confirm`, `host/open`, a tool's own
  wait) needs 0.30. Fixed.

## Round 1: static consistency and the gates on writes (not clean)

Read: `tools.rs`, `kept.rs`, `cli.rs`, the reading and writing parts of `main.rs`, `history.rs`;
the README and design against them. Tests: Windows workspace run (`--no-fail-fast`), 33 test
binaries, 645 passed, 4 failed (below, not this code); temporal after the fix: 25 unit, 14
integration, 1 real-server, all passed; clippy `--all-targets -D warnings` clean; `cargo xtask
check --tag temporal-v0.1.0` passed.

Found in the code, 1:

1. An agent's signal or cancel checked writes before asking the person, not after. The question
   may stay up to 2 minutes; writes turned off in the window meanwhile did not stop the write.
   Common (state the window changes while a run for agents reads it): db 0.1 reads `writes.json`
   at each check and checks again after the yes; temporal now does the same (`writes_on` reads the
   file in a run for agents; `write` checks again after the yes). Edge, not structure. Test: the
   pretend UnifyTerm turns writes off while asked, then says yes; nothing is sent. Mutation
   (`if false && …` on the check after the yes): the test fails ("Signal sent").

Found in the docs, 2 (README): what the writes switch is tied to (the fields, not what a profile
points at); writes turned off while asked send nothing.

Risk of new faults, checked: the window's run keeps its writes in memory as before (only a run
for agents reads the file); every other agent test passes unchanged.

Not this code (the round counts them as environment, the evidence): git
`a_round_the_time_runs_out_on_is_made_up_by_the_next` and `a_run_for_tools_reads_when_asked`,
github `no_runs_a_failed_read_and_a_slow_one_are_said` and
`the_runs_table_gives_the_same_bytes_for_the_same_world`. This branch changes nothing in `git`,
`github` or `kit` (`git diff --stat main` empty there); each passed alone (github `no_runs` 15.7 s,
git `a_round_the_time` 19.6 s); the first and third are on the list of load-only failures. The
inference: the whole workspace run on one machine, with the dev server and a worker running,
is the load.

## Round 2: boundary and degenerate inputs (not clean)

Read: settings and kept files (wrong, duplicate, refused entries), row ids, a Workflow ID with
`/` or a leading `-`, empty and null answers, a history past 10,000 events, events with fields
missing, signal input empty or `null`, a very long ID in an agent's question.

Found in the code, 2:

1. A connection the settings name wrong was said in the status line at the start only: the first
   read's "3 running" took its place at once, and no view lists it. db and discovery write the
   status line only on events, so theirs stays (checked: their `peer.status` calls); temporal's
   read writes it every time it changes. One-off, edge. Now the read's line carries the first
   problem, tone `wrong`. Test: settings `[{name: "a b"}, {name: "local"}]`; after the read the
   line starts "A connection in the settings cannot be used (a b): name · 3 running", tone wrong,
   and local's 3 rows are listed.
2. `history::events` kept the first 10,000 events. Past that: an agent asking for the newest 200
   got events 9,801 to 10,000 and a wrong `older_events_left_out`; the timeline lost the newest
   events, so a workflow that had ended was drawn running and a stuck activity was not drawn.
   Structural (one function cut at the wrong end, for both callers). Now a timeline keeps the
   first event (the workflow's start) and the newest 9,999; `temporal_history` takes the newest
   `limit` of every event. Tests: a unit test (10,005 events: the first, then 7 to 10,005); a
   history of 10,050 events, `limit` 200, gives 9,851 to 10,050 and 9,850 left out.

Risk of new faults, checked: a history of 10,000 events or fewer is kept whole as before (the
earlier history and timeline tests pass unchanged); with no settings problem the line and its
tone `fine` are as before (the unreachable-server test still sees its exact line).
3. With more than 1,000 running, the number "oldest running" was the oldest of the newest 1,000
   (Temporal lists newest first; SQL visibility has no `ORDER BY` to ask the oldest). Edge,
   one-off. Now it is not said when a running list was cut (not a wrong number). Test: 1,003
   running; numbers say 1,003 running and no "Oldest running". README says so; its queue row says
   the running count is of those listed.

Tests: Linux (WSL, commit bb4e906, before fix 3): clippy `--workspace --all-targets -D warnings`
clean; workspace 33 test binaries, 655 passed, 0 failed. Windows after fix 3: fmt clean, clippy
clean; temporal 26 unit, 16 integration, 1 real-server, all passed. Mutations: the cut-list check
off (`if false && …`): the cut test fails ("Oldest running" listed); `events` cut from the start
again: the unit test fails ("then the newest").

## Round 3: invariants at every entry (not clean)

Checked: every CLI call goes through `Cli::text` (one place adds `--command-timeout`, JSON, no
colors; `grep` finds no other `run(` or `Command::new`); every write reaches `send` only through
the window's `write` (writes on, still running, UnifyTerm's confirm) or the agents' `write` (the
same, the person's yes, writes again); every text drawn from Temporal goes through `one_line`
(rows, details fields, lanes, queue rows; result JSON is serialised, so its control characters are
escaped); a run for agents is refused `action/run` and `sources/*`; every place a list is cut.

Found in the code, 1 (the last check):

1. Two more cuts kept the oldest. A timeline past 2,000 lanes kept the first 2,000, so the newest
   (a pending activity, the one that explains a stuck workflow) and the signals' lane were cut;
   the signals' lane kept its first 500 marks. Common with round 2's `events` (the same wrong end):
   round 2 should have searched every cut, and did not. Every cut is now listed and checked:
   workflow lists, the search and `temporal_workflows` cut lists Temporal gives newest first (the
   oldest go: right); `temporal_history` drops from the oldest (right); `events`, lanes and marks
   now keep the newest (with the workflow's start, its lane and the signals' lane). Test (unit):
   2,500 timers, 600 signals, then a scheduled activity: 2,000 lanes, the workflow's first, the
   signals' last, `ChargeCard` just before it; 500 marks, the last the newest signal; the label
   still counts 600.

Found in the docs, 1: README said a run for agents never changes the plugin's files; a damaged
kept file is set aside (as in every plugin). Now said.

Risk of new faults, checked: under 2,000 lanes and 500 signals the lanes are as before (every
earlier timeline test passes unchanged).

Tests: Windows workspace (started before the fix), 33 binaries, 650 passed, 2 failed: git
`a_round_the_time_runs_out_on_is_made_up_by_the_next` and github
`no_runs_a_failed_read_and_a_slow_one_are_said`, the load-only pair of round 1 (crates this branch
does not change; each passed alone in round 1). After the fix: fmt and clippy clean; temporal 27
unit, 16 integration, 1 real-server, all passed. Mutation (lanes cut from the start again): the
lanes test fails ("the newest: the pending activity").

## Round 4: code correctness (error paths, threads, resources) (not clean)

Read: the read loop and its locks (`reading`, `kept`, the `Condvar` for the first read), the
queues' background thread (`queues_reading` set back on every path; no panic site in it), `stop`,
every `?` in `tools.rs`. A CLI call still running at `stop` lives at most to its own
`--command-timeout` (19 s): bounded, a read or a write already sent; accepted. New test, no fault:
a missing CLI is said in the status line ("Temporal could not be read: default: …") and agents
get an error.

Found in the code, 2 (one pattern):

1. `temporal_workflows` and `temporal_queues` over every connection returned an error when any
   one failed, losing what the others answered (the window keeps each connection's read apart).
2. `temporal_queues` out of time (`room()?`) dropped the queues already described.

Common (both multi-connection tools had the `?`), an edge of the error paths. Now each
connection's failure goes in `errors` with why and the rest answer; a queue with no time left is
named with its error; only when every connection fails is it an error (one: its words; more:
`name: why` each). The pretend CLI fails one namespace (`down-NAMESPACE`). Test: `local` and
`far` (down): both tools answer local's rows and `errors.far` with "context deadline exceeded";
asked of `far` alone, an error. Mutation (the old `tools.rs`): the test fails.

Risk of new faults, checked: with one connection, a failure is an error with the same words as
before (the missing-CLI and the reading tests pass unchanged).

Tests: Windows (started before the fix): clippy workspace clean; 33 binaries, 653 passed, 1
failed (git `a_round_the_time_runs_out_on_is_made_up_by_the_next`, the load-only one; git
unchanged). The Mac (macOS aarch64, commit 9b42117, before the fix): clippy workspace clean; 33
binaries, 656 passed, 0 failed. After the fix (Windows): temporal 27 unit, 18 integration, 1
real-server, all passed.

## Round 5: mechanisms alive (change the input, the output changes) and repeatability (not clean)

New tests, each with a mutation that makes it fail: `locale = "zh-CN"` gives Chinese filters,
counts and status words; a connection's profile, namespace and address reach every CLI call
(`--profile=prod --namespace=orders --address=temporal.example.com:7233`); `R` reads ended
workflows again at once (mutation: `R` without `ended_again`; the test fails after 15 s, the
ended list being read once a minute). Every one of the 67 `Words` fields is read. Repeatability:
the temporal suite three times, 27/21/1 passed each time; two windows over one world give the
same failed and timed-out rows and counts byte for byte (test).

Found in the code, 1: one of the new tests used `assert!(!calls.is_empty())`, which clippy
(pedantic, `-D warnings`) refuses: CI would fail. Fixed (`assert_ne!(calls.len(), 0)`). Cause in
the process: the tests were added and run without clippy. From here every change runs clippy
before its tests.

Tests: Windows: fmt clean, xtask check passed, clippy failed (above), workspace 33 binaries, 656
passed, 3 failed: git `a_round_the_time_runs_out_on_is_made_up_by_the_next` (load-only), github
`the_runs_of_the_repositories_named_older_hosts_and_nothing_to_show` and
`the_runs_table_gives_the_same_bytes_for_the_same_world` (github unchanged; both passed alone,
2.4 s). The Mac (commit 0b7f699): 33 binaries, 661 passed, 0 failed; clippy refused the same
line. The Mac command took `tail`'s exit code as clippy's (it said 0): the check was weak; it now
runs with `pipefail`.

## Round 6: security and privacy, the docs' claims again (clean, 1 of 3)

Checked: the privacy scan against origin/main (one hit, "keep a history" in the root README's db
row: the word `keep`, a known false positive); no machine user, host, address or local path in
the temporal files, tests or docs (search: none); every way a failure reaches the person or an
agent (details, `temporal_workflow`, `temporal_history`) gives messages only, `stackTrace` and
`header` dropped at any depth; every value reaches the CLI as one `--flag=value` argument; a
search or `starts` goes into a query only without quotes, backslashes, backticks or control
characters; the Web UI address is http or https and the path is percent-escaped; the CLI is found
on PATH only as `temporal.exe` / `temporal` (a `.cmd` named in the settings is escaped by Rust's
standard library); the README's keys checked against UnifyTerm's protocol (`a` adds, `e` edits,
`x` removes in a sources view: UnifyTerm's own).

Found: nothing.

Tests: Windows (96c580f): fmt and clippy clean; workspace 33 binaries, 657 passed, 2 failed: git
`a_round_the_time_runs_out_on_is_made_up_by_the_next` and mcp
`a_call_with_no_answer_in_time_is_cancelled_and_leaves_no_process`, both on the load-only list,
both crates unchanged (`git diff --stat main` empty), each passed alone (18.9 s, 16.4 s). Linux
(96c580f): clippy clean (with `pipefail`); 33 binaries, 662 passed, 0 failed.

## Round 7: time budgets with a slow CLI (not clean; the count starts again)

Checked every request against UnifyTerm's wait (10 s, after which it ends the plugin; kit's
`ASKED_WITHIN` is 8 s): details (one `describe`, 8 s), the timeline (`show` then `describe`, one
deadline of 8 s), `w` (`host/open`, 8 s), numbers, queue rows and details and the sources view (no
CLI call, or the queues in the background), actions (UnifyTerm waits 60 s; a write takes at most
20 s), tools (60 s, one deadline with `room()`).

Found in the code, 1:

1. The workflows view with a search waited up to 8 s for the first read, then searched each
   connection with its own 8 s: two slow connections took over 10 s, and UnifyTerm ends a plugin
   that takes longer. One-off (the only request that made calls one after another, each with its
   own budget), edge. Now one deadline for the answer; each connection searches in what is left,
   one with under a second left is said as "not searched: no time left". The pretend CLI can slow
   only searches (`slow-search`). Test: two connections, each search 6 s: the answer comes in
   under 9.5 s (8.6 s) with the four rows read that hold the words. Mutation (the old
   `main.rs`): "the plugin did not answer rows/list within 10s".

Risk of new faults, checked: one connection, or a quick server, searches as before (the search
test passes unchanged: one STARTS_WITH call, the same rows).

## Round 8: odd requests at the protocol (clean, 1 of 3)

Checked: an unknown view, an unknown filter (taken as Running), row ids empty, short, with an empty
run, or naming a connection that is gone; a queue id not read; a timeline with no item; actions
on a bad item, an unknown action, a signal with no name, writes on a connection that is gone;
sources update of a connection that is gone, remove of the CLI's defaults; `Workflow::read`
with no Workflow ID or Run ID (none: the row is not made). A Run ID cannot hold `/` (the server
makes it, a UUID; a client cannot set it), so `connection/run/id` splits right. Test: each of
these is refused, nothing is sent, and the plugin answers the next `rows/list` as before.

Found: nothing.

Tests: Windows (10d4bf6): fmt, clippy, xtask check clean; workspace 33 binaries, 658 passed, 3
failed: git `a_round_the_time_runs_out_on_is_made_up_by_the_next`, github
`no_runs_a_failed_read_and_a_slow_one_are_said`, mcp
`a_call_with_no_answer_in_time_is_cancelled_and_leaves_no_process`: the load-only list; git,
github, mcp and kit unchanged on this branch; alone each passed (18.6 s, 15.7 s, 15.3 s). Linux
(10d4bf6): clippy clean; 33 binaries, 664 passed, 0 failed.

## Round 9: the real host and the real server, as the person sees them (not clean; the count starts again)

Checked: `ut plugin check` of UnifyTerm's own build (ut 0.33.0, a local build, read only)
on the plugin: accepted, every view, rule, action, key and tool listed, nothing refused, exit 0,
hello 47 ms. Then the plugin spoken to by hand (a script) over the real dev server: the stuck
workflow's details and timeline, in English and in Chinese.

Found in the code, 2 (one cause):

1. The timeline's lane labels were English in a Chinese window: `attempt`, `activity`, `timer`,
   `child`, `signals` were written in `history.rs`, which had no `Words`. Common (every lane
   label), structural (the module could not reach the words). Now `lanes` takes `Words`; the five
   words are in English and Chinese (尝试, activity, 计时器, 子工作流, 信号).
2. The details' attempt word in Chinese was "第几次" (a question: "which time?"), now "尝试".

The rest of the English in `main.rs`, `model.rs` and `cli.rs` was looked at: refusals of requests
UnifyTerm never sends (an unknown view or action), and the wrappers of the CLI's own English
error; accepted. Test: the Chinese test now reads the timeline ("ChargeCard · 尝试 7/10 ·
card_declined: insufficient funds", "信号 (1): address_changed") and the details ("- ChargeCard ·
尝试 7/10 · SCHEDULED"). Mutation (the English `attempt` back in the label): the test fails.

Risk of new faults, checked: English labels are as before (every English timeline test passes
unchanged, the real-server test's `· attempt ` too).

Tests after the fix (Windows): clippy clean; temporal 27 unit, 24 integration, 1 real-server,
all passed.

## Round 10: the other views over the real server (not clean; the count starts again)

Checked over the real dev server, by hand through the protocol (English and Chinese): the
workflows table and its counts, the numbers (the oldest running as a `time`), the queues view
(the first ask says "Reading the task queues…" while the CLI reads; 8 s later 15 rows), the
sources view (the connection, its count and state).

Found in the code, 1:

1. A queue's backlog age was empty when tasks waited a minute or more. `task-queue describe`
   writes the age in the CLI's own form (`formatDuration` in the CLI: Go's duration with a space
   after each letter: "2m 10.8584963s", "250m s" for 250 ms), not protojson ("130.858s") as
   `describe` does; the plugin read only protojson. Common (the one shared duration reader, used
   for the backlog age and the retry interval), structural (the reader assumed every duration
   the CLI writes is protojson). Now the shared reader takes both forms: Go's units (ns, us, µs,
   ms, s, m, h, and the CLI's d), spaces ignored. The `queues` tool for agents reads the same
   field and is fixed by the same change. Tests: the unit test reads "2m 10.8584963s" (130,858 ms),
   "250m s", "3d 0h 2m 10.858s", "1h 0m 0s", "500µs", "2m", and refuses "s", "2x", "1.5.5s";
   mutation (the old body): it fails ("None" for 130,858). The real-server test now checks the
   backlog (3) and that its age is not empty; it cannot catch the old reader alone (its queue's
   age is seconds, which the old reader read), so the unit test carries it. By hand after the
   fix: ages "5m 41s", "1m 44s", "1m 3s", "43s".

Risk of new faults, checked: protojson ("1.500s", "0s", "90s") reads as before (the unit tests'
earlier values pass unchanged); the retry interval from `describe` ("2s") reads the same over
the real server ("every 2s").

Looked at and accepted: a queue with a backlog and no running workflow listed is red ("no worker
in 5 min"): the backlog is the server's, and an activity's queue can differ from its workflow's,
so no running workflow on the queue does not mean no work waits.

Same kind elsewhere, searched in the CLI's source: of the commands the plugin runs, only
`task-queue describe` writes its own struct (the backlog age by `formatDuration`; its pollers'
`lastAccessTime` is Go's `time.Time`, RFC 3339, read as before). `workflow describe`, `list`,
`count` and `show` print the server's answer as protojson in JSON mode (`commands.workflow_view.go`;
its `formatDuration` calls are for the text form only).

## Round 11: the whole workspace, and the same results each run (clean, 1 of 3)

Checked: the new duration reader on odd input ("-1s": no digits, refused; "1e5s": `e` is no
unit, refused; a huge number of hours: past what `whole` takes, refused); the temporal suite run
three times in a row with the real server (52 tests each: 27 unit, 24 integration, 1 server),
the sorted list of test names and results compared; the plugin's rows byte for byte (the test
`the_same_world_gives_the_same_ended_rows_byte_for_byte` in each run).

Found: nothing.

Tests: Windows (7566eb3): fmt, clippy, xtask check clean; workspace 33 binaries, 661 passed, 0
failed. Linux (7566eb3): clippy clean; 33 binaries, 664 passed, 0 failed. The temporal suite
three times: 52 of 52 each, the three lists identical.

## Round 12: the docs against the code once more (not clean; the count starts again)

Checked: every number in the README against the constants (refresh 10 s, 7 days, 20 queues a
connection, 30 s, 10,000 events, 1,000 workflows, 2,000 characters: all match); the README,
the release notes and the design on durations, attempts, the language; when a queue is red.

Found in the docs, 1:

1. The README, the release notes and the design said a queue is red when running workflows wait
   on it with no worker. The code (`queue_state`) makes it red also for a backlog with no worker
   (seen over the real server in round 10, and right: an activity's queue can differ from its
   workflow's). Common (three documents), edge (a condition left out). The three now say "work
   waiting (running workflows on it, or a backlog)".

Risk of new faults: documents only.

## Round 13: macOS, and the tools' descriptions against the code (clean, 1 of 3)

Checked: each tool's description against `tools.rs`: `limit` 100 by default and at most 1,000
a connection (`clamp`), cut lists said; `starts` refused with quotes, backslashes or control
characters before it reaches a query; the history's newest `limit` (200 by default, at most
10,000), oldest cut first to fit 4 MiB, `older_events_left_out` counted; a negative or
fractional `limit` reads as the default (`as_u64`); IDs reach the CLI as one `--flag=value`.

Found: nothing.

Tests: macOS aarch64 (6b76643): clippy clean (with `pipefail`); workspace 33 binaries, 663
passed, 0 failed. Windows: fmt and xtask check clean (the code is 7566eb3's, run in full in
round 11; since then documents only).

## Round 14: resources and threads (not clean; the count starts again)

Checked: no CLI or plugin process left after the integration tests (before 0, 8 s after 0); the
locks (`guard` takes a poisoned lock's data; no lock held while another is taken in `reads`);
the background readers (workflows each `refresh_seconds`, queues on the view's ask); what each
keeps when a connection is added or removed in the window.

Found in the code, 3 (one cause):

1. A connection removed in the window was still counted (the workflows' filter counts and the
   numbers) until the next read ended: `reads()` gave every read kept, and the read of a removed
   connection stays until `read_all` runs again (with a slow server, many seconds).
2. Its queues stayed in the queues view (and in "queues with no worker") until the next queue
   read, longer when a queue read was running as it was removed.
3. A connection just added had no queues in the view for up to 30 s: the queue read the view
   started could use the workflows read before the connection came, and its result counted as
   fresh for 30 s.

Common (every view built from what the background read keeps), structural: what was kept was
judged by when it was read, not by which connections and queues it was read for. Now `reads()`
gives only the reads of the connections there are now, and `queues_of` gives the descriptions of
the queues those reads hold now and says whether each is described; one not described yet starts
a queue read at once. Test: a connection `aa` added in the window: its queues come (before: never
within 15 s); a slow queue read (1.5 s a call) starts with `aa`'s queues; `aa` is removed while it
runs: then the queues view holds only `zed`'s queues, and the counts are those before `aa` came
(correction, round 15: the counts were not checked until round 15).
Mutations, each alone: no filter in `reads()`: `aa/orders` stays; no read for a queue not
described: "aa's queues never came".

Risk of new faults, checked: one connection from the settings reads as before (every other test
passes unchanged); `reads()` takes the connections' lock after the kept lock is let go, as
`read_all` and `entries` do; a queue the reader cannot describe is kept as its error, so a
described error does not start reads again and again.

Tests after the fix (Windows): clippy clean; temporal 27 unit, 25 integration, 1 real-server,
all passed.

## Round 15: is the new rule kept at every entry (not clean; the count starts again)

Checked: every way into what the background readers keep (`reads`, `kept.reads`, `kept.queues`):
`read_all` writes and prunes by the connections; `entries` goes over the connections; the
queue reader looks each connection up; the workflow details look the connection up.

Found, 2:

1. In the code: a queue's details (`row/get` of `queues`) read `kept.queues` itself, so a queue
   of a removed connection still had details. One-off (the one entry left), edge. Now through
   `queues_of`, as the view and the numbers.
2. In round 14's record: it said the test checks the counts after the removal; it did not. The
   lines were added by a text replacement after `cargo fmt` had changed them, the replacement
   matched nothing, and nothing said so. A fault of how the test was written (mine), and the
   record was wrong. Now the test does check them, and every scripted replacement says when it
   matches nothing.

Test: after `aa` is removed, `row/get` of `aa/orders` is refused and the workflows' counts equal
those before `aa` came. Mutations, each alone: details from `kept.queues`: "no details of a queue
of a connection removed"; `workflow_rows` from `kept.reads`: the counts differ.

Tests after the fix (Windows): clippy clean; the test passes (8.9 s).

## Round 16: error paths and odd input in the new code (clean, 1 of 3)

Checked: `reads()` when every connection is gone (an empty map: the workflows view and the queues
view answer empty, counts 0, nothing refused); `queues_of` with no reads (nothing described,
`whole` true: no queue read started for nothing); `queues_of` takes the kept lock only to copy and
calls no reader while holding it; `read_queues` started from `queue_rows` only (it needs the
`Arc`), the numbers only read.

Found: nothing.

Tests: Windows (9bb98df): fmt, clippy, xtask check clean; workspace 33 binaries, 661 passed, 1
failed: git `a_round_the_time_runs_out_on_is_made_up_by_the_next` (the load-only list; git and kit
unchanged on this branch; alone it passed, 19.6 s). Linux (9bb98df): clippy clean; 33 binaries,
665 passed, 0 failed.

## Round 17: does each setting reach what it drives (clean, 2 of 3)

Checked, each by a test that changes the input and sees the output change: `temporal` (a path
that is not there: "Temporal could not be read: default: …", `a_missing_cli_is_said_and_agents_are_told_why`), `locale` (the Chinese
test), each connection's `profile`, `namespace`, `address` (the flags test), `web` (`the_web_ui_opens_the_workflow_s_page`),
and now `refresh_seconds`: set to 5, a running workflow added to the pretend world: the plugin,
not asked, tells the workflows view within 5.2 s and its rows hold 4. Mutation (the setting
ignored, the default 10 s): "not told in 9 s".

Found: nothing (the new test only).

Tests: Windows (07fb2ae): fmt and clippy clean; workspace 33 binaries, 661 passed, 2 failed:
git `a_round_the_time_runs_out_on_is_made_up_by_the_next` and `a_run_for_tools_reads_when_asked`
(the load-only list; git unchanged; alone 20.3 s and 20.7 s, passed). Linux (07fb2ae): clippy
clean; 33 binaries, 666 passed, 0 failed.

Round 17's record first quoted the missing-CLI status wrong; corrected against the test before the
round closed (the record only: no code or product document changed).

## Round 18: a hand-edited state, and macOS (clean, 3 of 3)

Checked: `added.json` that is JSON but not what the plugin would write: a name with `/`, a `web`
that is `javascript:`, a name the settings have, a name twice, `"from_settings": true` and
`"implicit": true` written in. `load_kept` keeps only those `refusal` passes; `connections()`
keeps the settings' and the first of a name; `from_settings` and `implicit` are never read from
the file (`serde(skip)`). Unreadable JSON is set aside by kit (`state::load`, its own tests).
Test: the sources view lists `zed` (settings) and `ok-one` (here, namespace `other`) only, `ok-one`
can be removed, and no CLI call carried a namespace but `other`. Mutations, each alone: no
`refusal` on load; `from_settings` read from the file: the test fails at the list.

Found: nothing (the new test only).

Tests: macOS aarch64 (c9619c1): clippy clean; workspace 33 binaries, 666 passed, 0 failed.
Windows (c9619c1): fmt, clippy, xtask check clean; workspace 33 binaries, 658 passed, 6 failed:
discovery `a_stuck_grpcurl_is_ended_and_the_row_says_why` ("Probing" where "Unreachable" was
waited for), git `a_round_the_time_runs_out_on_is_made_up_by_the_next`, github
`no_runs_a_failed_read_and_a_slow_one_are_said`,
`unifyterm_0_26_shows_the_runs_of_the_person_s_repositories_the_failed_first`,
`when_every_read_fails_the_runs_read_before_still_act_and_stay`,
`unifyterm_0_26_opens_a_pull_request_s_actions_as_a_timeline` (each "Reading … (1)": the wait
ended before the read). Not the code under acceptance, on this evidence: discovery, git, github
and kit are unchanged on this branch (`git diff --stat main` empty); each passed alone (4.2 s,
20.1 s, 16.0 s, 0.3 s, 0.8 s, 1.5 s); the discovery binary whole passed (25); the github binary
whole failed once more (one of the four) and then passed (27). Inferred: their waits are too short
under load, as the known list; three github tests join that list.

Rounds 16, 17 and 18 are clean in a row: accepted.
