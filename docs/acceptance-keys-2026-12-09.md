# Acceptance: keys UnifyTerm 0.37 takes first (ssh 0.1.2, db 0.1.2, mcp 0.3.1), 2026-12-09

## What was found, and where it came from

UnifyTerm's own pane found two faults while it recorded the plugins' video with UnifyTerm 0.37.0:

1. ssh: Start in Tunnels had key `s`. Since 0.37, `s` in a table is UnifyTerm's sort, which it takes
   first: `s` sorted the table, and the tunnel stayed stopped.
2. mcp: the details of a server whose probe failed showed "Probed <time>" and, below it, "Never probed.
   Press p …".

`ut plugin check` (0.37.0) over all 14 plugins then found more keys of the same kind: ssh `o` (Quick
connect; Hosts is a tree, `o` folds a row), db `f` (Preview with a filter; the next filter everywhere)
and `q` (Run a statement; leave everywhere). The tests found one more, db `t` (Open in a terminal;
Tables is a tree, `t` switches tree and flat rows). files `h` is the known and designed one
(UnifyTerm 0.36: `h` on the list is the plugin's).

- One case or shared? Shared for the keys: every plugin's key check used the key table of the
  UnifyTerm its test client is pinned to (0.26 to 0.36), not the newest; ssh's and db's tests had
  no key check at all. The mcp note is one case: a missed state (probed, never answered).
- Structure or a missed edge? The keys: structure. The check of "no key is taken first" must use the
  newest UnifyTerm's table, in one place: new crate `testkit` (`ut_testkit::taken_in`, UnifyTerm
  v0.37.0), used by the key check of all 14 plugins; ssh and db now have one. A newer UnifyTerm is
  checked by moving that one tag. mcp: a missed edge, fixed where it is.
- New faults from the change? The test clients stay at their versions, so every other test reads as
  before. The new keys were checked free in every part of every view (`ut plugin check` 0.37).
  People who learned the old keys: the release notes list each change.

## Rounds

| Round | Perspective | Review | Tests | Counts? |
|---|---|---|---|---|
| 1 | Static consistency: docs and texts against the code | Found: docs/design-db.md (`t`, `f`, `q`) and docs/design-ssh.md (`o`, `s`) still had the old keys; design-mcp.md did not say the new note. Fixed (e225593). READMEs, demo README, words: no old key left (searched). `xtask check --tag` for the 3 tags: ok. `ut plugin check` 0.37 of 14 debug builds: 13 clean, files `h` (designed). | Windows 676 passed 0 failed (251 s); Linux (WSL) 679 passed 0 failed (216 s); Mac 35 suites ok, exit 0 (319 s) | No (review found) |
| 2 | Mechanism alive: put each fault back, a test must fail; code correctness of each state | Mutants (keys037-mutants.ps1): 8 of 8 caught: ssh start `s`, ssh quick `o`, db filter `f`, db run `q`, db terminal `t`, docker start `s` (an old check, now against 0.37), mcp note back to "Never probed", mcp note shown for a server never probed. Found: the new mcp note said "No probe has had an answer from the server", false after a sign-in probe (the server answered, asking for a sign-in). Now "No probe has brought back what the server is and what tools it has yet" (zh the same); the sign-in test checks it. | mcp 66 passed 0 failed after the fix | No (review found) |
| 3 | Boundary: older UnifyTerm, empty and odd states | The new keys (`u` `C` `V` `r` `T`) against the key tables of UnifyTerm 0.25, 0.26, 0.30, 0.32, 0.36, 0.37: only `V` is taken ("select lines"), in an inbox's conversation, which db has not; so none is taken where the actions are, on any version. mcp: a server whose id another server took still says "Never probed" (test `a_probe_stays_with_its_server…`); probed then changed again says the new note (new assertion). Nothing found. | Windows 676 passed 0 failed (265 s); Linux 679 passed 0 failed (214 s); Mac 678 passed 0 failed (238 s) | Yes (1) |
| 4 | Invariants and reproducibility | Every plugin's key check goes through `ut_testkit::taken_in` (14 of 14; no call to an old table left), each on a manifest at or above the version that changes that plugin's actions and views (rss 0.22, github 0.26, files 0.36, docker 0.26, procs 0.26, mcp 0.30, db/ssh 0.30; ics 0.21 and feishu 0.11: their later gates change components and rich text, not actions). `ut plugin check` 0.37 run 5 times for ssh, db, mcp: 1 output each (the `hello N ms` line dropped; the first try's filter missed its extra spaces: a check-script fault, fixed). Nothing found. | Running at release (see below) | Review clean |

## Release decision

The person decided on 2026-12-09 to release after round 3 (clean on three systems) and round 4's clean review, without waiting for rounds 4 and 5 to finish. The round 4 test runs went on; their results are below.
