# Acceptance: aws 0.1.0

The new plugin `aws` (EC2 machines, CloudWatch alarms, Lambda functions over the person's AWS CLI
profiles). Design: `docs/design-aws.md` (approved 2026-12-11). Released after three clean rounds
in a row.

Rules: each round reads the code from another angle and runs the tests; a fault in the code or
the docs restarts the count; a fault in a test's expectation, the test harness or the
environment does not, with the evidence written here. Machines: Windows 11 (this one, aws-cli
2.36.14), Linux (WSL Ubuntu 26.04, aws-cli 2.31.35), the Mac (macOS, aarch64; no made-up AWS
there, so its real-CLI test stays ignored). Every account, name and key in tests and here is
made up.

## The made-up AWS

moto (`motoserver/moto`, one docker image), run in WSL's own docker on port 45200 (the local
Docker Desktop engine's port forwarding gave empty replies). Reached through a temporary
`AWS_CONFIG_FILE` whose profile `moto` has `endpoint_url` pointing at it, and a temporary
`AWS_SHARED_CREDENTIALS_FILE` with made-up keys: the person's `~/.aws` is never read or written
(`tests/real.rs` checks the two variables point elsewhere). Seeded with three machines, the alarms
`api-cpu-high` (set to ALARM) and `orders-errors`, the functions `orders` and `thumbnails` (with a
made-up secret in an environment variable), log events of `orders`, and metrics. The JSON the real
CLI printed for each read was kept and the fake (`examples/fake_aws.rs`) answers in the same
shapes (local times with an offset; Lambda's `+0000` times; `NextToken` when cut).

`tests/real.rs` (ignored; run with `--include-ignored` and the two variables, plus
`UT_AWS_MADE_UP=1` to stop and start a machine): the real CLI reads machines, the ringing alarm's
details, the function's details with its last hour's logs and no secret value; stops a machine
and starts it again; the agents' `logs` tool reads `filter-log-events`.

## Before the rounds (found while building, fixed)

- Alarms were in AWS's order; the design and the catalog say ringing first. Now sorted in
  `model::alarms` (ringing, then without data, then the rest, each in AWS's order); unit and
  plugin tests check an order that differs from AWS's.
- `read_all` let go of the rows of profiles shown while it read (it kept only those shown when it
  began): a profile shown during a read lost its rows until the next one. Now it keeps those shown
  when it ends.
- `docs/design-aws.md` §8 named files that do not exist and LocalStack; it now says what was
  built and checked (moto). §2 and §3 now list the sign-ins the code knows (SSO, role, process,
  keys).
- Tests added for paths no test reached: the proxy and the CLI's environment (`HTTPS_PROXY` for an
  http proxy only, no pager, no prompt), the shown profiles kept for the next start, a log that
  ends with AWS's words, an agent naming the place of a function in two, `regions = "all"`, a slow
  CLI (details answer within their 7 s, what was read shown).
- Test-only faults: `"i-0worker".contains("work")` and `contains("i-0work")` made two waits pass
  or fail on the wrong rows; ids are now compared whole. `cargo test --test plugin` does not
  rebuild the fake (an example): the package is always tested whole.

## Round 1: code correctness (error paths, resources, threads) — clean

Read: the log follower (`open_log`, `tell_lines`, `close_log`), `Plugin::stop` (ends every
followed `aws logs tail` when UnifyTerm says `shutdown` or closes standard input, as docker's
does), `read_again` against `read_profile` (the count is bumped under the `known` lock that a read
writes under, so a stale read drops its rows), `said` and `trouble` (every error shown passes
`hide_keys`, then one line, then 300 characters), the `logs` tool's no-function / two-places /
missing-group paths. No fault in the code.

Tests (commit 3c80c31; the Mac rerun on f414bb0):

| Machine | fmt | clippy -D warnings | aws unit | aws plugin | real CLI on moto | xtask |
|---|---|---|---|---|---|---|
| Windows | 0 | 0 findings | 15 ok | 17 ok (8.3 s) | 1 ok (16.7 s) | 14 ok |
| Linux | 0 | 0 findings | 15 ok | 17 ok (7.3 s) | 1 ok (9.1 s) | 14 ok |
| Mac | 0 | 0 findings | 15 ok | 16 ok, 1 failed; then 17 ok | ignored (no moto there) | 14 ok |

The Mac failure was the test harness, not the code: in
`start_stop_and_reboot_go_to_each_machine_s_profile_and_region_once` the `reboot` action returned
its note (its `expect` passed, so the fake ran and answered), yet `calls.jsonl` had no line for
it. The fake wrote each line with `writeln!` (several writes) while the plugin's reads ran other
fakes at once; a line cut by another's is not read back (inference: the temporary folder was gone,
the log could not be read). Every other fake in the repository already writes a line in one
`write_all`; the aws fake now does too, and the world it rewrites (and the tests' `set_world`) is
written beside and moved into place, so a call never reads half of one. After: the Mac 17 ok, the
test alone 10 of 10; Windows 17 ok, Linux 17 ok + real 1 ok.

## Round 2: boundaries and degenerate input — faults found, count restarts

Faults in the code:

1. `w` on the last profile shown saved an empty list; `shown()` then fell back to `default` (it
   fell back only when nothing was kept), so the note said "hidden" and the profile stayed shown.
2. A kept list naming only profiles no longer listed (renamed in the CLI's files) showed nothing,
   and the status line said "No AWS profiles".

One rule now: shown = kept ∩ listed, and when that is empty, `AWS_PROFILE`'s, else `default`, else
the first; `w` refuses to hide the last one shown and says so. Test
`one_profile_stays_shown` (both cases; each fails on the old code: the hide succeeded, the count
was 0). README says one always stays shown.

Hardened: the console's host is built from the region; a region not in AWS's form
(`evil.example/x`, empty) now opens nothing (unit test). Added test: no profiles at all (the status
line says what to run; every view empty, counts 0).

Read without a fault: an empty runtime (container-image functions) is no old runtime; 250
functions a `get-metric-data` call is AWS's 500 queries; a corrupt `shown.json` reads as none
(kit's `state::load`); a failing `configure list-profiles` is said on every view.

Windows after the fixes: aws unit 15 ok, plugin 19 ok, clippy 0.

## Round 3: logic and invariants — clean (1 of 3)

Invariants read at every entry:

- Agents change nothing: `answer` refuses `action/run` and `log/*` in a run for agents before any
  method; the one tool reads; such a run writes no file (the agents test checks `shown.json` is
  never made).
- No environment variable's value leaves the plugin: `model::functions` keeps the names only; rows,
  details and the tool are built from that.
- Every error shown went through `trouble_of` or `said`: key ids cut (`hide_keys`), one line, at
  most 300 characters.
- Text others wrote reaches a row or the details through `one_line` (tags, names, alarm reasons,
  history summaries, layers, log events in the details; 20 uses). Followed log lines go to the log
  view as they are: UnifyTerm's log component keeps ANSI colors and drops every other control
  sequence (UnifyTerm's `docs/plan-plugins.md`, `log/lines`), as docker's lines do.
- Changes ask first: `u`, `x`, `r` carry `confirm`; `e` and `l` open tabs the person sees.

A name only (not a fault): the machine's alarms in its details were in a variable named
`ringing` (they are all its alarms); renamed. `main.rs` had been rewritten with CRLF by a script;
back to LF (git stores LF either way).

| Machine (6a3ebee) | fmt | clippy | unit | plugin | real CLI on moto | xtask |
|---|---|---|---|---|---|---|
| Windows | 0 | 0 | 15 ok | 19 ok (8.3 s) | 1 ok (15.2 s) | 14 ok |
| Linux | 0 | 0 | 15 ok | 19 ok (7.3 s) | 1 ok (8.6 s) | 14 ok |
| Mac | 0 | 0 | 15 ok | 19 ok (7.5 s) | ignored | 14 ok |

## Round 4: reproducibility — clean (2 of 3)

- No output is built by iterating a hash map (`HashMap` holds only the CPU cache and the open
  logs, looked up by key); rows follow the shown order, `known` is a `BTreeMap`, each list keeps
  AWS's order (alarms sorted stably).
- New test `the_same_world_reads_the_same_every_time`: two starts on one world, every view's rows
  and counts (with and without a filter), the numbers and a machine's details compared as text:
  equal.
- `ut plugin check` of the debug build twice, the `hello N ms` line masked: equal (1,954
  characters). The plugin suite 3 times more on Windows: 20 ok each.

| Machine (9babeb8) | fmt | clippy | unit | plugin | real CLI on moto | xtask |
|---|---|---|---|---|---|---|
| Windows | 0 | 0 | 15 ok | 20 ok, then 3 × 20 ok | 1 ok | 14 ok |
| Linux | 0 | 0 | 15 ok | 20 ok (7.3 s) | 1 ok (8.9 s) | 14 ok |
| Mac | 0 | 0 | 15 ok | 20 ok (7.9 s), then 3 of 3 | ignored | 14 ok |

## Round 5: the docs against the code — faults found, count restarts

1. README: "UnifyTerm 0.35.0 or later … `T` opening the console page through UnifyTerm". Opening
   an address (`host/open` with `url`) is UnifyTerm 0.11's (github uses it); what the plugin needs
   is 0.26 (the tree 0.25, the colors 0.26); the counts beside the filters are 0.32's and the
   half-width details 0.40's, both optional. README and the root table now say so.
2. README: the details of a machine and of a function listed fewer fields than are shown (state
   reason, platform; package type, architectures, last changed, description). Lists completed.
3. Design §4: "The tab's count: alarms ringing" was never sent. The window now tells `badge` for
   the alarms view after every read (test `the_alarms_tab_counts_those_ringing`: 1 at start, 0
   after the alarm turns OK and `R`). README says so.
4. Design §4: "`R` starts [the logs view] again": no such key on that view. The design now says
   UnifyTerm's log keys apply, `l` opens it again, and an ended follow says why.
5. Design: "Reads: when a view is first shown" (they start with the window), and "each change
   shows what, where and as whom" (the confirm is UnifyTerm's list of the machines marked; the
   note after names profile and region): reworded to what happens.

## Round 6: mechanisms alive, second pass — clean (1 of 3)

Each input changed, its output checked to change: the proxy (`HTTPS_PROXY` for an http proxy;
a SOCKS one leaves the environment's), `regions` (a named one adds a region row and its calls;
`"all"` asks `describe-regions`), the shown profiles (kept across a start), the locale (Chinese
words and filters), the filters and their counts, a world changed under a running plugin (`R`,
the badge), and, new, the chart's range: the CPU is read once for 3 hours and a 1-hour range
drops the 2-hour-old point (`the_cpu_chart_s_range_picks_its_points`, one `get-metric-data` for
both). Not changed by a test: `refresh_seconds` (its least is 30 s; read by `watch` and
`read_if_old`, the kit's `number` holds it to 30–3600) and `AWS_PROFILE` (the tests may not set
the environment; `shown()` reads it when nothing kept is listed).

| Machine (bed5877) | fmt | clippy | unit | plugin | real CLI on moto | xtask |
|---|---|---|---|---|---|---|
| Windows | 0 | 0 | 15 ok | 22 ok (8.5 s) | 1 ok (15.4 s) | 14 ok |
| Linux | 0 | 0 | 15 ok | 22 ok (7.3 s) | 1 ok (8.6 s) | 14 ok |
| Mac | 0 | 0 | 15 ok | 22 ok (7.6 s) | ignored | 14 ok |

## Round 7: resources at scale — a fault found, count restarts

Fault: `read_all` read every shown profile at once, each with 4 regions × 4 calls side by side,
and the profiles' config 4 × 5 calls at once: 10 profiles shown meant about 160 `aws` processes
(each a Python of about 50 MB) at the same moment. Now every background read takes a place in a
gate of 8 (`READS_AT_ONCE`, `Plugin::reading`): the profile list, `configure get`,
`describe-regions`, `sts`, the four lists and the functions' metrics. What the person asks
(details, actions, the shell check, the tool's logs) goes through `Plugin::aws` and does not wait
behind them, so its 7 s or 30 s bound is the call's own. A place is held for one call only (no
call is made while holding another), so the gate cannot deadlock; it is left on unwind too
(`Drop`).

Test `background_reads_run_eight_aws_at_most`: 7 profiles shown, each call slowed 300 ms; the fake
marks each running call in a folder and logs how many it saw: at most 8 (and at least 4: still side
by side). Mutation: with the gate at 1000, the same test saw 28 and failed. A harness fault found
on the way: the fake's `configure get` of a missing key left by `process::exit`, which runs no
`Drop`, so its mark stayed (counts climbed to 46); every exit now goes through `leave`.
README says at most 8 read at once.

## Round 8: code correctness of the new gate — clean (1 of 3)

Read `Gate`, `Pass`, `Reading`: a poisoned lock is taken over (`guard`, `into_inner`), the place is
left on every path including unwinding, each waiter is woken by one leaving (`notify_one`, one
place freed), a `Reading` lives for one call (the temporary of `self.reading()?.json(…)` ends with
its statement; the closures take it by value). No call path holds two places. The calls the person
makes are not gated: `alarm_history`, `log_events`, the shell's `ssm` check, the actions, the
console.

| Machine (9577366) | fmt | clippy | unit | plugin | real CLI on moto | xtask |
|---|---|---|---|---|---|---|
| Windows | 0 | 0 | 15 ok | 23 ok (8.8 s) | 1 ok (16.9 s) | 14 ok |
| Linux | 0 | 0 | 15 ok | 23 ok (7.3 s) | 1 ok (8.6 s) | 14 ok |
| Mac | 0 | 0 | 15 ok | 23 ok (8.3 s) | ignored | 14 ok |

## Round 9: boundaries, second pass — clean (2 of 3)

Read: `regions = "all"` when `describe-regions` is refused (the profile says that refusal: shown,
not hidden), the 20-region cut (the profile's own region is first, so kept), a profile with no
region and no `regions` (said, nothing read), names holding `{…}` (`fill` puts values in once),
long errors (300 characters), log events (500 read, the newest 200 kept). New test
`a_profile_without_a_region_says_how_to_set_one` (said; no `describe-instances` for it; with
`regions` set it is read there). Its first wait took "not read yet" for the answer: a fault of the
test, fixed.

The real-CLI test failed once on Windows: "Logs of the last hour: none". Not the code: moto's
log events were seeded the evening before, so none were in the last hour (the details read the
last hour by design; the agents' tool, asked for 1,440 minutes, still found them). The test now
writes a fresh event to `orders` first (only with `UT_AWS_MADE_UP`), then reads it back; it passed
on Windows (18.7 s) and Linux (10.1 s).

| Machine (125e8eb) | fmt | clippy | unit | plugin | real CLI on moto | xtask |
|---|---|---|---|---|---|---|
| Windows | 0 | 0 | 15 ok | 24 ok (8.5 s) | 1 ok (18.7 s) | 14 ok |
| Linux | 0 | 0 | 15 ok | 24 ok (7.3 s) | 1 ok (10.1 s) | 14 ok |
| Mac | 0 | 0 | 15 ok | 24 ok (8.2 s) | ignored | 14 ok |

## Round 10: declared but unread — a fault found, count restarts

Fault: `DAY_SECONDS` was declared and kept alive by `let _ = DAY_SECONDS;` while the functions'
query wrote `86_400` itself; `CPU_PERIOD` was a string parsed back into a number (with a second
`300` as the fallback). Both are numbers now and the queries use them; the CPU range test checks
the calls ask `"Period":300` and `"Period":86400`.

Read without a fault: all 137 words are used (`machine_states` through `Words::machine_state`);
every constant is read; the settings the README names (`regions`, `refresh_seconds`, `aws`,
`locale`) are each read (`locale` by the kit's `Hello`); the fake's switches (`slow`,
`tail-more`, `env.json`, `at-once.log`, `cut`, `failing`, `signed_out`) are each used by a test.
One was not: `refused` (every call of a profile refused), and the fake's header described it as a
list while the fake reads a key of the profile. The header now says what it reads, and the new
test `a_profile_aws_refuses_says_aws_s_words` uses it (the profile's row: `AccessDenied: …` with
the key id cut, red; the other profile read as ever).

## Round 11: the Chinese locale end to end — clean (1 of 3)

Every word a person or agent reads comes from `Words`, both languages side by side (the macro will
not build without both): views, columns, filters, numbers, states, notes, confirms, tool texts,
troubles. English literals left are the answers to requests UnifyTerm never makes (`no view`,
`no action`, `no numbers for`, `no chart`, `no tool`). Not the plugin's: the kit's own errors for
a program that cannot start or ends late are English in every plugin (reported before, to be
fixed in the kit for all). `words_in_chinese` drives a Chinese run: states, filters and counts,
the tool's refusal, the alarms' filter.

| Machine (f604662) | fmt | clippy | unit | plugin | real CLI on moto | xtask |
|---|---|---|---|---|---|---|
| Windows | 0 | 0 | 15 ok | 25 ok (8.5 s) | 1 ok (17.5 s) | 14 ok |
| Linux | 0 | 0 | 15 ok | 25 ok (7.3 s) | 1 ok (9.9 s) | 14 ok |
| Mac | 0 | 0 | 15 ok | 25 ok (8.4 s) | ignored | 14 ok |

## Round 12: privacy and safety — clean (2 of 3)

- `privacy-scan.ps1 -Base origin/main` over the branch's 18 changed files and its commit
  messages: one hit, a common English word in the root README's db row (a known false positive).
- The diff searched for local addresses, user and machine names: only `tailscale` in the
  workspace members (a plugin's name). The one key id in it is `AKIAIOSFODNN7EXAMPLE`, AWS's own
  documented example, used to check it is cut.
- The made-up secret of the tests (`made-up-secret-value`) is checked absent from every row,
  details and tool answer; moto's seeded one (`made-up-secret`) by the real-CLI test.
- Safety: `x`'s confirm says data on instance storage is lost; the real-CLI test refuses a
  config under the person's `~/.aws`, and stops a machine only with `UT_AWS_MADE_UP`.

| Machine (9791aec) | fmt | clippy | unit | plugin | real CLI on moto | xtask |
|---|---|---|---|---|---|---|
| Windows | 0 | 0 | 15 ok | 25 ok (8.8 s) | 1 ok (18.7 s) | 14 ok |
| Linux | 0 | 0 | 15 ok | 25 ok (7.3 s) | 1 ok (9.9 s) | 14 ok |
| Mac | 0 | 0 | 15 ok | 25 ok (10.7 s) | ignored | 14 ok |

## Round 13: the release path and the whole workspace — clean (3 of 3)

- `cargo xtask check --tag aws-v0.1.0`: plugin aws, version 0.1.0, package and program
  `unifyterm-aws`, notes `aws/docs/release-0.1.0.md`.
- The release build: `ut plugin check -- target\release\unifyterm-aws.exe` answers in 26 ms,
  icon A, accent yellow, nothing left out. The Linux target the release builds
  (`x86_64-unknown-linux-musl`) builds static (`static-pie linked`).
- The whole workspace, as CI runs it (aws is one more member), commit 9791aec:

| Machine | suites | passed | failed |
|---|---|---|---|
| Windows | 49 | 875 | 0 |
| Linux | 49 | 878 | 0 |
| Mac | 49 | 877 | 0 |

  The counts differ by tests that run on one system only. On Linux the first run stopped at
  the linker (`ld terminated with signal 7 [Bus error]`, building queues): WSL's `/tmp` (16 GB in
  memory) was 98% full. Not the code: the failure is the linker's, in another plugin, and with
  4.4 GB freed (old test folders of this session removed) the same commit passed in 308 s.

Rounds 11, 12 and 13 are clean in a row: accepted.

## A real account (2026-12-20, aws 0.2.0)

Checked after release, on the person's own account (Windows, aws-cli 2.36.14, the `default`
profile with its own region, no `regions` setting). The new ignored test `tests/account.rs` lists
every view (no action is run) until nothing waits, fails on any "not read" row, and prints counts
only: every view read in 12.2 s, no "not read" row; profiles 1, machines 3, alarms 86, functions
19.

Against the CLI itself, region by region: the plugin reads the profile's region only unless the
setting `regions` says more, and in that region the counts match (alarms 86, functions 19,
machines 3; the other 16 regions hold 10 alarms, 4 functions and 1 machine more, read with
`regions = "all"`). Ringing alarms: the CLI counted 12 just before and just after a read in which
the plugin counted 12 (an earlier read's 15 was an earlier moment: alarms change state). The red
status line was those ringing alarms (`1 profiles · 3 machines running · 12 alarms ringing`), not
a failed read.

Not checked with the real account: the actions (start, stop, reboot a machine; they change it)
and a function's live log.
