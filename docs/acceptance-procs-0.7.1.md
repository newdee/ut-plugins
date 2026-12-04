# procs 0.7.1: the chart below a row draws its process alone, on a row's rule

## Why

unifyterm checked procs 0.7.0 with UnifyTerm 0.26.0's `ut plugin check` (#183): the charts below the processes and the connections follow the row at the cursor, but take `rule: cpu` (60/85), where the person chose `row_cpu` (10 %) for every row's CPU.

Found when checked: those charts draw two lines, the process at the cursor and the whole machine (`Charts::row_series`). A chart has one `y.rule`, so neither rule is right for both: with `cpu` the process's line turns red only from 60 % while its row is red from 10 %; with `row_cpu` the machine's line turns red from 10 %.

- **One-off or common:** one-off. docker's charts draw containers only (no engine line). procs' CPU view (the view, and `c` on a process) also draws the machine and a process; it is the machine's chart and keeps `cpu`, as the person chose.
- **Structural or an edge:** structural. A chart mixing two meanings under one rule. Not fixed by choosing a rule: with UnifyTerm 0.26 the machine's CPU is over the processes with its own line (`stats` `trend`) and in the CPU view, so the charts below no longer draw it. Below the connections it is then drawn nowhere in that view (no numbers over the connections): the machine's CPU is a view away.
- **The person's choice (2026-12-05):** "只画进程，用 10%": for UnifyTerm 0.26, the chart below draws the process alone, on `row_cpu`, as docker's below its table. Older hosts as before.
- With it, no `max` on those two charts (unifyterm #179, decided for docker's charts too): on 32 cores a full core is 3.1 % of the machine and was 3 % of the chart's height. UnifyTerm then scales 0 to 1.05 times the highest point; the 10 % line shows once a point reaches it.

## The change

- `Charts::row_series(…, alone)`: alone, the process's series only, and only it told (`chart/points`); a row that is not a process (a connection no process holds): no series.
- `rule_manifest`: the CPU view `cpu`; the processes' and the connections' charts `row_cpu`, no `max`.
- New risk looked at: `usage` takes the machine's series and its `told` entry together behind one flag, so a chart never told the machine's points is never told them (unit test). Older hosts: the flag is `ruled()`, false below 0.26.

## Before the rounds

- Mutations 7 (not counted): P1 the chart below not alone for 0.26, P2 it on `cpu`, P3 it keeps `max`, P4 the machine told when alone, P5 the machine listed when alone, P6 the connections' chart unruled, P7 alone for older hosts too. 7 caught, each by a test failing by name (P1 by `unifyterm_0_26_gives_each_process_its_last_minute_of_cpu`, P7 by three tests of 0.23 and 0.25). P1 and P7 were first written against the line before `cargo fmt` split it: not applied; written again on the split text: caught. The tree clean after.
- Against the released 0.7.0 program (the Windows build downloaded from the release, its hash as `SHA256SUMS.txt` says), the manifest line as UnifyTerm 0.15, 0.16, 0.22, 0.23 and 0.25: byte for byte alike (2,263 to 3,598 bytes). As 0.26: 3,936 against 3,928 bytes; parsed, the views' charts differ in the processes' and the connections' `y` only (`rule` `cpu` to `row_cpu`, `max` 1 gone: 2 × 4 − 2 × 8 = −8 bytes).
- Tests: the workspace 258 passed, 0 failed, 7 ignored (procs: 25 unit, 13 plugin).

## Round 1 (found; not counted): static consistency

- **Found, mine, in the docs and comments: "the machine's CPU is over the table".** True of the processes only: `stats/get` gives the processes view's numbers, none over the connections. So below the connections the machine's CPU is now drawn nowhere in that view (the change itself holds: the same clash of rules is there). Said as it is in `row_series`'s and `rule_manifest`'s comments, the README, the notes and above. The person was told the same, inexactly; told again with the reply.
- **Found, mine, while correcting: a key `v` for the CPU view in the notes.** No such key (`c` on a process opens it, as the README says). Written so.
- Read against the code, the rest held: `row_chart`'s comment now names `rule_manifest`; the README's rows for the chart below and for the colors; the notes' "Not changed" (the CPU view and `c` keep two lines and 60/85: `series` passes `machine` true; older hosts: `ruled()` false).

## Second count

### Round 1 (clean 1): the mechanism

- Mutations P1 to P7 on this code: 7 caught, each by a test failing by name; the tree clean after.
- Against the released 0.7.0 program, the manifest line as UnifyTerm 0.15, 0.16, 0.21, 0.22, 0.23, 0.24, 0.25, in English and in Chinese: 14 alike (2,101 to 3,598 characters). As 0.26: English 3,936 against 3,928, Chinese 3,719 against 3,711: the two charts' `y` only, as above.

### Round 2 (clean 2): reproducibility

- Windows: procs' tests 5 runs: each 25 + 13 passed, 0 failed.
- The Mac (4600c09, Rust 1.100.1): clippy of the workspace 0; the examples built first; procs' tests 5 runs: each 26 + 13 passed (one unit test is macOS's own), 0 failed.

### Round 3 (clean 3): edges and what is left as it was

- As UnifyTerm 0.26, real processes (a scratch test, not kept): the chart below with no row at the cursor: 0 series; below a connection no process holds: 0; a process gone: 0. The cursor moved from a busy process to an idle one: each answer its process alone, and after the move only the idle one's points told. The CPU view opened from the busy one: its process and the machine (two lines, as before).
- The private scan of the diff from main: 0 hits. Tests: the workspace 258 passed, 0 failed, 7 ignored.

Accepted: three clean rounds in a row (the mechanism, reproducibility, edges).

Released: `procs-v0.7.1` (245720e, 2026-12-05).
- **Not as the steps say: tagged before CI on main was green.** CI run 47411820777 had failed: its macOS job waited 15 minutes for a runner and was cancelled, no step run (Ubuntu and Windows passed). My wait for it ended on a later command that succeeded, so it reported success; I did not read the run's conclusion. Found right after the tag. The tag was kept: the release run tests on the three systems first and builds nothing if they fail. The cancelled CI job run again: passed, so CI on main is green (all three).
- Release run 47414467842: the tests passed on the three systems; the two macOS builds waited 15 minutes and were cancelled (no step run), run again: passed. The release: not a draft, 5 files, the 4 programs' hashes as `SHA256SUMS.txt` says, the notes in place (32 lines); `plugins.json` at 0.7.1 (0ce7621, by the release run).
