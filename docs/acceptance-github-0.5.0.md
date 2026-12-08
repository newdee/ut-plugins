# github 0.5.0: the Actions of all your repositories in one table

## Why

The person's order of 2026-12-05 ("这3个都做，做完发版"), the second of three: a table of the recent workflow runs across their repositories, the failed and the waiting first; a run opens as 0.4.0's timeline; `r` reruns its failed jobs, asked first. "Recent": the newest run of each workflow on each branch (the person: "每个 workflow 各自最新，按你的理解就行"). Also the promise to UnifyTerm: the tests on `unifyterm-plugin` v0.26.2, and the README's note on the red "Reading…" of 0.26.0 and 0.26.1.

## The design, and what it rests on

- **Which repositories:** the settings' `actions_repos` (names GitHub would take, each once), else the person's 10 pushed to last (`actions_repo_count`, 1 to 30): `gh api user/repos?sort=pushed&affiliation=owner,collaborator,organization_member`, read again every 10 minutes or on `R`.
- **Which runs:** each repository's latest 30 (`actions/runs?per_page=30&exclude_pull_requests=true`), 5 repositories at once; of those, the newest of each workflow on each branch, so a failure since fixed on its branch is not shown. A pull request's runs are 0.4.0's timeline's (on its row in My PRs).
- **Order:** failed, waiting, running, cancelled, passed, skipped; the newest first within each. A repository whose runs could not be read: a red row first, its details saying why; it keeps the runs read of it before (a read that failed is not "no runs").
- **Reads:** as the timeline's: answered from what was read; a read older than 30 s is read again in the background when a run is going or waiting or the read failed, 120 s when every run has ended; UnifyTerm told only when it changed. The first read waited for up to 8 s ("Reading the workflow runs…"). A run's details: half the answer's time for the first read, the rest for its jobs (`actions/runs/<id>/jobs`).
- **Actions:** `r` reruns the failed jobs (`gh run rerun <id> --failed -R <repo>`; `sends` and `confirm`: UnifyTerm asks first; a run that did not fail is said, nothing sent); `w` the run's page; `A` (0.26) the run's timeline (`open: {view: actions, item: <repo>/runs/<id>}`, read with `gh api repos/<repo>/actions/runs/<id>`); `R`.
- **Hosts:** the table from UnifyTerm 0.15 (tables), its numbers and components from 0.25, `A` from 0.26; with 0.14 or older the manifest and every answer are 0.4.0's.

Shannon's methods used: similar problem (0.4.0's timeline reads and docker's table: kept, read in the background, told when they differ); simplify (one REST call a repository, no GraphQL; the newest run of each workflow and branch rather than a window of time); inversion (what would make the table lie: a failure hidden by a later run on another branch, a read failure shown as "no runs", a fixed failure kept red; each answered above).

New risk looked at: GitHub's rate (10 calls every 30 s while a run goes, and one every 10 minutes for the repositories: about 1,200 an hour of the 5,000 gh's token has; a quarter of that when every run has ended; only while UnifyTerm asks); the threads (one read at a time, `reading`); a rerun is GitHub's own and asked first.

## Before the rounds

