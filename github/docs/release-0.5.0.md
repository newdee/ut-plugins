The GitHub plugin for [UnifyTerm](https://github.com/newdee/unifyterm): the Actions of all your repositories in one table.

## New (UnifyTerm 0.15 or later)

- **Workflow runs (`runs`)**: a table of the newest run of each workflow on each branch, in the 10 repositories you pushed to last (`actions_repo_count`, 1 to 30), or the ones `actions_repos` names. Columns: repository, workflow, branch, event, state, started, how long it took (or has taken so far). It also stands in the side column.
- **The failed first**, then waiting, running, cancelled (faint), passed, skipped (faint); the newest first within each. A failure since fixed on its branch is not shown (only the newest run of a workflow on a branch is).
- **A repository whose runs could not be read** is a red row at the top; its details say why (for example GitHub's 404). The runs read of it before stay in the table.
- **Filters**: All, Failed, Running (and waiting). Search looks in repositories, workflows, branches and commits' titles.
- **A run's details**: the commit's title, who started it, its state and length, then its jobs with their states and lengths.
- **`r` reruns the failed jobs** of the run at the cursor (`gh run rerun --failed`), after UnifyTerm asks you to confirm. A run that did not fail is said, and nothing is sent.
- **`w` opens the run's page**. **`R`** reads your repositories and their runs again.
- With UnifyTerm 0.25: numbers above the table (failed, running, queued, repositories).
- With UnifyTerm 0.26: **`A` on a run opens it as a timeline**: its jobs and their steps, as 0.4.0 draws a pull request's.

## How it reads

Your repositories (`gh api user/repos?sort=pushed`, again every 10 minutes or on `R`), then each one's latest 30 runs, five repositories at once. The table is answered from what was read; a read older than 30 seconds is read again in the background (120 seconds when no run is going or waiting), and UnifyTerm is told only when it changed. The first read is waited for up to 8 seconds; a slower one says "Reading the workflow runs…" and fills in by itself (here: 10 repositories, 71 rows, read in 17 seconds; answered again in 3 ms).

## Changed

- The tests run with UnifyTerm 0.26.2's own client (`unifyterm-plugin` v0.26.2).
- With UnifyTerm 0.26.0 and 0.26.1, a red "Reading…" said while a first read is not in (a pull request's changes, a timeline, the table of runs) stays after it comes, until you leave the view. UnifyTerm 0.26.2 takes it back.

## Fixed

- **gh not signed in** is said in your language, with how to sign in (`gh auth login`), wherever it shows: a pull request, the Actions timeline, the table of runs, agents' tools. Before, only the Notifications' line did; elsewhere it read "gh is not signed in", in English.
- **After a read fails** (offline, signed out), UnifyTerm keeps showing what it had: now `w` on a timeline's row still opens its page, and `w`, `r` and `A` on a run's row still find the run. Before, they said there was no such run until a read went again.

## Not changed

- With UnifyTerm 0.14 or older: no table of runs, nothing more read; the manifest and every answer are as in 0.4.0.
- Notifications, My PRs, a pull request's changes and its timeline are as in 0.4.0.

## Needs

- UnifyTerm 0.11.0 or later; 0.13.0 for `ut plugin install`; 0.14.0 for the key Ctrl-Alt-G; 0.15.0 for the table of runs (0.25.0 for its numbers); 0.24.0 for Markdown; 0.25.0 for a pull request's changes; 0.26.0 for the Actions timeline.
- gh, signed in (`gh auth login`).

## Install

With UnifyTerm 0.13.0 or later: `ut plugin update github`, or `ut plugin install github`.

By hand: download the program for your system and check it against `SHA256SUMS.txt`. On macOS and Linux, make it runnable (`chmod +x`); on macOS, remove the quarantine mark first: `xattr -d com.apple.quarantine <the program>`. Then:

```
ut plugin check -- /path/to/unifyterm-github-0.5.0-<target>
ut plugin add github -- /path/to/unifyterm-github-0.5.0-<target>
```

Tested: the tests pass on Windows 11 x64 and macOS on Apple silicon here, and on Windows, macOS and Linux on GitHub Actions, with UnifyTerm 0.26.2's own client and a pretend gh; as UnifyTerm 0.26, 0.25, 0.24, 0.15 and 0.14 start it.

Acceptance record: [`docs/acceptance-github-0.5.0.md`](https://github.com/newdee/ut-plugins/blob/github-v0.5.0/docs/acceptance-github-0.5.0.md).
