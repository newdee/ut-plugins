# github 0.4.0: a pull request's Actions as a timeline

## Why

The person's order of 2026-12-04 (UnifyTerm 0.26, plan 20.8): after the docker timeline (docker 0.6.0), the github Actions timeline, its own release: "the latest run of the PR at the cursor (a key on the PR row opens its job/step timeline); no new setting". Only for UnifyTerm 0.26 or later (agreed with unifyterm, #167).

## The design, and what it rests on

- **What "the latest run" is taken as (an assumption, said to the person; confirmed by the person on 2026-12-05):** the newest run of each workflow on the pull request's newest commit, not only the newest run of all. A pull request's checks are often several workflows (CI, Lint, CodeQL); the newest run alone would hide a failed one that started a moment earlier. With one workflow the two are the same. A push's and a pull request's run of one workflow on one commit are both kept (both are checks), named `CI · push`, `CI · pull_request`.
- **Rows:** a run (its workflow's name, `(attempt 2)` when run again), its jobs under it, each job's steps under the job. A run's row has no segments (UnifyTerm draws its jobs' most pressing state at each moment), unless it has no job yet.
- **States** (the rule `actions`, least pressing first): skipped, success, queued, cancelled, running, failure; colors faint, green, faint, yellow, blue, red. GitHub's words: success and neutral are success; skipped and stale skipped; action_required queued (waiting for someone); any other conclusion failure (failure, timed_out, startup_failure, a new word).
- **A job's wait (checked on real data, this repository's runs):** a macOS job of attempt 2 was made at 20:03:24, `started_at` 20:13:28, its first step 20:13:29: `started_at` is when a runner took it, so the wait is `created_at` to `started_at`. A job carried over from attempt 1 into attempt 2 was made at 20:03:24 with `started_at` 19:46:47 (its first times): its begin is the earlier of the two, and it has no wait. A job cancelled after 15 min in the queue had `started_at` equal to `created_at`, no steps and no runner: drawn as queued for its whole wait, then the cancel. Whether a job ran is told by its runner (`runner_name`) or its steps, not by its steps alone (see "Before the rounds").
- **Source:** gh's REST calls: `gh pr view --json headRefOid`, `gh api repos/<repo>/actions/runs?head_sha=<sha>&per_page=100`, and each kept run's `gh api repos/<repo>/actions/runs/<id>/jobs?per_page=100` (the run's latest attempt), the jobs of all runs at once. `gh run view --json jobs` has no `created_at` (no wait), so it is not used. Each call took 1.8 to 2.2 s (3 times each, a public pull request); the whole read 5.6 s.
- **Not waiting:** reads are kept by pull request (16). A timeline is answered from what is kept; one older than 10 s (60 s when every run has ended; never 60 with no runs: a commit's runs begin a moment after it is pushed) is read again in the background, and `view/changed` is told only when the read differs. The first read of a pull request is waited for up to 8 s (the kit's `ASKED_WITHIN`; UnifyTerm waits 10; 6 s until the fourth count, see there); a slower one is refused with "Reading this pull request's Actions…" and told when it is in. An ended run's jobs are kept (64 runs) and never read again.
- **Keys:** `A` on a pull request's row (both lists; free on an inbox's rows) answers `open` of the view `actions` with the pull request's id; `w` on the timeline opens the page of a run, a job, or a job at its step (`#step:N:1`); `o` is UnifyTerm's on a timeline (folding). The lists' item and thread actions (C a r o) get `views: [inbox, prs]` for 0.26: on the timeline their item would be a run or a job. `R` (on every view) also makes every kept read old.
- **Older hosts:** nothing of this in the manifest, `spans/list` no method (as 0.3.0), the actions `actions` and `open_run` "no action" (as 0.3.0), GitHub not asked.

Shannon's methods used: simplify (one view opened from a row, no new setting, no agents' tool); similar problem (github 0.3.0's diff: read in the background, kept, told when in); inversion (from "what would make a bar lie" to the three checks on real data: what `started_at` means, a carried job's times, a job cancelled in the queue).

