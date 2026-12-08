# Acceptance: ssh 0.1.0

Rule: each round is a review (from a new angle) and a test run. A fault in the code or the docs
found in a round restarts the count; three clean rounds in a row accept it. Failures that are not
the code's are counted with their evidence.

## Before the rounds (building)

- Real OpenSSH 9.5 (Windows) checks made while building:
  - `ssh-keygen -lf` on a made-up ED25519 key: `SHA256:KtoUrMgIVBxHbaScBCxJCI4MU058PwUAqhJX2P/pO7I`,
    the value the plugin computes (pinned in a unit test and in the tests' agent file).
  - `ssh -G` on a config with a file included inside two `Host` blocks: `x` (written only in that
    file) gets port 22 and no user from it; `only` and `a.lab` get user `shared`, port 2202; `y`
    nothing. The plugin was changed to read it so (commit 92c759f) and a unit test holds it.
  - Windows' OpenSSH refuses a config file another user may change ("Bad owner or permissions"):
    written in the README and the design's risks.
- UnifyTerm's client (0.30.0 source): `shutdown`, then the plugin ends by itself; after
  `END_WAIT`, or when dropped, it ends the plugin's process tree (`taskkill /T`, a signal to the
  process group). The plugin ends its tunnels in `stop()`; the test holds both paths.

## Round 1: static consistency (settings, words, claims against the code)

Review:
- Settings declared in the README (`folder`, `probe_seconds`, `ssh`, `ssh_add`, `locale`): all 5
  read (`folder` in `greeted`; `locale` through `Hello::chinese`).
- `Words`: 70 fields, 0 unused (each found as `words.NAME` in main.rs, tools.rs, tunnels.rs).
- Claims checked one by one against the code: bounds (1 MiB, 64 reads, 2,000 hosts, 200 keys:
  `FILE_MOST`, `FILES_MOST`, `HOSTS_MOST`, `KEYS_MOST`), 8 probes at a time (`PROBES_AT_ONCE`), 10 s
  (`LOOK_EVERY`), 30 s (`KEPT_FOR_MS`), filters, search fields (`found_by`), the run-end claim.

Found (3, the round does not count):
1. Docs: "a run for agents writes no file" is not so: `state::load` sets a damaged kept file
   aside. Same wording as discovery now ("only a damaged kept file is set aside"), in the README,
   the release notes and tools.rs.
2. Docs: "an alias, a host name or a path reaches ssh after `--`"; and the design named
   `ssh-keygen`. Only an alias (tab, tunnel, `ssh -G`) and the quick-connect host reach `ssh`; the
   config's path goes as the value of `-F`; no key path goes to any program (fingerprints are
   computed by the plugin). Written exactly so.
3. Code: two included files of the same name in different folders make one group; its details
   named only the first file. They now name every file.

Also fixed (clippy pedantic, no behavior change): `act` and the fake's `main` over 100 lines
(helpers `hosts_of`, `options`, `act`); `assert!(x.is_empty())` in 3 tests.

Tests: `cargo test --workspace`: every suite passed, 0 failed (ssh: 15 unit, 12 plugin).
`cargo clippy --workspace --all-targets`: 0 warnings after the fixes. `cargo fmt --check`: clean.
`cargo xtask check --tag ssh-v0.1.0`: passed (notes=ssh/docs/release-0.1.0.md).

## Round 2: mechanisms are live (mutation testing)

Each mutation changes one place in the source, the package's tests run, the file is put back.

| # | Mutation | Result |
|---|---|---|
| S1–S3 | no `--` before the alias in the tab, `ssh -G`, the tunnel | caught (2 plugin tests) |
| S4 | the tunnel without `BatchMode=yes` | caught (tunnel test) |
| S5 | a probe of any address shown for the host | caught (unit) |
| S6, S7 | a nested include ignores its block; an alias of a block that never applies listed | caught (unit) |
| S8 | the include cycle check off (`if false`) | **not caught** |
| S9 | `first` takes the last value (`rfind`) | not caught: equivalent (below) |
| S10 | `stop()` leaves the tunnels | caught (run-end test) |
| S11 | agents may act | caught |
| S12 | the quick-connect `-` check off | caught (unit) |
| S13 | "no agent" read as "no identities" | caught (keys test) |
| S14 | a key's type not checked | caught (unit) |
| S15 | `tunnels.json` always current | caught |

