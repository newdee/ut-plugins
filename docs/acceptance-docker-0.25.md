# docker 0.4.0: the containers under their Compose projects, under their numbers (UnifyTerm 0.25)

UnifyTerm 0.25.0 (its `docs/plan-plugins.md`, section 19.5): "docker: the containers table `"tree": true`, the Compose projects as parent rows; the view gets `stats` (running, stopped, total CPU)". Stats only for a host of 0.25.0 or later (unifyterm #105). The person said: go on with docker 0.25 (2026-12-04).

What changed:

- `docker/src/main.rs`:
  - With UnifyTerm 0.25 (`grouped`): each Compose project is a row, id `compose:<project>` (no container's id or name has a colon), before the first of its containers shown; its containers carry `parent`. Its state: how many of all its containers run (`2/3 running`), red when one is unhealthy or dead, green when all run, yellow when some do, faint when none does. Its CPU and memory: its running containers' added up.
  - A search finds a container by its project's name too; a container found comes with its project's row.
  - `stats` first in the components, and `stats/get`: running, stopped (not running, as the filter Stopped), CPU (a share of the engine), memory; of the project filtered on, else of every container. Refused for another view or an older UnifyTerm.
  - A project's row: its details list its containers' states; restart, stop and start act on each of its containers, each once; logs, the shell and the charts refuse it (`a_project`). The chart below draws each of its containers' CPU.
  - Older UnifyTerm: no project rows, no `parent`, no `tree` written: the manifest and the rows as 0.3.0's.
- `docker/src/charts.rs`: `row_series` takes the row's containers (one, or a project's), each once, with the marks of each.
- `docker/src/engine.rs`: `docker stats` lines read with the codes after the JSON passed over (Docker 27, below).
- `docker/examples/fake_docker.rs`: writes `docker stats` as Docker 27 does; actions change the world under a lock (one not taken in 5 s fails, naming its holder; a refusal takes none); `stats` and `logs -f` end when their test's folder is gone.

## Before the rounds

- **Found, the code's (pre-existing since 0.1): Docker 27 gave no CPU or memory.** Read live on this machine (Docker 27.5.1): `docker stats` writes `ESC[J ESC[H` before a round, `ESC[K` after each JSON, and an `ESC[K` line. `usage_line` read from the first `{` to the end of the line, so serde refused every line: the CPU and memory columns and the charts were empty. One place (no other code reads docker's terminal output); a structural assumption (the line is codes, then JSON) wrong: the first JSON value is read now (serde's stream reader), what follows passed over. The fake docker writes as Docker 27 does, so the plugin's tests read it so.
- **Found, the code's (new): the numbers' CPU was `-0.0`** with nothing running: Rust's `f64` `sum` of nothing is `-0.0`, written so. Both sums are a fold from 0.0; a unit test (none running: `0.0`), which fails with `sum`.
- **Found, the test's: the fake docker lost writes.** Restart, stop and start run at once; each fake call read the world, changed it and wrote it back, so the last undid the others (the 0.25 test failed 2 of 6 runs: one container left running). A lock around the read, change and write; the test checks every container's state after. 8 of 8 runs passed after.
- **Changed after a review:** the table wrote `"tree": false` to 0.23 and 0.24, which 0.3.0 did not. Written for 0.25 only. UnifyTerm's client reads `tree: false` and no `tree` the same, so a check on its types could not tell (tried: the test passed with `tree: false`); the test reads the manifest raw (one `initialize` line), and fails with `tree: false`.
- Live on this machine as UnifyTerm 0.25: two throwaway containers from a local image (`busybox:1.36`, `--pull never`), labelled as a project: the project's row first, `1/2 running` yellow, its two under it, the other two containers at the top; the numbers `Running=1 Stopped=3 CPU=0.0 Memory=524288` (512 KiB, as `docker stats` said), of the project `1 1`; its details both states. The two removed by id after; the engine as before (2 containers).
- The Mac (Rust 1.100.1, as CI): clippy of the workspace 0; docker's tests 3 runs, 13 + 16 passed each.
- Mutations before the rounds (not counted), 13: D1 to D11 in `main.rs` (no project rows, no `parent`, the search not by project, a project green when some run, an unhealthy one not red, the numbers not of the project filtered on, a container acted on twice, a project's row taken as a container, the numbers for 0.24, `tree` for 0.24, the chart below a project's first container only), D12 (`docker stats` read to the line's end, as before), D13 (a container's series twice). 11 caught. Not caught, gaps in the test's world: D3 (every shop container's name has "shop", so a search for the project found them by name), D4 (shop had an unhealthy container: red hid the colors). The 0.25 test now changes the world: db healthy (shop `2/3` yellow), grafana in a project `monitoring` (`1/1` green), and a search for "monitor" finds it by its project alone.
- **Found, the test's: a failed test left the fake `docker stats` running for ever**, holding the test's error output open, so the mutation run waited 17 minutes (two left from 18:56, stopped by hand). With no container running it writes nothing, so it never learned its reader was gone. The fake's `stats` and `logs -f` loops end when the test's folder is gone (the folder goes when the test ends, failed or not). As procs's round 7 (2026-12-04 lesson: a child of a test needs an end).