- **New risk looked at:** a request held up to 8 s (thread/get already reads gh for up to 8 s on the same path); threads (one read a pull request at a time; the jobs' reads joined before the read ends); memory (16 reads, 64 runs' jobs, 100 runs and 100 jobs a call, 2000 rows); the lists' actions changed only for 0.26.

## Before the rounds

- Unit tests with the module: 7 (states, a job's wait, steps, rows, keeping, freshness). Plugin tests: 3 (as 0.26: the view, the rule, the actions, the rows, kept, the pages, a refresh read again with an ended run's jobs not read again; as 0.25: nothing of it; no runs, a failed read, a slow read).
- Found by my tests, my expectations: a test loop waited for "Release:" to go, which stays (it became a parent row); a job's 2-second wait was left out of an expected line. The tests' faults.
- **Found by the comparison with the released 0.3.0 (code): a job that ended with no steps was drawn as never ran** (queued, then an instant success), though it ran from its `started_at`. The rule "no steps: never ran" was a guess; the data says a job that never ran has no runner. Classified: one place (`job_pieces`), an edge case. Fixed (`Job::ran`: steps or a runner), unit test.
- **Found by my review (code): a read with no runs counted as "every run ended"** (`all` of nothing is true), so a just-pushed pull request would be read again only after 60 s. Fixed, unit test.
- Mutations 24 (not counted): 23 caught at first; G4 (a job's begin from `created_at` only) not caught: no test had a job carried over that never ran. Added (a skipped job carried into attempt 2 is drawn where it was skipped); G4 caught. 24 of 24.
- Against the released 0.3.0 program (Windows, hash as `SHA256SUMS.txt`), with a pretend gh, run for tools, the version field set alike: as UnifyTerm 0.11, 0.14, 0.20, 0.22, 0.24, 0.25, in English and Chinese: the manifest, a pull request's thread, an issue's, the notifications tool, `spans/list`, the actions `actions` and `open_run`: 84 of 84 byte for byte alike. As 0.26: the threads and the tool alike (6 of 6); the manifest, `spans/list` and the two actions differ as meant. The 0.26 manifest's structural diff: `views: [inbox, prs]` on the 4 item and thread actions, the actions `actions` (A) and `open_run` (w), the rule `actions`, the view `actions` (timeline, from-item, refresh 15). My comparison script first read a `view/changed` line as an answer (the script's fault, fixed: answers only).
- `ut plugin check` with UnifyTerm 0.26.0 (3b0afd4): the view `actions` (timeline, opened from a row), `rules actions (6 states)`, the actions A and w; nothing left out.
- Real GitHub, read only, a scratch test not kept, as UnifyTerm 0.26 in Chinese: the public pull request cli/cli#15246: 3 runs (Code Scanning, Lint, Unit and Integration Tests), 109 rows, waits shown (排队 2 to 4 s before each job), skipped steps (已跳过), first answer after 5.56 s, again 7.7 ms (kept). cli/cli#1 (no runs on its commit): "这个 PR 的最新提交上没有 Actions 运行" after 3.5 s.
- The workspace on Windows: 280 passed, 0 failed, 7 ignored; clippy and fmt clean.

## The first count

### Round 1 (clean 1): static consistency

- Read against the code: the README (intro, Needs, the rows `A`, `w`, `R`, "How it reads GitHub", Tests), the release notes, the crate's description, the module and function comments, the fake's header. Every constant (`VIEW`, `RULE`, `REFRESH`, `FRESH_*`, `FIRST_WAIT`, `READ_WITHIN`, `KEPT_MOST`, `DONE_KEPT_MOST`, `PAGE`, `ROWS_MOST`) and every new word is used. The workspace after the last change: 280 passed, 0 failed.

### Round 2 (clean 2): reproducibility

- Windows: github's tests 5 runs, each 22 + 19 passed; the 0.26 test alone 10 of 10. The Mac (6461b61, Rust 1.100.1): clippy of the workspace 0; github's tests 5 runs, each 22 + 19 passed; the 0.26 test alone 10 of 10. The new program against itself, fresh processes, as 0.25 and 0.26, 3 passes: 28 of 28 answers byte for byte alike each time.

