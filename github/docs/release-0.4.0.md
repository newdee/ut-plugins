The GitHub plugin for [UnifyTerm](https://github.com/newdee/unifyterm): a pull request's Actions as a timeline.

## New (UnifyTerm 0.26 or later)

- **`A` on a pull request's row opens its Actions as a timeline** (in My PRs, or on a notification about a pull request). A row for the newest run of each workflow on the pull request's newest commit, its jobs under it, each job's steps under the job.
- **States:** queued and skipped faint, success green, cancelled yellow, running blue, failure red. A run's row shows its jobs' most pressing state at each moment. A run that was run again says so: `CI (attempt 2)`.
- **A job's wait for a runner shows** as queued before its run (from GitHub's `created_at` to its `started_at`). A job cancelled while it waited shows its whole wait, then the cancel.
- **`w` opens the page** of the run, the job, or the job at that step. `R` reads the runs again.
- **It does not make you wait.** A read takes three gh calls in a row (5.6 to 7.7 seconds on a real pull request here). The first read is waited for up to 8 seconds; a slower one says "Reading this pull request's Actions…" and fills in by itself. What was read is answered at once and read again in the background (every 10 seconds while a run has not ended, 60 once all have); an ended run's jobs are read once.

## Changed (UnifyTerm 0.26 or later)

- Comment, Approve, Rerun failed checks and Open stand on Notifications and My PRs only, not on the timeline (its rows are runs, jobs and steps). Their keys are as before.

## Not changed

- With UnifyTerm 0.25 or older: no timeline, nothing more read; the manifest and every answer are as in 0.3.0.
- No new setting.

## Needs

- UnifyTerm 0.11.0 or later; 0.13.0 for `ut plugin install`; 0.14.0 for the key Ctrl-Alt-G; 0.24.0 for Markdown; 0.25.0 for a pull request's changes; 0.26.0 for the Actions timeline.
- gh, signed in (`gh auth login`).

## Install

With UnifyTerm 0.13.0 or later: `ut plugin update github`, or `ut plugin install github`.

By hand: download the program for your system and check it against `SHA256SUMS.txt`. On macOS and Linux, make it runnable (`chmod +x`); on macOS, remove the quarantine mark first: `xattr -d com.apple.quarantine <the program>`. Then:

```
ut plugin check -- /path/to/unifyterm-github-0.4.0-<target>
ut plugin add github -- /path/to/unifyterm-github-0.4.0-<target>
```

Tested: the tests pass on Windows 11 x64 and macOS on Apple silicon here, and on Windows, macOS and Linux on GitHub Actions, with UnifyTerm 0.26's own client and a pretend gh; as UnifyTerm 0.26, 0.25, 0.24 and 0.14 start it. Read live with gh from a public pull request's 3 runs (109 rows).

Acceptance record: [`docs/acceptance-github-0.4.0.md`](https://github.com/newdee/ut-plugins/blob/github-v0.4.0/docs/acceptance-github-0.4.0.md).
