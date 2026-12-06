# git 0.1.0: the Git repositories under your folders

## Why

The person's order of 2026-12-05 ("这3个都做，做完发版"), after my proposal they took: a Git panel, a table of the repositories (repository, branch; files changed, ahead and behind, last commit, stashes), numbers of those with changes and those not pushed, the changes as a 0.25 diff, fetch and open; read in the background and kept. Its own acceptance and release, before github 0.5.0 and the tailscale plugin.

## The design, and what it rests on

- **Found:** the settings' `roots` (default the home folder), `depth` folders down (default 3). A folder holding `.git` (a folder, or a worktree's file) is a repository, and nothing under it is looked into; hidden folders, `node_modules`, `target`, `vendor`, `__pycache__`, `AppData`, `Library`, `Applications` never; links not followed. At most 500 repositories and 20,000 folders. Found again every 5 minutes, or on `R`.
- **Read:** each repository with `git status --porcelain=v2 --branch -z` and `git for-each-ref` of `refs/heads` and `refs/stash` (the stash counted with `git rev-list --walk-reflogs --count`, HEAD's commit with `git log -1` when detached); an operation half done from the git folder (`rebase-merge`, `rebase-apply`, `MERGE_HEAD`, `CHERRY_PICK_HEAD`, `REVERT_HEAD`, `BISECT_LOG`). 8 at once, every 30 s, in the background (a window's run); the views told only when what was read differs; the first read waited for up to 8 s (`ASKED_WITHIN`), else "Reading the repositories…". In a run for tools, read when asked, at most every 30 s.
- **git run so that it changes nothing another tool needs:** `GIT_OPTIONAL_LOCKS=0` (no index lock taken for a refresh), `GIT_TERMINAL_PROMPT=0` and `GCM_INTERACTIVE=never` (no password asked), `SSH_ASKPASS_REQUIRE=force` with `SSH_ASKPASS=false` (ssh asks nothing on the terminal, where it would write over UnifyTerm's screen: see "Before the rounds"), `LC_ALL=C`.
- **State** (the most pressing names the repository): unreadable, an operation half done, conflicts (red), changes (yellow), not pushed on any branch (blue), stashed (magenta), behind (cyan), clean (green, faint). Filters: Unfinished (first: changes, not pushed, a stash, an operation), All, Not pushed, Behind.
- **UnifyTerm 0.25:** the other local branches as rows under their repository (in All every one, 50 at most; in Unfinished and Not pushed those ahead; in Behind those behind), numbers above the table, the changes drawn as a diff. 0.22: `agents: read` (rows only, not the changes: a diff can hold a password). Before: a flat table, plain text.
- **Changes:** an inbox of the repositories with files changed: what changed, the staged diff, the unstaged diff (`--no-ext-diff --no-textconv`), each read up to 512 KiB and cut at a file's start.
- **Actions:** `d` changes, `w` web page (`origin`, else the first remote; https, ssh and scp forms; github.com and gitlab.com at the branch), `u` fetch the marked (4 at once, `--all --prune`), `R` find and read again.

Shannon's methods used: simplify (the table first, branches only as rows of 0.25); similar problem (docker's and github's reads: kept, read in the background, told when they differ); inversion (what would make the panel harmful: a lock taken from an editor's git, a password prompt, ssh writing over the screen, a giant diff holding the view up; each answered above).

- **New risk looked at:** the plugin runs git in every repository every 30 s (8 at once; 53 repositories in 3.2 s here, see below); git processes are ended by their time limits (kit); memory: 500 repositories, 50 branches each, diffs of 512 KiB at most.

## Before the rounds