### Round 3 (found; the count starts again): edges

A scratch test, not kept, with the pretend gh, as UnifyTerm 0.26:

- Odd items: `o/r#0`, `o/r`, `o/r#abc`, `-o/r#1`: "no pull request". **Found: `../x#1` was taken** and asked of gh. `Target::named` (shared by threads, actions and tools since 0.1.0) let a name be only dots; the new code puts the repository into a REST address (`repos/../x/...`). Classified: common (one shared parser, every caller), an edge left out. Fixed at the parser: a part of only dots is no name (GitHub allows none). Unit test: `../x#1`, `o/..#1`, `./r#1`.
- A head that is not a commit's (`not-hex; rm`): "gh gave no head commit". Signed out: "the Actions could not be read: gh is not signed in". A proxy's page: "gh pr printed no JSON". A run's jobs gone (404): the read refused with GitHub's words (kept as it is: true and short-lived; the next read 10 s later).
- **Found: one `null` lost the whole timeline** (`name: null` on a job: "invalid type: null, expected a string"). GitHub's schema lets a run's `name` be null; serde's `default` covers a missing field, not a null one. Classified: structural (every field read had the same assumption). Fixed in one place: every field GitHub may leave empty reads null as missing (`or_default`); a run's attempt none is the first; a run with no name is named by its workflow's file, else its number. Unit test `a_null_reads_as_nothing_and_a_run_with_no_name_is_named_by_its_file`; it found at once that two runs with no name got an empty `· ` (the twin check compared the raw names): fixed, comparing the names shown, and the event only when there is one.
- 30 workflows of 100 jobs of 10 steps: 2,000 rows (cut there), the first answer 1.02 s, again 0.18 s.

## The second count

### Round 1 (found; the count starts again): the mechanism

- Mutations G1 to G24 again (G22 written for the attempt now optional) and 4 for the fixes (G25 a name of dots taken, G26 a null not read as nothing, G27 an empty event said, G28 no file for a nameless run): 27 of 28 caught. **Found: G27 not caught**: no test had two runs of one name with no event (the null test's two runs had different names). A test left out: added (`CI` with no event and `CI · push`); G27 caught.

## The third count

### Round 1 (clean 1): the mechanism

- Against the released 0.3.0 (the shared parser changed): as UnifyTerm 0.11 to 0.25, 84 of 84 answers byte for byte alike; as 0.26 the 6 alike, the rest differing as meant. Mutations G1 to G28 on this code: 28 of 28 caught, the tree clean after each group. The workspace: 281 passed, 0 failed; clippy and fmt clean.

### Round 2 (clean 2): reproducibility

- The Mac (a9711ad, Rust 1.100.1): clippy 0; github's tests 5 runs, each 23 + 19 passed; the two slow-read tests 10 runs, 10 passed. Windows: 5 runs, each 23 + 19; the slow tests 10 of 10. The new program against itself, 3 passes: 28 of 28 alike.

### Round 3 (found; the count starts again): edges

- The edge scratch again (odd items, an odd head, signed out, a proxy's page, a run's jobs gone, nulls, 2,000 rows): each as fixed (`../x#1`: no pull request; nulls read; 2,000 rows 1.11 s, again 0.18 s).
- Real GitHub data, this repository's run 47411820777 (attempt 2), its run and jobs as GitHub gave them put in the pretend gh's world: `CI (attempt 2)`; `test (macos-latest)` queued 20:03:24 to 20:13:28, success to 20:15:58; ubuntu and windows (carried over) success 19:46:47 to 19:48:39 and 19:49:56; 34 rows.
- **Found by review: `R` might not make a read old** within 60 s of the machine's start: `forget` set the read's time 60 s back with `Instant::checked_sub`, which fails that early (then nothing changed). Classified: one place, an edge case. Fixed: a read made old is marked old (a flag), not given a false time; a new read is not old. Unit test (kept, fresh; forgotten, not fresh).
- **Found by a live check: the first read of a real pull request was refused.** cli/cli#15246 through real gh, the first `spans/list`: "Reading this pull request's Actions…" after 6.0 s (the read itself took longer than the 5.56 s seen before the rounds). The wait of 6 s was a guess from one measure, with no margin. Classified: one place; the root: the wait was not tied to what the host allows. Fixed: the first read is waited for the kit's `ASKED_WITHIN` (8 s, as docker's first read; UnifyTerm waits 10). The slow test's gh made slower to match (3 calls of 3 s). Live again, 3 fresh starts: 110 rows after 5.82, 7.69 and 7.48 s; cli/cli#1 "no runs" after 3.87 s. A read slower than 8 s is still said to be reading and filled in when in (the slow test). README and release notes: 5.6 to 7.7 s, waited up to 8.
- Also live: a kept read older than 10 s answered at once (110 rows, 9 ms), read again in the background, and `view/changed` told once.

## The fifth count

### Round 1 (clean 1): the mechanism

- The slow test now also asks, with gh slowed to 3 s a call, a pull request with no runs (two calls, 6 s and more, under the 8 s waited): answered "no runs", not "reading". Mutations G1 to G30 and G31 (the first read waited 6 s): 31 of 31 caught; G31 by the slow test. G19's text in my list still said 6 s (my list's fault: not applied); written for `ASKED_WITHIN`, run again: caught.
- Against the released 0.3.0: as UnifyTerm 0.11 to 0.25, 84 of 84 answers byte for byte alike; as 0.26 the 6 alike. The workspace: 281 passed, 0 failed; clippy and fmt clean.

