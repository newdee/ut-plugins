# Acceptance: web mode (one batch, 29 plugins)

One acceptance for the batch that lets every plugin run for the web page (`ut plugin serve`,
`startedFor: "web"`) beside the window's run: kit `Kept` (shared saved files, a lock, changed
item by item) and the three questions (`person_acts`, `reads_when_asked`, `owns_window`); each
plugin's saved files, notices and reads; one web test per plugin (shared libraries: logwin's in
loki, queuewin's in kafka). Design: `docs/design-web-mode.md`.

The rule: three rounds in a row with no finding, each from another angle. A finding in the code
or the docs starts the count again; a fault of a test or of the machine does not, with the
evidence written here.

## Round 1: static consistency, and every action run in a web run (not counted: 3 findings)

Windows, `cargo clippy --workspace --all-targets -D warnings`: clean. `cargo test --workspace
--no-fail-fast`: 1119 passed, 0 failed, 31 ignored, 82 result lines (78 test programs), 481 s.

Static consistency:

- `knows_web`: 22 plugin programs define it, the 7 others get it from logwin (elasticsearch,
  loki) and queuewin (kafka, nats, queues, rabbitmq, rocketmq): 29 of 29.
- Every web test (24 files) reads the web run's notices and expects none.
- Writes that do not go through `Kept`: queuewin `lag.json` (only when watching), docker
  `projects.json` (the window's loop), ssh `tunnels.json` (`owns_window`), ics `cache/` (one file
  a calendar, written whole), the rest in tests. **Finding 1 (docs):** the design's table said
  "Saved files (all `Kept`)". Fixed: the table marks "window only" and "as before".

Every action run in a web run (#639: each action does something or answers a note). A program
outside the repository starts each plugin built for the web page, sealed off from the machine
(an empty PATH, a temporary home and working folder, empty settings), and runs each action of
its manifest with a made-up item (`ut-audit-none`). 166 actions in 29 plugins (167 before: the
web run lists no `up_h`): 37 notes, 5 tabs or opens, 1 copy, 123 errors, 0 answered with
nothing; every hello echoed `startedFor: "web"`. The 123 errors each say what is wrong (no such
container, put the cursor on …, not on PATH). Three did not:

- **Finding 2 (code):** files `c` and `m` answered "Copying (1)" and did the work on a thread
  that tells its result only when watching: on the web page a copy's result, or its failure, was
  never seen. Fixed: a run that does not watch waits for the result within the action's time and
  answers it (a failure as an error). Test `a_run_for_the_web_page_answers_what_it_did_when_done`;
  the mutation "never wait" fails it.
- **Finding 3 (code):** files `x` on a file that is not there said "IO error" (opener's words,
  the cause dropped); `d` said "Error during a `trash` operation: Os { code: -2147024894,
  description: … }". Both now say "It is not there any more: <name>"; an open that fails
  otherwise says its cause; a trash the system refuses says the system's description. The same
  test; the mutations "no check" for open and for trash fail it.

