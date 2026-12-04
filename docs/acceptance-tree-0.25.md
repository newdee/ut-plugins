# procs 0.6.0: the processes as a tree, under the machine's numbers (UnifyTerm 0.25)

UnifyTerm 0.25.0 was released 2026-12-04 (its `docs/plan-plugins.md`, section 19; unifyterm #103, #105): tables drawn as trees (`"tree": true | "flat"`, rows' `parent`), a line of numbers over a view (`stats`, `stats/get`), and messages of `format: "diff"`. Section 19.5 gives ut-plugins three parts; this record is procs's. The person said: start (2026-12-04).

What changed:

- `procs/src/sample.rs`: each process has its parent's id (`pid:start`) when the process of its parent pid runs, is not itself, and started no later than it (`is_parent`). The same rule as the line above UnifyTerm that is never ended (`ancestors`), now one function for both.
- `procs/src/main.rs`:
  - The processes' rows carry `parent`, sent to every UnifyTerm (one before 0.25 does not read it).
  - Their table is `{"type": "table", "tree": "flat"}`: a tree that opens flat, the busiest first.
  - A search (`query`) gives the processes found and the processes above them, among the ones the filter keeps (19.1: a plugin filtering by `query` gives the ancestors too).
  - With UnifyTerm 0.25: `stats` first in the processes view's components, and `stats/get`: CPU, memory (a share, the bytes used), the processes, the TCP connections, the whole machine's whatever the filter. Asked of another view, or by an older UnifyTerm: refused.
  - What UnifyTerm draws is asked of its hello when needed (`charted()`, `made_tools()`, `chart_below()`, `stats_drawn()`), not kept as four flags (clippy: more than three bools in a struct).
- The test client of all six plugins at `v0.25.0` (`Component::Table` has a `tree` now: docker's and procs's tests say `Tree::No` or `Tree::Flat`); the READMEs say so.
- An old test (`the_processes_are_a_table_the_busiest_first`) expected a search by PID to give one row; it gives the line above it too now, as 19.1 asks: the test says so.

## Before the rounds

- Not in the plan, decided here: the search's line above is taken among the processes the filter keeps (with Mine, a parent of another user's is left out and its child is at the top): the filter says what the table is, the search finds in it. The numbers are the machine's, whatever the filter (19.5: "整机").
- A gap closed before round 1: the numbers' unit test had one connection and one listening socket, so counting the wrong ones gave the same number (as M10 in 0.5.0): two connections now.

## Round 1 (clean 1): the mechanism

- Mutations 15: P1 to P5 (a parent of the same second not one, a process its own parent, a parent that does not run kept, `parent` not sent, no line above the found), S1 to S8 (the CPU not a share, the memory's share upside down, numbers given to 0.24, no `stats` component, one for 0.24, the connections counting the listening, the tree not opened flat, Connections a tree), H1 and H2 (the numbers from 0.24, agents at 0.21). 15 caught, each by a test failing by name; every original text back once after. No program left.
- P5 was caught by the unit test only: cargo stops at the first test program failing (the plugin's own), so the plugin's tests were not run; not a gap.

## Round 2 (found; not counted): edges and odd input

- This machine's table (Windows, 334 processes): 30 at the top, 304 under one shown, none under one not shown, none its own parent, no loop, 11 deep at most. Mine: 177, 37 under a process not the person's (at the top in UnifyTerm).
- Searches `""`, `"   "` (no search), `"s"`, `"e"` (every name, `.exe`), `"svchost"` (87 found, 89 shown), `"zzzz-none"` (none), `"0"`, `"4"`, `"1"` (PIDs): every row shown is one found or above one, 0.6 to 6.9 ms each. A process at the top found alone: one row.
- `with_ancestors` (release): a line 50 000 deep, the last found: 50 000 shown, 14.6 ms; all found: 17.5 ms; 100 000 at the top, half found: 21.2 ms; a loop of three: three shown, ended.
- The Mac (macOS, Apple silicon), in a folder under `/tmp`: the procs tests, 23 unit and 10 of the plugin, passed (and the round's own measuring test).
- **Found** on the Mac: 165 of 527 processes at the top; each with no user and no start (id `pid:0`), the `ps` count of other users' processes 169, of processes with no parent 1. sysinfo 0.40.5 reads a process with `proc_pidinfo(PROC_PIDTBSDINFO)`, which macOS refuses for another user's process to one not the administrator; it then makes the process with a name only. `ps` reads the parent through `sysctl(KERN_PROC)`, which it is given. The plugin's rule is not wrong (the person's own processes are under `launchd`, whose start is 0); the README and the notes did not say so. Common to every process of another user on macOS, since 0.1 (their user and start were empty already); the cause is in sysinfo. Said in the README and the notes; the fix (reading `KERN_PROC` on macOS, or in sysinfo itself) is put to the person, not made here.
## Round 3 (clean 1): static consistency

- `cargo xtask check --tag procs-v0.6.0` passed. `words.rs`: 65 fields, each read (no new one: the numbers' labels are the columns' and the views' words).
- Private scan of the change (against `main`, new files included): 20 files, 9471 lines, nothing found.
- The README's and the notes' claims held against the code, the tests and the numbers measured (165 of 527 on the Mac; the versions the tests run as: 0.15, 0.16, 0.21, 0.22, 0.23, 0.24, 0.25).
- fmt 0; clippy 0 (workspace, every target); the workspace 239 passed, 0 failed, 7 ignored. No program left.

## Round 4 (clean 2): reproducibility

- `cargo test -p unifyterm-procs` three times: each exit 0, 35 lines of tests and results (their times taken out), the same hash (`C3B313234A08F18B`), 14, 13 and 13 s. No spin left after.

## Round 5 (clean 3): invariants, at every entrance

- The plugin run as UnifyTerm 0.15, 0.24 and 0.25, against this machine's table (327 to 333 processes), each filter (All, Mine, Busy) with each search (none, `e`, `s`, `svc`, `4`, `zzz`): 54 lists.
- In each: every id `pid:start` with the row's PID (0 wrong); every parent named started no later than its child, none its own (297 to 303 parents, 0 wrong); every row one the filter keeps (0 not); with Mine, every row the person's (0 not); every row found or above one found, among the rows given (0 not). Busy kept none here (no process that busy): its search is held by the unit tests only.

Accepted: rounds 3, 4 and 5 clean in a row.
## Released

- `f8207aa` on `main`; CI passed on Windows, macOS and Linux. Tag `procs-v0.6.0` pushed alone; the Release run passed at its first try.
- The Release: not a draft, 5 files, the 4 programs' hashes as `SHA256SUMS.txt` says, its notes from `procs/docs/release-0.6.0.md` (35 lines). `plugins.json` (`302c09f`, by the Release run): procs 0.6.0, its 4 hashes those of the programs downloaded.