### Round 2 (clean 2): reproducibility

- The Mac (3a1191e, Rust 1.100.1): clippy 0; github's tests 5 runs, each 23 + 19 passed; the two slow-read tests 10 runs, 10 passed (the new 6 s read under the 8 s wait each time). Windows: 5 runs, each 23 + 19; the slow tests 10 of 10. The new program against itself, 3 passes: 28 of 28 alike.

### Round 3 (clean 3): edges, errors, threads

- The edge scratch again: odd items (5 refused "no pull request", `../x#1` among them), an odd head, signed out, a proxy's page, a run's jobs gone, nulls (read: a run `CI`, a job with no name, a step `x y`), 2,000 rows after 1.01 s, again 0.18 s.
- Live, real gh, 3 fresh starts on cli/cli#15246: 110 rows after 6.63, 6.68 and 5.74 s (under the 8 s); cli/cli#1 "no runs" after 3.51 s.
- Read for threads and errors: a read is started once per pull request (`reading`), its waiters woken by `notify_all` when kept; a failed jobs read ends the read with its reason, the other jobs' threads end by themselves; a jobs thread that panics is a reason, not a panic; the ended runs' jobs kept 64 at most, reads 16. A read in flight when `R` is pressed is kept as new (it began less than a read's time before): left as it is. A job with no name gets an empty label (GitHub's schema requires a job's name): left as it is.

Three rounds in a row with nothing found: accepted.

## Released

- Merged into main (fast-forward), `cargo xtask check --tag github-v0.4.0` clean; CI on main 3f834f9 (run 47479631612): success on Windows, macOS and Linux. Tag `github-v0.4.0` (annotated); Release run 47479931096: success (check, 3 tests, 4 builds, release).
- The release: 4 programs and `SHA256SUMS.txt`, each program's hash as written; the notes are `github/docs/release-0.4.0.md` (2,804 characters). The bot's `plugins.json` (75187d0): github 0.4.0, its 4 builds.
- `ut plugin check` (UnifyTerm 0.26.1) on the released Windows program: github 0.4.0, the view `actions` (timeline, opened from a row), rules `actions` (6 states), the actions A and w. On the Mac: the released aarch64 program's hash OK, Mach-O arm64; started as UnifyTerm 0.26: the manifest has version 0.4.0, the timeline view, the rule and `open_run`.