Same kind elsewhere: `anyhow!("{error}")` of another crate's error is in checks (rustls), gsc (its
own strings) and kit http (ureq): their words carry the cause; only opener's and trash's did not.
Background work an action starts, in all 29: docker answers when done; discovery and mcp probes,
files find and db statements put their results in rows the page reads again. Notices a web run
can still send (status, `view/changed` in unwatched paths): serve forwards those two and drops
`badge` and `notify` (UnifyTerm's design), so none is lost or wrong; the design does not promise
silence.

The wait's cost: the kit answers one request at a time, so while a web run waits for a copy (at
most the action's time, 50 s), its other requests wait too. The window's synchronous actions
(docker's, for one) already do the same; the answer still comes within UnifyTerm's minute.

## Round 2: broken saved files, and the three systems (commit 16f9b92)

- Windows: clippy clean; 1120 passed, 0 failed, 31 ignored, 82 result lines.
- Linux (WSL, a fresh clone): 82 suites, 1119 passed, 0 failed, 414 s (one test is Windows'
  only).
- Mac (aarch64, a pane of its own): clippy clean; 82 suites, 1118 passed, 0 failed, 636 s.

Broken saved files: the audit program again, each plugin's folder first filled with the 26 file
names the plugins keep (`added.json` … `calls.json`), each holding `{not json`; then each view
listed (`rows/list`, `items/list`, `events/list`, `sources/list`) and each action run. 29
plugins, 94 lists and 166 actions: no plugin ended, none failed to answer, none answered with
nothing. The 166 actions' answers are the same, word for word, as with no files (a broken file is
read as an empty one). The 15 lists that failed say a program is missing (aws, cf, git, gh,
lark-cli) or what to choose first (jobs `job_runs`, telegram's account).

No finding: clean round 1 of 3.

## Round 3: errors, shared files at once, the same answers again (commit 97dbb28)

- Windows: clippy clean; 1110 passed, 10 failed, 31 ignored. The 10 are all of procs' tests that
  start a run, each "the plugin did not answer … within 10s" (rows/list, stats/get, tool/call);
  none is a wrong value. Not the code (evidence): procs has not changed since round 2, where all
  passed; run again alone with no change, all 39 of procs pass (13 s). Inferred, not proven:
  while the workspace ran, a `cargo` and a `rustc` this work did not start were building (the
  other two maintainers build on this machine), and a probe below ran for 5 s beside it. The
  round counts; only procs was run again.
- Mac: clippy clean; 82 suites, 1118 passed, 0 failed, 438 s.
- Linux: 82 suites, 1119 passed, 0 failed, 415 s.

Two runs writing one file at once (kit `Kept`): a run tells another's write by the file's time and
length, and on Linux and the Mac also its inode; on Windows only time and length. Two writes of
the same length within one tick of the file system's clock would then look unchanged. Probe (a
test written for this, run, then taken out; not committed): two `Kept` on one file, each writing
in turn a value of the same length, 500 times: the other run read every one (0 missed). A
PowerShell loop writing and renaming 200 pairs: 0 pairs with the same time. NTFS's time is fine
enough here.

Errors that could leave a run stuck: the flags that say work is under way (feishu `asked.running`,
calendar `reading`, github board `reading`, discovery, mcp and ssh `probing`) are cleared when the
work ends with or without an error; only a panic on that thread would leave one set, as before
this batch.

Same answers again: the audit program run three times over all 29 plugins: 259 lines each, the
same byte for byte (temporary folder names and procs' live counts of this machine's processes
and sockets aside), SHA-256 `68679dfe37ed68c5…`.

No finding: clean round 2 of 3.

## Round 4: through the real `ut plugin serve` (not counted: 1 finding; the count starts again)

UnifyTerm 0.41.0 (local build 4ce7d8e) serves plugins to the web page. The audit program starts
`ut plugin serve` with a settings file naming all 29 builds and a data folder of its own, says
`hello` (`bridge 1, ut 0.41.0, protocol 1`), starts each plugin and reads its first table or
inbox. This machine's own programs and accounts are used, so only reads are made (no action).
All 29 are `running` (none `outdated`); 25 reads answered; cloudflare says cf is not on PATH,
telegram that no account is added, ics has no table or inbox (an agenda).

- **Finding 4 (code, structural):** aws's `rows/list machines` was not answered within serve's
  10 s. A web run read every shown profile in full before it answered (each call up to 30 s), as
  the agents' run does; serve then takes the plugin for stuck and starts it again. The tests'
  fake programs answer at once, so none saw it. Every plugin whose read can take long has the
  same shape, so the kit answers for all of them: a web run's requests are done one at a time
  on a thread of their own; a read not answered within 8 s is answered "Still reading … the view
  reads again once it is read" and goes on; when it ends, the kit tells the view changed.
  Actions keep their minute; the window's and the agents' runs answer as before
  (`docs/design-web-mode.md`). Tests in kit `tests/web_answers.rs` (a slow read answered in
  8–10 s then told and kept; a quick one tells nothing; an action and a window's read wait as
  before), with an example plugin `slow_reader`. Mutations "no worker", "no late changed",
  "actions under the 8 s" each fail one.
  Through the real serve again: aws answered "还在读取…" in time, and serve forwarded
  `plugin/notice aws view/changed {"view":"machines"}` when its read ended; no other plugin told
  anything (the other 58 lines were serve's own `plugin/state`).

- **Finding 5 (code, from reading the fix):** the workspace unwinds on panic. Before, a panic
  in `answer` was on the main thread and ended the process; on the web run's thread it would
  only end that thread, and the run would answer "stopped answering" for ever, never started
  again by serve. Now a panic there ends the process with 101, as before. Test
  `a_panic_ends_a_web_run_as_it_ends_a_window_run`; the mutation "end the thread only" fails it.

After both: Windows clippy clean; `cargo test --workspace --no-fail-fast` (before finding 5's
fix, which touches only the kit) 1123 passed, 0 failed, 31 ignored, 83 result lines; the kit
after it, 4 of 4 in `web_answers`.

The check's own fault, found on the way: mutations of the kit run with `--test web_answers` left
the example program unbuilt, so the test ran the old example and all three "survived" (each run
19.04 s, as unmutated). Run with the whole package, which builds the example, all three fail.
Not a fault of the code; the mutations were run again that way.

## Round 5: errors, resources, threads (commit e9117d8; not counted: 1 failure not proven outside the code)

- Windows: clippy clean; 1123 passed, 1 failed, 31 ignored, 83 result lines, 472 s. The failure:
  docker `docker_events_ends_with_it`, "docker events ended with the plugin" (the pretend
  `docker events` was still listed 5 s after `shutdown`). A window's run: the kit's change does
  not touch its path (`web` is none there; answers, `shutdown` and `stop` as before), and docker
  has not changed since round 2. Run alone 5 times with no change: 5 of 5 pass (0.84–0.91 s).
- Likely cause (inferred, not proven): the test asked "does process <id> run" with `tasklist` by
  id alone. Windows gives an ended process's id to another soon, and this test starts `tasklist`
  every 100 ms beside the workspace's other tests. The same in mcp's test, worse: it took any
  line holding the id's digits, and its clean-up ran `taskkill /F /PID <id>` on whatever held
  the id. Since the cause is not proven, the round is not counted.
- Fixed in the tests, once for both: testkit `process::runs(pid, program)` counts a process on
  Windows only when its id and its program's name both match (`tasklist /FO CSV`, read by
  field, whatever the system's language); `process::end` ends it only then. Linux and macOS
  keep `kill -0` (ids come round again only after many thousands). Tests in testkit (this
  program counts; its id under another name does not; an ended one does not); the mutation
  "any name" fails one. docker 24 and mcp 30 tests pass with it, the "it runs while …" checks
  included.
- Input closed during a long read (real `ut plugin serve` 0.41.0, aws only, this machine's aws
  CLI): `hello`, `plugin/start aws`, `rows/list machines`, input closed 3 s later while the read
  ran (1 aws plugin process then). serve ended in 5.1 s; 1 s and 10 s later: 0 aws plugin
  processes, 0 aws CLI processes. (The probe's first two tries were its own mistakes: a `client`
  given as a string, refused by serve; seen in its answers and fixed.)

## Round 6: deadlines in layers (commit 7a52e40; not counted: 1 finding)

- Windows: clippy clean; 1127 passed, 0 failed, 31 ignored, 83 result lines, 454 s.
- Mac, round 5's commit (e9117d8), for reference: 1120 passed, 2 failed (procs
  `the_processes_are_a_table_the_busiest_first`, `unifyterm_0_16_charts_the_machine_and_a_process_beside_it`:
  each "process <id> not in the table" for its first `busy` spin, both started at once, 20 s).
  Window runs, procs unchanged since round 2. Run alone 3 times at the same build: 3 of 3
  pass. Cause not known; watched in the next rounds.
- **Finding 6 (code, the kit's deadline):** plugins bound their own asked reads by
  `ASKED_WITHIN` (8 s: docker `read_now`, github `board_read`, logwin `read_all`, temporal,
  queuewin, feishu, aws tools) and then answer in their own words (what was read, or a clear
  "did not answer within 8 s"). The kit's web deadline was the same 8 s and starts first, so on
  the web page such a read was always answered "still reading" instead. Now 9 s: after the
  plugins' 8 s, before serve's 10 s; the kit fails to build if the order breaks. logwin,
  queuewin and temporal kept copies of the 8 s; they take the kit's now. Test
  `a_read_the_plugin_bounds_by_asked_within_answers_in_its_own_words` (8.3 s answers the
  plugin's rows); the mutation "8 s again" fails it.
- Linux was started and stopped once the finding was known.

## Round 7: the page's view of a long read, end to end (commit 03fde75; not counted: 1 finding)

- Windows: clippy clean; 1128 passed, 0 failed, 31 ignored, 83 result lines, 446 s.
- Linux: 83 suites, 1126 passed, 0 failed, 431 s.
- Mac, round 6's commit (7a52e40), for reference: clippy clean; 1124 passed, 0 failed, 425 s
  (procs' two tests of round 5 passed).
- Real serve again: 29 running, 25 reads answered, aws "still reading" in time and
  `view/changed` when read, as in round 4. The audit program now also reads again each view told
  changed, as the page does.
- **Finding 7 (code, design):** that read again, 60 s after the first, said "still reading"
  again. Timed with aws's agents' run (no kit deadline) on this machine's account: the first read
  22 s, the next two 1 ms each. aws stamps a read at its start and reads again after its refresh
  (60 s), so a read 60 s on reads in full again; on the page, the machines table would turn into
  an error for 22 s each minute. The kit answered an error where it had what was read. Now the
  kit keeps each read's last answer (`…/list`, `…/get`, by method and parameters) and gives it
  when a read of the same takes longer than 9 s; a late answer replaces it when it comes; a
  request that is not a read (`log/open`, `sources/add`, `tool/call`), or a read never answered
  before, is answered "Still working on it …". Tests
  `a_read_asked_again_and_slow_is_answered_what_it_read_before_then_told` and
  `what_is_not_a_read_is_never_answered_from_before`; the mutations "every request replayed",
  "never replayed" and "late answer not kept" each fail one. Through the real serve: the read
  again after `view/changed` answered 3 rows.

## Round 8: resources and order in the kept answers (commit 5d33760; not counted: 1 finding)

The runs were started and stopped when reading the new code found:

- **Finding 8 (code, round 7's fix):** (a) every read's answer was kept, one per method and
  parameters, for as long as the run lives: each query typed on the page added one, and serve
  keeps a plugin for days. (b) A slow read's late answer was kept by a thread of its own, a
  quick newer one by the main thread; the late one could be kept second and take the newer
  one's place. Now only the plugin's thread keeps answers, in the order it gives them, and at
  most 32 (the one answered longest ago let go first). Test
  `a_web_run_keeps_the_last_answers_of_the_reads_asked_last` (33 kept: the first let go; one
  answered again moves to the end; `log/open` and `action/run` have no key); the mutations
  "no cap", "not moved to the end" and "the plugin's thread keeps nothing" each fail a test.

## Round 9: three systems, and the claims about the new answers (commit f0a4df6)

- Windows: clippy clean; 1131 passed, 0 failed, 31 ignored, 83 result lines, 483 s.
- Mac: clippy clean; 83 suites, 1128 passed, 0 failed, 479 s (procs' two tests of round 5 passed
  again).
- Linux: 83 suites, 1129 passed, 0 failed, 413 s.
- Claims against the code: the design's section on long reads, the kit's doc comments, the test
  and example headers say 9 s, 32 answers, "Still working on it", reads by `…/list` and `…/get`,
  as the code does; "still reading" (the old words) is nowhere else in the repository. Every
  read the protocol has carries `view` (`docs/plugin-schema.json`: each `…/list` and `…/get`
  requires it), so a late answer always tells its view. Each new constant is read
  (`HOST_WAITS` by the build-time check, `WEB_ANSWER_WITHIN` and `LAST_ANSWERS_KEPT` by code and
  tests).

No finding: clean round 1 of 3.

## Round 10: many requests at once, odd parameters (commit 67a1037; not counted: 1 finding)

- Probe (the kit's example plugin, a web run): one read of 9.5 s, then 20 reads at once behind
  it, then `rows/list` with `{}`, with `null`, and `stats/get` with `"view": 42`. All 24
  answered, the odd ones as the plugin says (`no method stats/get`); none ended the run.
- **Finding 9 (code, structural):** the 20 reads were answered 9.5 s after they were sent: in
  time only because the read before took 9.5 s. The kit's main thread waited for one request at
  a time and counted each one's 9 s from when it took it up, not from when it came: two slow
  reads in a row would answer the second about 18 s after it was sent, and a read behind an
  action's minute later still, past serve's 10 s (serve then starts the plugin again). Now in a
  web run the main thread only reads requests; each is answered from a thread of its own, its
  time counted from when it came (the plugin still answers one at a time). Tests
  `requests_behind_slow_ones_are_each_answered_within_the_page_s_wait` (two 9.5 s reads and a
  quick one, each answered within 10 s) and `a_read_behind_an_action_is_answered_within_the_page_s_wait`
  (a read behind a 12 s action: within 10 s; the action its own 12 s); the mutation "take waits
  for its thread" fails both. Probe again: the 24 answered within 9.03 s.
- Seen, not changed: each request the kit answered for tells its view changed when the plugin's
  answer comes, so the 21 gave 21 `view/changed`. Only after a slow read, and a read again is
  quick then; the page may ask fewer times than this probe does.

## Round 11: the same answers again, and the real serve (commit 5672339)

- Windows: clippy clean; 1133 passed, 0 failed, 31 ignored, 83 result lines, 452 s.
- Mac: clippy clean; 83 suites, 1130 passed, 0 failed, 457 s.
- Linux: 83 suites, 1131 passed, 0 failed, 401 s.
- The sealed audit (166 actions, every view read) three times: 262 lines each; runs 2 and 3 the
  same byte for byte; run 1 differs only in tailscale's tailnet counts (33 devices then 34: one
  joined; tailscale reads its local service, PATH or not). Against round 2's run, before any
  change to the kit: 248 of 250 lines the same word for word (procs and tailscale, this
  machine's live counts, aside); the 2 others are syslog's counts of this machine's event log,
  grown in two hours (152 errors then 163).
- The real serve (0.41.0) with the final kit: 29 running, 25 reads answered; aws "Still working
  on it" in time, `view/changed` when read, the read again answered 3 rows; no other plugin told
  anything. Input closed during aws's read: serve ended in 6.1 s (it waits for the call under
  way, which the kit answers 9 s after it came); 1 s and 10 s later no aws plugin and no aws CLI
  process.

No finding: clean round 1 of 3.

## Round 12: every entry point (commit d97d138)

- Windows: clippy clean; 1133 passed, 0 failed, 31 ignored, 83 result lines, 401 s.
- Mac: clippy clean; 83 suites, 1130 passed, 0 failed, 383 s.
- Linux: 83 suites, 1130 passed, 1 failed, 402 s: cloudflare
  `the_token_is_tried_kept_by_its_secret_s_name_and_brings_the_numbers`, "5 hours" where 6 or 7
  were expected for the chart's last 6 h. Not the code (evidence from the data itself): the
  fake world's hours end at 22:00 (its "this hour", made when the world was), and five points
  at or after `now − 6 h` can only come when the test asked at 23:00 or later; the run began at
  22:58:13. The plugin gave every point after `from`, as it should; the test took its
  expectation from the clock at another moment than the world. Fixed in the test: the expected
  count is the day's own points at or after `from` (and still 5 to 7); a plugin that ignored
  `from` would give 24 and fail. The round counts; the test runs again in round 13 on all
  three.
- Reading for main-thread assumptions, now that a web run's `answer` runs off the main thread:
  no plugin uses thread-locals, standard input or `process::exit`. In the kit: every web request
  is answered exactly once (by its own thread, or refused when the plugin's thread is gone);
  requests before `initialize`, a second `initialize` and `shutdown` keep the main thread's
  path; `view/changed` is written after its request's answer by the same thread.

No finding in the code: clean round 2 of 3.

## Every action on the web page (#639)

Each action of each plugin's manifest, run in a web run (`startedFor: "web"`) sealed off from
this machine: an empty PATH, a temporary home and working folder (`<temp>` below), empty
settings, a made-up item `ut-audit-none` where the action takes one. Commit 5672339 (the kit
of round 11). 166 actions in 29 plugins: 35 notes, 5 tabs or opens, 1 copy, 125 errors; none
answered with nothing. The errors say what is missing (a program not on PATH, a container or
connection not there, put the cursor on …): what an action says when what it needs is not there.
Each plugin's tests run its actions on its fake world, where they do their work. The audit program cuts each text at 60 characters.

| plugin | action | key | on | answer | text |
|---|---|---|---|---|---|
| aws | start | u | item | error | Put the cursor on a machine |
| aws | stop | x | item | error | Put the cursor on a machine |
| aws | reboot | r | item | error | Put the cursor on a machine |
| aws | shell | e | item | error | Put the cursor on a machine |
| aws | logs | l | item | error | Put the cursor on a function |
| aws | show | w | item | error | It is no longer there: read again (R) |
| aws | login | l | item | error | It is no longer there: read again (R) |
| aws | console | T | item | error | This row has no page in the console |
| aws | refresh | R | view | note | Reading again |
| checks | check_now | c | item | error | Put the cursor on a check |
| checks | open | T | item | error | Put the cursor on a check |
| checks | check_all | R | view | note | Checking 0 |
| checks | read_domains | R | view | note | Reading 0 domains |
| cloudflare | dns | d | item | error | Put the cursor on a zone |
| cloudflare | logs | l | item | error | Put the cursor on a Worker |
| cloudflare | show | w | item | error | Put the cursor on an account |
| cloudflare | login | l | item | error | cf (Cloudflare's CLI) is not on PATH: install it (npm install --global cf) or set cf in the settings |
| cloudflare | dashboard | T | item | error | UnifyTerm refused host/open: not in this audit |
| cloudflare | refresh | R | view | note | Reading again |
| db | preview | v | item | error | Not a table: move to a table or a view |
| db | filter | V | item | error | Not a table: move to a table or a view |
| db | count | c | item | error | Not a table: move to a table or a view |
| db | query | r | view | error | No connection named |
| db | again | a | item | error | That row is gone |
| db | writes | w | item | error | No connection named ut-audit-none |
| db | terminal | T | item | error | No connection named ut-audit-none |
| db | refresh | R | view | note | Reading the connections again |
| discovery | probe | p | item | error | Probing needs grpcurl (https://github.com/fullstorydev/grpcurl): put it on PATH, or name it in the setting grp |
| discovery | versions | v | item | error | v shows the versions of a config: move to one first |
| discovery | refresh | R | view | note | Reading the registries again |
| docker | logs | l | item | error | no such container: ut-audit-none |
| docker | exec | e | item | error | no such container: ut-audit-none |
| docker | restart | r | item | error | no such container: ut-audit-none |
| docker | stop | x | item | error | no such container: ut-audit-none |
| docker | start | u | item | error | no such container: ut-audit-none |
| docker | refresh | R | view | error | docker is not on PATH: install it or set docker in the settings |
| docker | cpu_chart | c | item | error | no such container: ut-audit-none |
| docker | memory_chart | m | item | error | no such container: ut-audit-none |
| docker | timeline_logs | v | item | error | no such container: ut-audit-none |
| elasticsearch | search_here | n | item | error | Put the cursor on a row that can be searched |
| elasticsearch | search | e | view | error | A target is needed |
| elasticsearch | follow | p | view | tab/open | {"open":{"item":"live","view":"live"}} |
| elasticsearch | around | c | item | error | Put the cursor on a hit |
| elasticsearch | again | r | item | error | Put the cursor on a search |
| elasticsearch | keep | w | item | error | Put the cursor on a search |
| elasticsearch | forget | x | item | error | Put the cursor on a search |
| elasticsearch | open_ui | T | item | error | Put the cursor on a row that can be searched |
| elasticsearch | refresh | R | view | note | Reading again |
| feishu | reply | r | thread | error | "ut-audit-none" is not a chat id (oc_…) |
| feishu | refresh | R | view | note | Refreshing |
| files | enter | l | item | error | Not a folder: x opens it, e edits it |
| files | up | - | view | tab/open | {"open":{"item":"<temp>\\home","view":"files"}} |
| files | hidden | . | view | note | Hidden entries shown |
| files | edit | i | view | error | The folder changed: press i again |
| files | sync | = | view | error | No changes waiting: i edits the folder |
| files | open | x | item | error | It is not there any more: ut-audit-none |
| files | editor | e | item | tab/open | {"tab":{"command":["notepad","ut-audit-none"],"title":"ut-audit-none"}} |
| files | terminal | T | view | error | No shell found: set shell in the settings: powershell is not on PATH: install it or set shell in the settings |
| files | copy | c | item | error | Copied: 0 → <temp>\ · ut-audit-none: 系统找不到指定的文件。 (os error 2) |
| files | move | m | item | error | Moved: 0 → <temp>\ · ut-audit-none: 系统找不到指定的文件。 (os error 2) |
| files | trash | d | item | error | It is not there any more: ut-audit-none |
| files | path | p | item | copy | ut-audit-none |
| files | give | y | item | note | Agents are given files in UnifyTerm's window on the computer: give them there |
| files | find | w | view | error | Write what to find |
| files | place_open | l | item | error | Not a folder: ut-audit-none |
| files | place_add | a | view | note | Place added: <temp> |
| files | place_remove | x | item | error | Only a place you added is removed |
| files | found_open | l | item | error | Not a folder: |
| git | changes | d | item | error | No such repository: ut-audit-none |
| git | web | w | item | error | No such repository: ut-audit-none |
| git | fetch | u | item | error | git is not on PATH: install it or set git in the settings |
| git | refresh | R | view | error | git is not on PATH: install it or set git in the settings |
| github | comment | C | thread | error | no notification "ut-audit-none" |
| github | approve | a | thread | error | no notification "ut-audit-none" |
| github | rerun | r | item | error | no notification "ut-audit-none" |
| github | open | o | item | error | no notification "ut-audit-none" |
| github | refresh | R | view | note | Refreshing |
| github | actions | A | item | error | no notification "ut-audit-none" |
| github | open_run | w | item | error | no run "ut-audit-none" |
| github | rerun_run | r | item | error | No such run: ut-audit-none |
| github | run_page | w | item | error | No such run: ut-audit-none |
| gsc | read | R | view | note | Reading Search Console |
| gsc | open | T | item | error | On a property, search, page or sitemap |
| gsc | inspect | i | item | error | On a page |
| ics | refresh | R | view | note | Reading the calendars again |
| ics | add | a | view | error | Give it a name |
| jobs | run | r | item | error | Choose a job |
| jobs | runs | L | item | error | Choose a job |
| jobs | page | T | item | error | It is no longer there: read again |
| jobs | refresh | R | view | note | Reading again |
| kafka | peek | p | item | error | Put the cursor on a topic or a queue |
| kafka | readers | c | item | error | Put the cursor on a topic or a queue |
| kafka | terminal | T | item | error | No connection ut-audit-none |
| kafka | refresh | R | view | note | Reading again |
| loki | search_here | n | item | error | Put the cursor on a row that can be searched |
| loki | search | e | view | error | A target is needed |
| loki | follow | p | view | tab/open | {"open":{"item":"live","view":"live"}} |
| loki | around | c | item | error | Put the cursor on a hit |
| loki | again | r | item | error | Put the cursor on a search |
| loki | keep | w | item | error | Put the cursor on a search |
| loki | forget | x | item | error | Put the cursor on a search |
| loki | open_ui | T | item | error | Put the cursor on a row that can be searched |
| loki | refresh | R | view | note | Reading again |
| mcp | probe | p | item | error | No such server: ut-audit-none |
| mcp | probe_all | P | view | note | No server can be probed |
| mcp | refresh | R | view | note | The agents' files are read again |
| mcp | calls | c | item | error | No such server: ut-audit-none |
| nats | peek | p | item | error | Put the cursor on a topic or a queue |
| nats | readers | c | item | error | Put the cursor on a topic or a queue |
| nats | terminal | T | item | error | No connection ut-audit-none |
| nats | refresh | R | view | note | Reading again |
| procs | end | x | item | error | 1 did not end: ut-audit-none: that process is gone |
| procs | force | X | item | error | 1 did not end: ut-audit-none: that process is gone |
| procs | cpu_chart | c | item | error | that process is gone |
| procs | memory_chart | m | item | error | that process is gone |
| queues | peek | p | item | error | Put the cursor on a topic or a queue |
| queues | peek_requeue | P | item | error | Put the cursor on a topic or a queue |
| queues | readers | c | item | error | Put the cursor on a topic or a queue |
| queues | terminal | T | item | error | No connection ut-audit-none |
| queues | refresh | R | view | note | Reading again |
| rabbitmq | peek_requeue | P | item | error | Put the cursor on a topic or a queue |
| rabbitmq | readers | c | item | error | Put the cursor on a topic or a queue |
| rabbitmq | terminal | T | item | error | No connection ut-audit-none |
| rabbitmq | refresh | R | view | note | Reading again |
| rocketmq | peek | p | item | error | Put the cursor on a topic or a queue |
| rocketmq | readers | c | item | error | Put the cursor on a topic or a queue |
| rocketmq | terminal | T | item | error | No connection ut-audit-none |
| rocketmq | refresh | R | view | note | Reading again |
| rss | open | o | item | error | no article "ut-audit-none" |
| rss | toggle_read | m | item | error | no article "ut-audit-none" |
| rss | star | s | item | error | no article "ut-audit-none" |
| rss | read_all | A | view | note | All read |
| rss | refresh | R | view | note | Refreshing |
| rss | add | a | view | error | That is no web address: it begins with http:// or https:// |
| ssh | connect | c | item | error | no such host in the config |
| ssh | probe | p | item | error | no such host in the config |
| ssh | probe_all | P | view | note | probing every host (0) |
| ssh | quick | C | view | error | write it as user@host:port, host:port or host |
| ssh | start | u | item | note | A tunnel runs in UnifyTerm's window on the computer: start or stop it there |
| ssh | stop | x | item | note | A tunnel runs in UnifyTerm's window on the computer: start or stop it there |
| ssh | refresh | R | view | note | reading the config again |
| syslog | log | l | item | error | Put the cursor on a source or an error |
| syslog | search | e | view | tab/open | {"open":{"item":"q\u001f0","view":"log"}} |
| syslog | refresh | R | view | note | Reading again |
| tailscale | ping | p | item | error | No such machine: ut-audit-none |
| tailscale | ssh | c | item | error | No such machine: ut-audit-none |
| tailscale | web | w | item | error | No such machine: ut-audit-none |
| tailscale | refresh | R | view | note | Reading again… |
| telegram | reply | r | thread | error | No account: a in the view Account adds yours |
| telegram | answer | a | message | error | No account: a in the view Account adds yours |
| telegram | mark_read | m | item | error | No account: a in the view Account adds yours |
| telegram | refresh | R | view | error | No account: a in the view Account adds yours |
| telegram | code | c | item | note | Signing in and the account are done in UnifyTerm's window on the computer: do it there |
| telegram | password | p | item | note | Signing in and the account are done in UnifyTerm's window on the computer: do it there |
| telegram | preview | p | message | error | No account: a in the view Account adds yours |
| temporal | signal | i | item | error | no workflow "ut-audit-none" |
| temporal | cancel | c | item | error | no workflow "ut-audit-none" |
| temporal | terminate | X | item | error | no workflow "ut-audit-none" |
| temporal | web | w | item | error | no workflow "ut-audit-none" |
| temporal | timeline | t | item | error | no workflow "ut-audit-none" |
| temporal | writes | W | item | error | No such connection: ut-audit-none |
| temporal | refresh | R | view | note | Reading again |
| updates | upgrade | u | item | error | On a package: U upgrades all of a manager |
| updates | upgrade_all | U | item | error | No such package in the last check |
| updates | hold | i | item | error | On a package: U upgrades all of a manager |
| updates | refresh | R | view | note | Checked every manager |

## CI on main (commit 066dab3): one change not read (fixed)

- Windows CI: `kept::tests::two_runs_changing_in_turn_keep_both_changes` failed: the web run's
  copy still had `"window": 1` after the window wrote `"window": 2`. Linux and macOS passed.
- Cause, in the design of the shared save: `Kept` read the file again only when its time,
  length or number changed. On Windows the number was 0, the clock of the file system ticks
  every 15.6 ms, and `1` to `2` keeps the length: two writes within one tick looked the same.
  Elsewhere a number reused within one tick does the same. The assumption ("unchanged
  metadata, unchanged file") does not hold anywhere.
- Fixed at that one place, which all 17 plugins' shared saves use: no copy is kept, every read
  reads the file (a few KB, once per request; writes are renames, so a read never sees half).
- Checked: a new test writes the same length in place and puts the time back; it fails on the
  old code (`{"a": 1}`) and passes now. The `kept` tests passed 30 runs of 30. The web, run,
  agents and saved-file tests of the 24 packages that use it: 199 passed, 0 failed (277 s).
  Clippy clean on the workspace.