13 of 15 caught. Found (2 test gaps, the round does not count):
1. S8: with no cycle check a file including itself is read again until 16 deep and says a false
   "Include nested too deep"; the test only counted hosts. It now asserts no problem, not cut, one
   file.
2. S9 is equivalent: `host_of` keeps only the first value of a one-value keyword (`seen`) before
   `first` looks, so `find` and `rfind` give the same. What makes the first value win is `seen`,
   and no test held it (without it the details list a keyword twice). Mutation S9b (`seen` off)
   added; the test now asserts the details hold `user` and `port` once, with the winning value.

Rerun of S8, S9b, S10: 3 of 3 caught (S8 and S9b by the unit tests above).

Not the code's (counted, the check fixed): the first run hung 6.5 h at S10. With `stop_all` gone
the tunnel's `fake_ssh` outlived the test and held cargo's output pipe (its command line named
the test's temporary folder and `-- db`; stopping it let the run go on, and S10 then failed the
run-end test). The mutation script now runs each test run with a 600 s limit, stops every process
left under `target\`, and counts a hang as caught.

## Round 3: code correctness (errors, resources, threads)

Review: every lock in `tunnels.rs` and its callers in `main.rs` (order `children` before `states`
everywhere; no guard held across a call that takes another lock the other way: 7 places read);
each tunnel's thread (ends on the child's end or a closed channel; a stop and a new start of the
same alias between are told apart by the start's number); every writer of a kept file.

Found (1, the round does not count):
1. Code (kit and ssh): `tunnels.json` is written by the 10 s timer, by each tunnel's thread when
   it runs or ends, and by start and stop, with no lock. The kit's `write_whole` named the file
   beside for the run only (`.PID.new`): two threads of one run wrote and renamed the same file,
   so the one in place could be empty (Unix: renamed between the other's truncate and write; a
   run for agents then sets it aside and says no tunnel runs) or the write failed (Windows) and
   was dropped. Common or one-off: the assumption "one writer of a file per run" is the kit's,
   used by 9 plugins; the others write under the lock of what they write (discovery, mcp, github,
   rss, ics, docker checked), ssh's tunnels did not. Structural: the kit relied on an unwritten
   rule. Fixed at the root: the file beside is named for the run and the write (a counter), so
   any writers leave a whole file and the last one stays; ssh holds a lock over looking at the
   tunnels and writing them, so the latest look is written last. New risk: none found (the name
   keeps `.new`, which the ics test leaves out by extension; a single writer behaves as before).
   Test: 8 threads × 50 writes of the same file, every write in place, the file one thread's whole
   map, nothing left beside: passes 20 of 20; with the old name (mutation K1) it fails.

Tests after the fix: `cargo test --workspace --no-fail-fast`, run twice. ssh, kit and every other
suite passed but one timing test each time, a different one: discovery
`a_stuck_grpcurl_is_ended_and_the_row_says_why` (first run), git
`a_round_the_time_runs_out_on_is_made_up_by_the_next` (second run; "unreadable" 4 of 16 rounds).
In an earlier run, before the kit change, github's `no_runs_a_failed_read_and_a_slow_one_are_said`
failed the same way. Not the code's (counted): each passes alone (discovery 5 of 5, git 3 of 3,
github 3 of 3) with no change; the failing test moves between runs; each asserts a time window of
its own plugin, which ssh does not touch, and github's failed with the old kit. Inferred: the
discovery value was not kept (the log was filtered). git's test is already listed to be made
steady; that is done after this release. `cargo clippy --workspace --all-targets`: 0 warnings.
`cargo fmt --check`: clean after `cargo fmt` (the new kit test).

## Round 4: edges and big inputs

Review: the config reader at its bounds (1 MiB a file, 64 reads, 2,000 hosts), odd lines,
Unicode in patterns, quick-connect forms (`user@a@b`, `[v6]`, empty parts), missing and damaged
files.

Found (1, the round does not count):
1. Code: reading a config of 2,000 hosts (each `Host` block 4 settings, one `Host *`) took 2.6 s
   in a release build (21.5 s in a test build), every 10 s in the window and on every tool call of
   a run for agents (which has no kept read). Cause: each host checked every setting's condition,
   lowercasing the alias and copying both texts into `Vec<char>` for each pattern: hosts ×
   settings. Common or one-off: one place (`host_of`; `applies`, `takes` and `glob` are used only
   in `config.rs`). Structural for this reader: the work grew with hosts × settings. Fixed: the
   settings are kept in runs of one condition; each condition is worked out once a host (kept in a
   table for that host); the alias is lowercased once; `glob` walks the texts in place, by whole
   characters. Now 56 ms (release), 0.75 s (test build). New risk: a different set of settings
   for a host. Test: 2,000 hosts with an `Include` under some blocks, negation and a final
   `Host *`: read under 8 s in the test build, and every 97th host's settings equal to checking
   each setting on its own; `glob` with characters of 2 and 3 bytes. Mutations: settings all in
   one run (caught by 5 tests), `glob` going back one byte (caught).

## Round 5: reproducibility, and macOS with its own OpenSSH (clean, 1 of 3)

- New test `the_same_files_show_the_same_every_run`: three window runs of one config (three files,
  a key, an agent): every row of the three views, every row's details and three tool answers, as
  text: the three byte for byte the same. Passes.
- `cargo test -p unifyterm-ssh` 3 times in a row: 3 of 3 passed (16 unit, 13 plugin). (The first
  count said 0 of 3: the check matched "0 failed" because PowerShell's `-notmatch` ignores case;
  the check's error, fixed with `-cnotmatch`, the three runs made again.)
- macOS (aarch64, OpenSSH 10.3p1, LibreSSL 3.3.6), the branch at 622ed2b in a temporary folder:
  ssh 16 unit and 13 plugin tests, kit 33: all passed; `fingerprints_and_bits_match_openssh_s_own`
  ran (macOS has `ssh-keygen`) and passed.
- macOS's `ssh -G` on the config with a file included inside two `Host` blocks: `only` and `a.lab`
  user `shared` port 2202, `x` and `y` the local user and port 22: as OpenSSH 9.5 on Windows and as
  the unit test holds.
- macOS's `ssh-add -l -E sha256`: no `SSH_AUTH_SOCK` says "Could not open a connection to your
  authentication agent." (exit 2); a socket that is not there says "Error connecting to agent: No
  such file or directory" (exit 2); both are shown as no agent (any failure that does not say "no
  identities"). The running agent holding none: exit 1, shown as holding none.
- The temporary folder was removed and the pane closed.

Found: nothing in the code or the docs.

## Round 6: invariants held at every entry

Review: each promise checked at every place that could break it: every `ssh` run (4: connect,
quick connect, tunnel, `ssh -G`) for `--` and `-F`; every file write (`tunnels.json` from 4
places, `probes.json` from 1) for "a run for agents writes no file"; every action for "a run for
agents only reads".

Found (2, the round does not count; the count starts again):
1. Code and docs: "when the setting `folder` is given, `ssh` gets `-F`" held for connect, tunnels
   and `ssh -G`, not for quick connect, which read `~/.ssh/config` instead of the person's chosen
   one. Common or one-off: one of 4 places; structural (each caller had to add `-F` itself). Fixed
   at the root: `tab_command` adds it for every tab; connect no longer passes it. The README and
   the release notes wrote three commands without `--`; now as run. New risk: none (connect's
   command is the same; quick connect without the setting is the same). Test: quick connect's
   command is `-F CONFIG -p 2200 -l ops -- 192.0.2.7`.
2. Code: UnifyTerm stops a run for agents too, and `stop()` wrote `tunnels.json` in any run: an
   agent's run ending wrote an empty list with a fresh time over the window's file, so for up to
   10 s the next agent was told no tunnel runs, and "a run for agents writes no file" was broken.
   The test looked before the run ended. Common or one-off: other plugins' `stop()` write nothing
   (docker, git, mcp, tailscale read); one-off in ssh, structural (the rule was held where actions
   enter, not where files are written). Fixed at the root: the two writers (`save_tunnels`, the
   probe's keep) do nothing in a run for agents. Test: after an agents run's shutdown no file is
   there; with a window's `tunnels.json`, an agents run's start and shutdown leave it byte for
   byte the same (fails without the fix at that line, passes with it).

Tests: ssh 16 unit, 13 plugin: passed. Clippy: 0 warnings. fmt: clean.

## Round 7: static consistency again (after rounds 2 to 6 changed the code)

Review: every claim of the README (settings 5 of 5 read; versions; columns, filters, search
fields; 8 probes at a time; 30 s; bounds; how the config is read), the release notes and the
design, against the code; every command written in a document against the one run.

Found (1, docs; the round does not count):
1. The design wrote `ssh -G ALIAS` and the tunnel's command without `--` (the code and the README
   have it), and named `ssh_hosts` without `limit`. Fixed; a search of every `.md` for `ssh ...
   ALIAS|HOST` without `--` finds none left.

## Round 8: mechanisms are live, all of them (mutation testing; clean, 1 of 3)

21 mutations: round 2's (S6, S7 and S9b written anew for the changed code), S16 and S17 (round
4), S18 (tabs without `-F`), S19 and S20 (a run for agents writes `tunnels.json`, `probes.json`),
K1 (the kit's file beside named for the run only). Each run of the tests limited to 600 s.

20 of 21 caught (by the tests named in the run's output: S1, S2, S18 by the connection test; S3,
S4 by the tunnel test; S10 by the run-end test; S11, S15, S19 by the agents test; S13 by the keys
test; the config, quick-connect, probe-address, key-type and kit unit tests for the rest).

Not caught: S20, equivalent while S11 holds: the probe's keep is reached only from an action, and
a run for agents is refused every action where requests enter (S11, caught). The check where the
file is written is a second fence, kept.

Found: nothing in the code or the docs.

## Round 9: error paths with the system's own OpenSSH (clean, 2 of 3)

- New test, ignored by default (it runs this machine's OpenSSH): `the_system_s_openssh_ends_a_
  tunnel_it_cannot_make_and_reads_the_config`. Run here (Windows, OpenSSH 9.5): the details show
  OpenSSH's own reading (`hostname 127.0.0.1`, the port); a tunnel to a closed port ends, its state
  "ended: ssh: connect to host 127.0.0.1 port 53627: Connection refused"; its forward's port is not
  listened on; `x` then says "not running"; no `ssh` process is left (0 after the run).
- Review of the error paths: a probe's name lookup on a thread of its own, given up after the
  probe's time (at most 8 such threads waiting at once, one per probe running); `ssh -G` failing
  is shown with what it said; a tunnel's `ssh` that cannot start makes the action fail with why.
- `cargo test --workspace --no-fail-fast`: 25 suites; all passed but git's
  `a_round_the_time_runs_out_on_is_made_up_by_the_next` (4 of 16 repositories "unreadable"). Not
  the code under acceptance (counted): git reads no kit file function changed here (it does not use
  `state::save` or `write_whole`), its code is unchanged since its release, and its test was listed
  as unsteady on 2026-12-07, before this work. Inferred from the data: a repository begun with
  more than half the answer's time left (4 s) but needing 5 s is cut and kept as unreadable, not
  read again by the next answer; that is git's to fix in its next release.
- `cargo clippy --workspace --all-targets`: 0 warnings. `cargo fmt --check`: clean.

Found: nothing in the code or the docs under acceptance.

## Round 10: odd and degenerate inputs (clean, 3 of 3)

- New test `odd_files_are_read_or_left_out_and_never_stop_it`: a config with CRLF lines, a
  Unicode alias and user (`服务器`, `用户`), an `Include` of a folder and of a glob matching
  nothing, 3,000 aliases on one `Host` line; an empty `.pub`, one of 100 KiB, a folder named
  `dir.pub`; `probes.json` of the wrong shape, `tunnels.json` of the wrong shape. Then a `config`
  that is a folder, and the setting `folder` naming a file. Results: CRLF read (`crlf:2200`), the
  Unicode host shown and found by the tool's query, 2,000 hosts kept of 3,002, no key from the
  odd files, no tunnel, an empty table and a tool error for the folder and the file. Passed at once.
- `cargo test -p unifyterm-ssh -p ut-plugin-kit` twice: 2 of 2 passed (ssh 16 unit, 14 plugin and
  1 ignored that needs the system's OpenSSH; kit 33).
- `cargo clippy --workspace --all-targets`: 0 warnings. `cargo fmt --check`: clean.
  `cargo xtask check --tag ssh-v0.1.0`: passed (notes=ssh/docs/release-0.1.0.md).

Found: nothing.

## Result

Accepted after rounds 8, 9 and 10, three clean rounds in a row from three angles (mutations,
error paths with the real OpenSSH, odd inputs). Found and fixed on the way: 10 (round 1: 3,
round 2: 2 test gaps, round 3: 1, round 4: 1, round 6: 2, round 7: 1), among them one in the kit
(a file written by threads of one run) and one that made a config of 2,000 hosts take 2.6 s to
read.