## Round 1 (clean 1): the mechanism

- Mutations 13, D1 to D13 as before the rounds: 13 caught, each by a test failing by name (D3, D4 by the 0.25 test's changed world); every original text back after; no fake docker left (0 `fake_docker` processes after).

## Round 2 (found; not counted): edges and odd input

- An odd world as UnifyTerm 0.25 (a scratch test, not kept): projects `""`, `"   "`, `"All"`, `"a:b"`, `"商店"`, and 300 containers in 60 projects. 370 rows read in 8.2 ms, a filter in 0.24 to 0.33 ms; searches `p1` (66 rows), `商`, `:`, `zz` (none): no row without its parent's row.
- **Found, the code's: a blank project label made a project's row with no name**, and (since 0.1) a blank filter. The label is read on one line and trimmed, a blank one is none (in `engine.rs`, where it is read: the rows, the filters and the numbers take the same text). A unit test: `"  "` none, `" two\nlines "` as `two lines`.
- **Found, the code's: a project no longer there was "a Compose project: choose one of its containers"** (row/get, restart on `compose:nope`). It is "no such container: compose:nope" now; the 0.25 test asks both.
- After: 368 rows, 63 projects' (the two blank ones none), `compose:nope` and `compose:` "no such container", `compose:a:b` acted on its one.
- Not changed, since 0.1: a project named as a filter (`All`) has its filter hidden by the filter. Compose's names are lowercase, so only a label set by hand meets it.

## Second count

### Round 1 (clean): the mechanism of round 2's fixes

- Mutations 3: E1 (a blank project kept), E2 (a project not put on one line), E3 (a project gone named a project): 3 caught (E1, E2 by the unit test; E3 by the 0.25 test). E3 was first not applied: its text in the list was not as `cargo fmt` had written it (the list's error, not the code's); applied with the text as written. No fake docker left.
- The workspace: 244 passed, 0 failed, 7 ignored.

### Round 2 (found; not counted): reproducibility

- **Found, the tests': nothing read the 0.25 rows twice.** The byte-for-byte test ran as UnifyTerm 0.15 only: no project's row, details or numbers. It runs as 0.25 too now (3 runs: the rows, five details with the project's, the numbers; more than 2500 bytes each), and passed.

## Third count

### Round 1 (clean 1): reproducibility

- Windows: docker's tests 5 runs, 14 + 16 passed each (11.8 to 11.9 s); 0 `fake_docker` left.
- The Mac (375067f, Rust 1.100.1): clippy of the workspace 0; docker's tests 3 runs, 14 + 16 passed each (12.4 to 12.6 s).
- The Mac had 2 fake `docker stats` left, not this code's: both started at 18:47:47 and 18:48:00, 39 minutes before these runs, by the run at f347cc7 (its fake had no end yet; their folders gone); the 3 runs here added none (2 before, 2 after). Ended by hand: 0 left.

### Round 2 (clean 2): static consistency

- The README's, the release notes' and the code's claims, each read against the code: the project's colors and `2/3 running` (`project_row`), the search by project (`rows`), the numbers' scope (`stats`), `l`, `e`, `c`, `m` refusing a project (`container()`), each container once (`act`), the chart below (`containers_of_row`). Against UnifyTerm's section 19: the numbers' kinds (`number`, `share`, `bytes`) are of 19.2's; a project's row marked acts on its containers (19.1); `tree`, `parent` and `stats` only for 0.25 (19.5 lets `tree` and `parent` go to all; no project rows before 0.25, so no `parent` either).
- The private scan of the diff from main: 0 hits. `cargo fmt --check` 0; `cargo xtask check --tag docker-v0.4.0`: ok.

### Round 3 (found; not counted): the code's correctness (error paths)

- **Found, the test's: the fake docker's lock went on without being taken.** After 5 s of trying it acted anyway, and removed the lock it did not hold after: the lost writes again, without a word. One other lock in the repo (`kit/src/sources.rs`) fails out loud after its wait; the fake's does too now (says so, exits 1). Tried: a lock held by another, the fake `stop` exits 1 after 6 s, the world unchanged, the lock kept; without it, the container stopped and the lock gone.

## Fourth count

### Round 1 (found; not counted): reproducibility

- Windows: docker's tests 3 runs, 14 + 16 passed each; the workspace: stopped at docker's tests, 1 failed. The Mac (23d67af): clippy 0; docker's tests 3 runs, the first with 1 failed (`the_marked_containers_are_restarted_stopped_and_started_each`), the other two passed.
- **Found, the test's: a refused action left the fake's lock held.** The refused `docker stop` exited (`process::exit`, which runs no `Drop`) holding the lock, so the other `stop` running at once waited. Before round 3's change it took the lock after 5 s and the test passed 5 s slower; since, it fails (3 of 46 runs: "world.lock still held after 5 s"). One such place (the only `exit` while the lock is held; no other fake has a lock); structural (a guard's `Drop` and `exit` do not go together): the refusal is decided before the lock (it changes nothing). The lock now names its holder, and the doc comment says what it does (it said a lock left behind was taken anyway).
- Tried: a refused `stop`, no lock left; a `stop` after it, done in 15 ms; a lock held by another, "still held after 5 s, by 4242 [...]". The test 40 runs: 40 passed, 0.24 to 0.48 s.
- Not the code's: 21 runs of the one test first gave the old fake: `cargo test --test plugin` builds no example (the fake is one). The examples are built first now (`cargo build --examples`).

## Fifth count

### Round 1 (clean 1): reproducibility

- Windows: docker's tests 5 runs, 14 + 16 passed each (11.72 to 11.90 s); the workspace 244 passed, 0 failed, 7 ignored; 0 `fake_docker` left.
- The Mac (ddc0d10, Rust 1.100.1): clippy of the workspace exit 0; docker's tests 5 runs, 14 + 16 passed each (12.4 to 13.1 s); 0 `fake_docker` left.

### Round 2 (clean 2): the mechanism

- Mutations 16 on the code as it is: D1 to D13, E1 to E3 (D8's text as `container()` reads now: a project's id not seen as one). 16 caught, each by a test failing by name; the tree clean after; 0 `fake_docker` left.

### Round 3 (clean 3): the code's correctness

- Read: `rows`, `project_row`, `stats`, `container`, `row`, `act`, `series` in `main.rs`; `row_series`, `marks_of` in `charts.rs`; `usage_line` and the project's label in `engine.rs`; the fake's lock. Error paths: the engine not reached with nothing kept (rows and numbers refused with why); a project gone (no such container); a container refused among others (named, the others act, all-or-nothing on unknown ids as 0.3.0). No lock held across a call to docker; each container acted on once. Series: no limit in UnifyTerm's `series/list` (section 6), so a project of many containers gives each. Nothing found.
- Tests: docker's built for release, 14 + 16 passed; the workspace 244 passed, 0 failed, 7 ignored.

Accepted: three clean rounds in a row (reproducibility, the mechanism, the code's correctness).
Released: `docker-v0.4.0` (6cbd603, 2026-12-04), after CI passed on main (run 47328900798). Release run 47329550915 passed; the release: not a draft, 5 files, the 4 programs' hashes as `SHA256SUMS.txt` says, the notes in place (41 lines); `plugins.json` at 0.4.0 (578fac1).