- Tests: unit 27 (repositories named, the newest of each workflow and branch, order, filters, lengths, rows, numbers, details, a read standing 30 or 120 s, runs kept over a failed read), plugin 22 (as UnifyTerm 0.26: the table, its order, filters, search, numbers, details with jobs, the unreadable row, `w`, `r` on a passed and on a failed run, `A`, the timeline of a run, an unknown run, `R` reading the repositories again; as 0.15: the repositories named, no numbers, no `A`; as 0.14: no table; every repository unreadable; no runs; a run's details when its jobs are slow).
- Found by my tests, my expectations: jobs with no runner read as never run (the fake's data, not the code: a job's wait is from `created_at` to `started_at` once a runner took it); the words of "every repository unreadable".
- **Found by my review: a run's details could take 30 s** (its jobs read with the background's limit, `READ_WITHIN`), after up to 8 s waiting for the first read; UnifyTerm waits 10 s and then takes the plugin as stuck. Classified: one place, the same root as git 0.1.0's (one answer's time shared by its parts). Fixed: `Board::now` and `jobs_of` take the time they may use; the details give the first read half, the jobs the rest. Plugin test: jobs that take 12 s: the details within 10 s, saying the jobs took too long.
- **Found by my review: a repository not read this time (a network EOF here, once in 4 reads) lost its runs**: its failed run left the table for 30 to 120 s, only the red row standing. Classified: structural (a failed read taken as "no runs"). Fixed: the runs read of it before are kept, the red row says why it was not read now. Unit test.
- Mutations 14: 13 caught at first; `B8` (a read standing 120 s while a run goes) not caught: the rule moved into `stands_for`, unit test, caught. 14 of 14.
- Old hosts against the released 0.4.0 (its Windows program from the release): as UnifyTerm 0.11 and 0.14, the manifest and the Notifications' and My PRs' items: 6,804 bytes each, alike but for the version.
- Read live (the person's own GitHub, read only, a scratch test not kept, in Chinese): 10 repositories, 66 rows (失败 1, 运行中 1, 成功 43, 已跳过 21), none unreadable; the first answer "正在读取 Actions 运行…" at 8.0 s, in at 9.0 s, again in 4 ms; Failed 1, Running 1; a run's details 2.7 s (9 fields, its jobs); its timeline 5 rows in 3.8 s. Earlier, before the fixes: in at 16.8 s; `gh api` of one repository's runs 4.1 to 5.4 s, 375 to 404 KB.

## The first count

### Round 1 (clean 1): static consistency

- Every word used (71 of 71), every constant (37 of 37); the settings the README names are read (`actions_repos`, `actions_repo_count` 1 to 30, with the rest as 0.4.0). The README and the notes read against the code (75e7909): the order of states, the newest of each workflow and branch, the search's fields, 30/120 s, 10 minutes, 5 at once, 8 s and the details' share, the runs kept over a failed read, `r` on a run that did not fail. `cargo fmt --check` 0; clippy of the workspace 0; the workspace's tests 309 passed, 0 failed, 7 ignored.

### Round 2 (clean 2): the mechanisms live (input changed, output changes), and macOS

- Changed one input at a time (a scratch test, not kept, then two kept): `actions_repos = ["acme/web"]`: the one row of acme/web. `actions_repo_count = 1`: all three repositories' rows: **the pretend gh gave every repository whatever `per_page` asked**; the plugin asks GitHub for `per_page=1` (`board.rs`, `repos_now`), and GitHub gives at most that many. The checker's gap, not the code's: the pretend gh now gives `per_page` at most (f5e0c7e), and a plugin test holds the count: acme/app's 4 rows only.
- A newer passing run on `main` put in the world: told (`view/changed` of `runs`) after 30.5 s with no `R` (a run going: 30 s), 700 gone and 710 in. With `R`: my scratch read the rows at once and saw the old ones; by design (as 0.4.0's timeline) `R` answers at once, the read goes on in the background, and UnifyTerm is told when it is in. A plugin test now waits for that: Failed then shows the unreadable row and acme/web's new failure 810, not 700.
- On the Mac (macOS on Apple silicon, f5e0c7e): `cargo +1.100.1 clippy --workspace --all-targets --locked -D warnings` 0; the github tests 3 times: 27 + 24 passed (1 ignored) each, 16.1, 16.0, 16.0 s. A run before that failed all 22 plugin tests at once in 0.00 s: `tempdir()` (plugin.rs:117) could not make a folder in the `TMPDIR` I set, which did not exist yet (my command; the unit tests passed; made, and all passed).
- Windows: the github tests 24 passed, 1 ignored (with the two new ones).

### Round 3 (found a problem: the count starts again): edges and degraded input, reproducibility

- Scratch (not kept), the plugin as UnifyTerm 0.26 starts it:
  - GitHub's list of repositories with `acme/app` twice, `../x`, `a`, a null name, an entry with no name: the bad names left out (4 repositories asked), but **acme/app's runs came twice, rows with the same id twice** (700, 702, 701, 703). The settings' names were made unique (in `Repos::of`, case kept apart); GitHub's list was not, and GitHub's names are the same in any case (`ACME/app` in the settings read acme/app a second time).
  - A repository answering `"not runs"`: a red row, its details "GitHub's workflow runs could not be read: invalid type: string \"not runs\", expected a sequence". A run with every field null: `#900`, empty branch and event, no times; `completed` with no conclusion: failure (as 0.4.0); `waiting`: queued; `startup_failure`: failure; a `created_at` that is not a time: the start from `run_started_at`.
  - `actions_repos` of `acme/app` twice, ` acme/web `, `bad`, `5`, `""`, `../../etc`: acme/app once, acme/web; an empty list: the person's repositories (6 rows); a string, not a list: that one (1 row); `actions_repo_count` 999: 30.
  - 30 repositories of 30 runs each: 420 rows, 77,371 bytes, in 0.75 s the first time; Failed with a search again in 1.2 ms.
  - Three processes, the same world with no run going: rows of 3 filters, every row's details, the numbers: 4,140 bytes each, the same.
- Classified: common (two sources of names, one made unique, and that one by exact text) and structural (uniqueness held at one entry, not where both meet). Fixed at the root: one `unique` (GitHub's names in any case, the first spelling kept, the order kept) for both. Looked at for new bugs: names that were unique come out as before (unit test); a name in two cases is one repository on GitHub, so nothing is lost. Tests: unit (cases, the settings, the order), plugin (GitHub's list naming acme/app twice: each row once, acme/app's runs asked once). Mutations: dropping `unique` and comparing by exact text: 2 of 2 caught.
- Windows: the github tests 28 + 25 passed, 1 ignored; clippy 0.

## The second count

### Round 1 (found problems: the count starts again): code correctness, error paths

Read board.rs and the table's actions in main.rs line by line, and how UnifyTerm takes a refused read (UnifyTerm's source `plugin_view.rs:1059`, `plugin_side.rs:337`: only an answer replaces the rows; a refusal is written in the view's line and the rows stay).

- The search: lowercased in `board_rows` (main.rs:336) before `rows` compares: right.
- Every repository unreadable (offline, signed out): the read is a refusal, UnifyTerm keeps the rows and says why: right. **But the refusal replaced the last good read in the board's one slot**: `w`, `r` and `A` on the rows still shown said "no such run"; and a later read that left a repository unread could not keep its runs (only an `Ok` before was looked at). **The same in 0.4.0's timeline**: a failed read of a pull request's runs replaced them, and `w` on its rows found no page.
- **gh not signed in was said in English, without how to sign in, everywhere but the Notifications' line**: `SignedOut`'s text was fixed in gh.rs ("gh is not signed in"), not the words' `sign_in`. Shown in a pull request, the timeline, the table, agents' tools; in Chinese too. In 0.4.0 already.
- Classified: both common (two stores; every refusal path) and structural: one slot held both "what was read well" and "how the last read went"; a sentence for the person not in words.rs. Fixed at the root: the board keeps `good` beside `read`, the timeline's `Kept` keeps `good` beside `now` (actions and kept runs use it; the table, the timeline and their lines use the latest); `Gh` is made with the words' `sign_in` and `SignedOut` carries it. Looked at for new bugs: a read that goes replaces `good` (a run gone from GitHub is gone from the actions: unit test); the timeline's `changed` is still the latest against the one before; `SignedOut` is still found by type (the Notifications' line, main.rs:882).
- Tests: unit (the timeline: a read, two failures, the page still found; a read with no runs: gone); plugin (a good read; signed out and `R`: refused, saying `gh auth login`; `w` opens the run's page, `A` opens its timeline; signed in, acme/web not read: its row red and its run 800 still there). Mutations 4: the English text back, `good` never kept, the timeline's `good` dropped on a failure, not taken from a read: 4 of 4 caught (the last as a second form; the first form did not compile).
- Windows: the github tests 29 + 26 passed, 1 ignored; clippy 0; fmt 0.

## The third count

### Round 1 (found a problem: the count starts again): static consistency

- The README against the code after d639d01: the unread row and its runs staying, the 8 s, the status line's "gh is not signed in: run gh auth login in a terminal" (now said everywhere): right. Words 71 of 71 used. Hosts the tests start: 0.14, 0.15, 0.24, 0.25, 0.26 (11 tests), as the notes say; 0.11 by the comparison with 0.4.0 before the rounds.
- **The notes' live read was measured before the fixes** ("71 rows, read in 17 seconds; answered again in 3 ms"); after them: 66 rows, in at 9.0 s, again in 4 ms. Fixed (the notes, not the code).
- Workspace: clippy 0; the tests 315 passed, 0 failed, 7 ignored.

## The fourth count

### Round 1 (clean 1): logic and invariants, at every entry

Scratch (not kept), as UnifyTerm 0.26, 0.25, 0.24, 0.15, 0.14 and `ut mcp` start it:

- 5 filters (with a name that is no filter) by 7 searches (none, `acme`, `CI` in capitals, `main`, `gone`, `zzz`, spaces): 35 answers, every row id once in each; each of the 92 rows' details answered.
- `A`, `r`, `w` on the unread row and on an id that is no row: each refused, "No such run: …"; `r` with no item: refused; no rerun sent to gh (0 in the calls), no page opened.
- 0.14: `rows/list` and `stats/get` not methods; 0.15 and 0.24: rows (6), no numbers; 0.25: numbers; `A` on the table only for 0.26. `ut mcp`: rows answered (6); the table not offered to agents (no `agents`), as the README says nothing of it.
- Workspace: the tests 315 passed, 0 failed, 7 ignored (fe71934).

### Round 2 (clean 2): reproducibility, and macOS

- Windows (fe71934): the github tests 5 times running: 29 + 26 passed (1 ignored) each, 17.8, 16.6, 16.1, 16.8, 16.8 s.
- The Mac (fe71934): clippy (`+1.100.1`, the workspace, `-D warnings`) 0; the github tests 3 times: 29 + 26 passed (1 ignored) each, 15.4 s each.
- The same world (no run going) in three processes: the rows of 3 filters, every row's details, the numbers: the same bytes. Kept as a test (the scratch of the first count's round 3 made one): `the_runs_table_gives_the_same_bytes_for_the_same_world`, passed.

### Round 3 (clean 3): the mechanisms on live data, and in Chinese

- The person's own GitHub, read only (scratch, not kept), c4bf652, in Chinese: 10 repositories, 66 rows (失败 1, 成功 44, 已跳过 21), none unreadable; the first answer at 7.2 s with the rows (the first read in by then), again in 1.9 ms; 失败 1, 进行中 0; numbers 失败 1, 运行中 0, 排队 0, 仓库 10; a run's details in 2.1 s (9 fields, its jobs); its timeline 5 rows in 3.9 s.
- In English, `actions_repos` naming this repository and one that does not exist: 2 repositories, 11 rows: 10 runs and 1 red row (unreadable).
- Signed out, in Chinese (the pretend gh): the table "读不到 Actions: gh 没有登录：在终端运行 gh auth login"; a pull request's thread "gh 没有登录：在终端运行 gh auth login".
- Windows: the github tests 29 + 27 passed, 1 ignored; clippy of the workspace 0.

Acceptance passed: rounds 1 to 3 of the fourth count found nothing.