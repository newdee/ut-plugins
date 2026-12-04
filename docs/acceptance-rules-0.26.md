# procs 0.7.0 and docker 0.5.0: rules, a last minute of CPU, the numbers' lines, the logs' volume (UnifyTerm 0.26)

UnifyTerm 0.26.0 (its `docs/plan-plugins.md`, section 20; 20.8 for this repository). The person's choices (2026-12-04): the github diff first (github 0.3.0, released), then procs and docker together; CPU yellow from 60 %, red from 85 %; memory a rule on shares only. unifyterm's notes (#152, #154): a table's `trend` cells are the plugin's to keep and send; a `stats` item's `trend: true` is UnifyTerm's to keep (30 readings).

## The design

- **One switch, by the host's version.** Everything of 0.26 goes to UnifyTerm 0.26.0 or later only: `rules`, a column's and a chart's `rule`, the `trend` column and cells, a `stats` item's `rule` and `trend`, the log's `volume`. An older UnifyTerm would skip them (plan 20.1), so sending them would add nothing; not sending them keeps what an older one is given byte for byte as before, which can be checked (below).
- **Shared (kit `rules`):** the rules by name, their steps in one place: `cpu` (the whole machine's CPU share: yellow 0.6, red 0.85), `memory` (a memory share: yellow 0.8, red 0.9), `row_cpu` (a row's CPU share: red 0.10). No `base`: below the first step, the plain text color. And a `trend` cell: a history's last 60 s back from now, at most 120 numbers (`History::recent`).
- **No new state.** procs keeps each process's CPU for 15 minutes, docker each container's for 6 hours (their charts'); a `trend` cell is the last minute of it.
- **`row_cpu`, the person's choice (2026-12-05).** Asked first: a row's CPU (a process's, a container's) is a share of the whole machine, and one full core is 3.1 % of this machine's 32. At 60/85 a row would almost never be colored, and procs already draws a row red and tags it "high CPU" from 10 %: a process at 15 % would have a red row by a plain number. The person chose: the machine's values 60/85, a row's CPU red from 10 %, the same line as procs' row, tag and Busy filter (`HIGH_CPU` is now `rules::ROW_CPU_RED`).

What each plugin sends to 0.26:

| | procs | docker |
|---|---|---|
| `rules` | `cpu`, `memory`, `row_cpu` | `cpu`, `row_cpu` |
| CPU column | `rule: row_cpu` | `rule: row_cpu` (a project's row too: its containers added up) |
| `trend` column, after CPU | "Last minute", `rule: row_cpu`; each process | the same; each running container; a project's row none (its containers' points are not at one time) |
| `stats` | CPU `cpu` + trend; memory share `memory` + trend; memory used trend | CPU added up `cpu` + trend; memory trend |
| charts' `y.rule` | `cpu`: the CPU view, below the processes and the connections (the machine's line with a process's) | `row_cpu`: the CPU view and below the table (a line per container) |
| log | | `components: [{"type": "log", "volume": true}]` (where 0.26 reads it: `View::log_volume`) |

Bytes take no rule: the same gigabytes mean another thing on another machine.

## Before the rounds

- **Found, the design's: two lines for "high CPU" in procs** (`HIGH_CPU` 0.10 against the asked 0.6/0.85 on a row). Put to the person with the numbers (above); `row_cpu` chosen.
- **Found, mine, while writing: the procs chart rule went on every chart** with a `chart` field (network and disks too), and was set before the CPU view was added. Fixed before any test: the three CPU charts by name, set last.
- **Found, mine, in what I told unifyterm (#166):** that the byte-for-byte test proves an older UnifyTerm is given the same. It compares three runs of one version: reproducibility, not before and after. Corrected (#168), and checked instead:
  - docker, the released 0.4.0 (main, 99d9f21) and this one, the same pretend world, as UnifyTerm 0.15, 0.16, 0.23 and 0.25: the manifest line, the rows, the numbers (0.25) and four containers' details, the version masked: byte for byte alike, 4,704 to 5,858 bytes (a scratch test, not kept).
  - procs, the released 0.6.1 and this one, the manifest line as 0.15, 0.16, 0.22, 0.23 and 0.25: alike (2,263 to 3,598 bytes); as 0.26: 3,598 against 3,936 (the rules, the column, the charts' rules). Its rows and numbers are the machine's, different each moment: not compared.
- **Found, mine: a trend counted back from a history's newest point, not from now.** A container stopped an hour ago would have shown its last minute running as now, beside no CPU (docker gives a stopped container none). The root: `recent` took the newest point for now. Fixed there: `recent(now, span, most)`; and docker gives the line beside the CPU only (a running container). New checks: kit's (none for a minute: none), docker's (a stopped container has neither). Mutations R16 (the line for a stopped one) and R17 (back from the newest again): caught.
- Lints met while writing, each fixed: a function over 100 lines (procs' `manifest_of`: the 0.26 part is its own `ruled`), more than 3 bools (docker's host flags are methods on its `Hello` now, as procs'), names too alike (`stats`/`state`).
- The test client is `unifyterm-plugin` v0.26.0 in every plugin; the workspace passed as before (252, the 3 new kit tests with it) before procs and docker were changed.
- Mutations before the rounds (not counted), 17: R1 procs' 0.26 to 0.25, R2 procs' CPU column on `cpu`, R3 procs' chart rule on memory, R4 procs' memory share on `cpu`, R5 procs' trend of memory, R6 docker's 0.26 to 0.25, R7 docker's trend by the long id, R8 no volume, R9 docker's chart below unruled, R10 docker's trend of memory, R11 docker's numbers on `row_cpu`, R12 `row_cpu` at 0.2, R13 `cpu` yellow at 0.5, R14 the whole history, R15 not cut to the most, R16, R17. 17 caught, each by a test failing by name; the tree clean after.
- Tests: the workspace 257 passed, 0 failed, 7 ignored.

## Round 1 (found; not counted): static consistency

- **Found, the docs': "30 at 2 seconds"** (procs' README and notes). The line goes 60 s back from now, both ends kept: 30 or 31 points at 2 s (the test allows 31). Corrected.
- **Found, the code's (to read): the free function `ruled(manifest, words)` had the method `ruled(&self)`'s name**, in procs and docker. Named `rule_manifest`.
- Read against the code, the rest held: each README row and note (10 % for a row, 60/85 and 80/90 for the machine, no color for bytes, a project's row without a line, the 10 % line on docker's charts, the 60/85 lines on procs', the log's bars and `H` `L` `G`), the tables above. Nothing declared and not read: `MEMORY` by procs, `TREND_SPAN` and `TREND_MOST` by `trend`, `ROW_CPU_RED` by the rule and procs' `HIGH_CPU`.
- The private scan of the diff from main: 0 hits. `cargo xtask check` for `procs-v0.7.0` and `docker-v0.5.0`: ok. Clippy 0. Tests: the workspace 257 passed, 0 failed, 7 ignored.

## Second count

### Round 1 (clean 1): the mechanism

- Mutations 17, R1 to R17: 17 caught, each by a test failing by name; the tree clean after. Three of the list's texts were mine and stale (R5, R7 and R10 still read `trend(&track.cpu)` and `trend(id)` from before the fix "back from now"): R5 first not applied; the three put right, R5 run again: caught.

### Round 2 (clean 2): reproducibility

- Windows: procs and docker's tests 5 runs. Runs 1, 3, 4, 5: 14 + 18 + 24 + 13 passed. Run 2: procs' socket test failed: "no port free for both TCP and UDP in 100 tries" (`free_port`).
- **Not the code's (the test's own expectation):** `free_port` took the TCP port Windows gives next and tried its UDP port, 100 times. Windows gives TCP ports in turn, and this machine reserves UDP ports in blocks of exactly 100 (`netsh int ipv4 show excludedportrange protocol=udp`: 56033-56132, 57305-57404, 57505-57904 in four, 58939-59038, 61890-61989): 100 ports in turn can all be reserved. Which ports that run tried cannot be read now: that part is inferred. The helper now tries ports at random over the dynamic range (49152-65535), 1,000 at most. The failed test alone, 10 runs: 10 passed. The round counts (the code under acceptance is not changed).
- The Mac (6c2f4a9, Rust 1.100.1): clippy of the workspace 0; the examples built first; procs, docker and kit's tests 5 runs: 30 results, all passed (14, 18, 25, 13, 29 and 0 tests, each 5 times), 0 failed.

### Round 3 (found; not counted): the code's correctness and the most it is given

- Locks: docker's rows now take the charts' lock while holding the state's. Every other place takes state then charts, or one alone (`containers_of_row` lets the state go before `series` takes the charts; `take_usage` lets it go before recording): no deadlock. procs takes the charts' lock alone while it builds the rows (its sample is a copy).
- Time (scratch, not kept): 1,000 histories of 450 points (15 minutes at 2 s), their trend cells: 0.64 to 0.93 ms built for release, 4.3 to 4.6 ms for debug; 30 numbers each.
- **Found, the code's: the size of a table read.** This machine's real processes, after a minute (scratch, not kept): 341 rows, 97,386 bytes, of which the trend cells 47,574 (49 %), 9,764 numbers. A share is written whole (`0.0031250000000000002`, 21 bytes) and each row has up to 31, sent every 2 s. A line 14 pixels high shows no more than millionths: `trend` rounds to them (at most 8 bytes a number). After: 344 rows, 91,982 bytes, trend cells 41,515, 9,730 numbers, the longest 8 bytes (here most processes are at 0, so the gain is small; on a busy machine up to 21 to 8). A 6th decimal moves a line's color against its CPU's only within 0.0000005 of 10 %. kit's test: `[0.003125,0.333333]`.

## Third count

### Round 1 (clean 1): reproducibility

- Windows: kit, procs and docker's tests 5 runs: each 14 + 18 + 24 + 13 + 29 passed, 0 failed. The workspace: 257 passed, 0 failed, 7 ignored.
- The Mac (c3f5f12, Rust 1.100.1): clippy of the workspace 0; the examples built first; the same tests 5 runs: 30 results, all passed, 0 failed.

### Round 2 (clean 2): the mechanism

- Mutations 18, R1 to R18 (R18: a trend's numbers not rounded): 18 caught, each by a test failing by name; the tree clean after.
- An older UnifyTerm given the same, on this code: docker against the released 0.4.0, as 0.15, 0.16, 0.23 and 0.25, the manifest line, rows, numbers and details: alike, 4,704 to 5,858 bytes. procs against the released 0.6.1, the manifest line as 0.15, 0.16, 0.22, 0.23 and 0.25: alike, 2,263 to 3,598 bytes. (procs' rows and numbers for 0.25 by the code: the line and the rules only behind `ruled()`; and by `unifyterm_0_25_is_given_nothing_of_0_26`.)

### Round 3 (clean 3): static consistency

- Each number in the READMEs and notes against its constant: 10 % (`ROW_CPU_RED` 0.10), 60 % and 85 % (`CPU_YELLOW`, `CPU_RED`), 80 % and 90 % (`MEMORY_*`), the last 60 seconds (`TREND_SPAN`), a point each 2 seconds (docker's `EVERY`; procs' default refresh), 30 or 31 points (60 s at 2 s, both ends kept; `TREND_SCALE`'s comment: up to 31), 15 minutes kept (procs' `PROCESS_SPAN`), the last 30 readings (UnifyTerm's, plan 20.3). 14 such claims, all as the code is.
- The private scan of the diff from main: 0 hits. `cargo fmt --check` 0; `cargo xtask check` for `procs-v0.7.0` and `docker-v0.5.0`: ok; clippy of the workspace 0.
- Tests: the workspace 257 passed, 0 failed, 7 ignored.

Accepted: three clean rounds in a row (reproducibility, the mechanism, static consistency).

Released: `procs-v0.7.0` and `docker-v0.5.0` (8ef705f, 2026-12-05), after CI passed on main (run 47387537555).
- procs: release run 47388234876 passed; the release: not a draft, 5 files, the 4 programs' hashes as `SHA256SUMS.txt` says, the notes in place (34 lines); `plugins.json` at 0.7.0 (3409adf, by the release run).
- docker: release run 47389252265. Its x86_64-apple-darwin build waited 15 minutes for a runner and was cancelled (no step ran: GitHub's capacity, not the code); that job alone run again: passed. The release: not a draft, 5 files, the 4 hashes as `SHA256SUMS.txt` says, the notes in place (36 lines); `plugins.json` at 0.5.0 (6a68a5f, by the release run).