- Unit tests 10 (status parsing, refs, a remote's page, discovery, a half-done operation, a long output read only up to its most, the cut of a diff, roots, states). Plugin tests 6, over real repositories made with git in the test's folder (as 0.26, 0.24, 0.21, for tools; no git, no repositories; a big diff; a fetch).
- Found by my tests, my expectations (the tests' faults, each checked against git by hand): merging's `side` branch, `branches` behind after its fetch, `clean` 2 behind (cloned before both pushes).
- **Found by real data (53 repositories under one folder, read only, a scratch test not kept): one repository's changes refused after 8 s.** It had 63,075 files staged; `git diff --cached` took 8.6 s and the plugin read it whole, then cut it. Classified: one place (the diff's read), structural (cut after reading, not while). Fixed at the root: the diff is read as it comes and git is stopped once 512 KiB came (`Git::printed_up_to`); the same repository's changes now come whole in under a second (538,434 bytes, the cut said). Unit test (a 2 MB diff read up to 10,000 bytes) and a plugin test (1,200 files).
- **Found by a plugin test: a thread or a row asked before the first round said "No such repository".** `named` (shared by row/get, thread/get and every action) did not wait for the first read. Classified: common (one shared function, all its callers), structural. Fixed in `named` (it waits as the rows do).
- **Found by my review: a round, a row's details and a thread could each take longer than UnifyTerm waits** (each git given 8 s of its own: a thread's three calls up to 24 s). Fixed: one time limit for all the calls of an answer, and for a round. And **git becoming unable to run was not told** (only a change of what was read was): told now when the failure is new.
- **Found by my review: a fetch over ssh could ask on the terminal** (a passphrase, a host key): the plugin runs in UnifyTerm's terminal session, and ssh opens `/dev/tty`. Fixed with `SSH_ASKPASS_REQUIRE=force` and `SSH_ASKPASS=false` (OpenSSH 8.4 and later; a key in ssh-agent still works). Plugin test: a remote whose ssh writes what it was given and fails: `force false 0`, the failure named, the other repository fetched.
- Mutations 32 (not counted): 24 caught at first; 2 not applied (my list: `G26` written before formatting, `G21` did not compile: the list's faults, rewritten); 6 not caught: `G3` (a branch behind, no test), `G5` (a rename's old path read as an entry: equivalent unless the old path begins as an entry, `2024 …`), `G6` (nested repositories: the test's nested one was beyond the depth), `G24` (origin over another remote: no test had two), `G29` (git not stopped at the most: the cut hid it), `G31` (ahead and behind left out with no upstream: equivalent, git counts nothing then; the redundant check removed). Tests added for the five; 7 of 7 caught again. 31 of 31 in all.
- `ut plugin check` with UnifyTerm 0.26.1 (debug build): views `repos` (table, also at the side, agents may read, components stats, table (a tree), detail) and `changes`; actions d, w, u (on every row marked), R; the tool `git_read`; nothing left out.
- Real folders, read only, a scratch test not kept, as UnifyTerm 0.26 in Chinese: 53 repositories, 11 branch rows, none unreadable; Unfinished 36 (32 有改动, 4 未推送); the first answer after 3.16 s, again 7 ms; a repository's details 144 ms; 32 changes threads, none refused, the biggest 538,434 bytes.
- `cargo xtask check --tag git-v0.1.0`: plugin=git, version=0.1.0, notes=git/docs/release-0.1.0.md.

## The first count

### Round 1 (clean 1): static consistency

- Every word of `words.rs` is used (61 of 61), every constant (17 of 17), every setting documented is read (`roots`, `depth`, `refresh_seconds`, `git`, `locale` through the kit). The README's numbers against the code: depth 0 to 8, refresh 10 to 3600, 8 at once, 4 fetches at once, 200 lines, 20 and 5 commits, 512 KiB, 500 repositories and 20,000 folders, 5 minutes. `cargo fmt --check` and clippy of the workspace clean; the workspace's tests 299 passed, 0 failed, 7 ignored.

### Round 2 (clean 2): reproducibility

- Windows: git's tests 5 runs, each 10 + 6 passed. The Mac (753a66f, Rust 1.100.1): clippy of the workspace 0; git's tests 5 runs, each 10 + 6 passed. The same repositories read by 3 fresh plugin processes (every filter's rows, the numbers, 5 rows' details, the changes' list, a thread with its times set aside): 9,986 bytes each, byte for byte alike.

### Round 3 (found; the count starts again): edges

A scratch test, not kept (Windows):

- A path with spaces and Chinese and a branch `功能/测试`: read (changes, the branch shown, the file listed); 60 branches: 50 rows. An empty `.git` folder and a `.git` file pointing nowhere: unreadable (red, in Unfinished first), the details say git's words, the changes refused with them. Detached: `detached 0e31ab0`, its details and changes. No commit yet with a file staged: `main (no commits yet)`, its staged diff. An unknown id: "No such repository". A fetch with no remote: git does nothing and says nothing ("Fetched 1"). A root that does not exist, a root not a repository at depth 0: "No Git repositories under these folders". Settings of the wrong kinds (`roots: 5`, `depth: "x"`, `refresh_seconds: -3`): the defaults and bounds. `view/changed` told for both views once the first read is in.
- **Found: 305 repositories took 17.0 s a round on Windows** (the first answer "Reading the repositories…" at 8 s, as designed). Read again every 30 s after each round, 8 git processes ran 36% of the time. The assumption "a round is cheap" holds for 53 repositories (3.2 s) but not for hundreds. Classified: one place (the rounds' pause), structural (a fixed pause). Fixed: the pause is 30 s, or four times the round's length when longer (`pause_after`; git runs a fifth of the time at most). Unit test. The README says it.