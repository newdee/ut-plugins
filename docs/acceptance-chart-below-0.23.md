# procs 0.4.0, docker 0.3.0: a chart below the table (UnifyTerm 0.23)

UnifyTerm 0.23.0 (`docs/plan-plugins.md` section 17; keepane #80 to #84) draws a table with a chart below it: `components` `[table, detail, chart]`, the chart described by the view's `chart`, read with `series/list {view, item}`; `"follows": "row"` gives `item` = the row at the cursor, read again as it moves. Points go only to series the chart shows (by id); the first answer for a row must list its series (points may be none). The side column draws such a view's rows only.

What changed:

- `kit::series::Told::read_anew`: a view read whole again has only what that answer gave. A table's chart is read again at each move of the cursor: with `read` (which keeps what a series had been told), the points an answer gave would be told again (UnifyTerm's `Chart::push` adds them, with no check for the same time twice), and every row ever shown would stay told.
- procs, to UnifyTerm 0.23 or later: the processes view has `components` table, detail, chart (`follows: row`) and a `chart` (the CPU's); `series/list {view: "processes", item}` answers the process at the cursor's CPU and the machine's (`machine`, the same id at every row), read anew. `kind: table` stays.
- docker, to UnifyTerm 0.23 or later: the containers view likewise; its chart is the container at the cursor's CPU with its marks. A container never seen running is listed with no point, by the name the containers' list gives (else its id), so its first points are drawn when it runs.
- The test client is at tag `v0.23.0` in all 6 plugins.

## Before the rounds: what was found and fixed

- **procs and docker named a chart's view by its kind** (`cpu`), so what the processes and containers views were told would have gone to the CPU chart's name: they are now told by their own view's id.
- **docker left out a series with no point**; the row at the cursor's is now given always.
- **docker's tests hung** (twice, while mutations ran, each time ending the session): the new test dropped a client of UnifyTerm 0.22 without `shutdown`. Killed, the plugin left the fake docker it had started (`docker stats`) running, holding the test's output open, so `cargo test` waited for it for ever. The test's fault (every other test shuts down; `the_programs_it_started_end_with_it` covers a plugin shut down). Both new tests now shut down. The orphans left by the hangs were ended; one of them held `fake_docker.exe`, so the next build could not replace it, and 3 mutations "failed" in 4 seconds with no test run: not counted, run again.
- **A mutation left in place twice** (C8, when the session ended with it applied): put back by hand both times, each checked by its text found once.
- **C8 (renamed: tell the containers view) was not caught**: it was a second telling. A round and a refresh tell the containers view after each read of the containers, the read that finds a rename among them. The line was taken out.

## Round 1 (clean 1): the mechanism alive

- Mutations 8 made, 8 caught: C1 `read_anew` forgets nothing (kit test), C2 procs's row chart read the old way, C3 its chart not described, C4 not answered, C5 docker's row never seen gives no series, C6 named by its id, C7 read the old way, C9 not answered (the procs and docker 0.23 tests). No program of the tests left running after.
- fmt 0; clippy 0; the workspace 220 passed, 0 failed, 7 ignored.

## Round 2 (clean 2): static consistency

- `cargo xtask check` passed for `procs-v0.4.0` and `docker-v0.3.0`. Private scan: 10203 lines, 0 found.
- Each line of the notes held against a test or UnifyTerm's spec. docker's "with its marks" had no test: added to `changes_are_marked_and_old_ones_forgotten` (the row's own marks, its series named with no point); it passed at once. A check's gap: counted.

## Round 3 (clean 3): edges and the same output again

- `row_series` with no row (nothing), a short id (the same series), an id never seen and no name (by its id). One expectation of the check was wrong (a name for a container that never had a point: the charts keep names only with points, the plugin gives the list's name): the check corrected.
- kit, procs and docker tests 3 times: exit 0 each; the same 78 lines, hash `1E-77-B9-5C-CD-DD`; no program of the tests left running after any.

Accepted: rounds 1, 2 and 3 clean in a row. CI on the commit before the tags.

## CI on `22d20ca`, and rounds 4 to 6

- macOS passed. Windows and Linux: **found**: the procs 0.23 test listed a process's row, and the chart's answer for it had the machine's series only. `rows/list` may sample by itself (before the window's run watches), and only that run records samples into the charts: a row can be shown before the charts know it, and 0.23 drops the points of a series the first answer did not list. One place (docker's row chart gives a series with no point already), an edge between two samplers. Fixed: a row the charts have not recorded is given a series with no point, titled as the table names it (`charts::title_of`, which the charts' own record uses too), and followed, so its first point is told as it comes. Test `a_row_the_charts_have_not_seen_yet_is_given_and_told_from_its_first_point`.

### Round 4 (clean 1): the mechanism alive

- Mutations 9 made (the 8, and C10: a row not recorded given no series), 9 caught. No program of the tests left running.
- fmt 0; clippy 0; the workspace 221 passed, 0 failed, 7 ignored.

### Round 5 (clean 2): static consistency

- `cargo xtask check` passed for both tags. Private scan of the commit and the change: 1260 lines, 0 found. The change is procs's charts and main; its words say what it does.

### Round 6 (clean 3): the same output again

- kit, procs and docker tests 3 times: exit 0 each, 79 lines, hash `3E-92-E2-43-94-13`; no program of the tests left running.

Accepted again: rounds 4, 5 and 6 clean in a row.
