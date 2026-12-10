The scheduled jobs plugin for [UnifyTerm](https://github.com/newdee/unifyterm) ("定时任务"), 0.1.0: your XXL-Job admins in one window. New.

## What it does

- **Jobs**: each executor (with how many of its machines are online) and its jobs as a tree: schedule (`CRON …`, `FIX_RATE …`), state (running or stopped), last run and its result, next run, handler, owner. A job whose last run failed is red. An admin whose read stopped at 2,000 jobs or runs says so. Filters: All, Failed, Running now, Stopped, with counts. Details: the job's strategies, parameter, timeout, retries, child jobs, the executor's addresses and its last 5 runs.
- **Runs**: the runs of the last 24 hours (`runs_hours`, up to 168), newest first, with trigger and handle results, time taken, retries and alarm. Filters: All, Failed, Running. Details: the admin's trigger message as text, then the run's log read from the executor through the admin, as written (its first 1 MiB; a log over 16 MiB cannot be read, as the executor sends it whole).
- **`r` Run once**: a form with the parameter (empty: the job's saved one) and the executor address (empty: the route strategy chooses); you confirm, the admin triggers it, and the job's runs open.
- **`L`** shows a job's runs; **`T`** opens the admin's page for the job or run in your browser; **`R`** reads again.
- **Agents**: the jobs and runs views (job parameters left out, and hidden where a log repeats them: they may hold keys), `jobs_log` (the log of a run of the last `runs_hours`) and `jobs_run` (a job once, after you say yes, each time, seeing the whole parameter; at most 512 characters, as XXL-Job keeps).
- Admins are added in the window (the password kept as a UnifyTerm secret) or named in the settings with `password_env`.

## Things to know

- The user needs the admin role: XXL-Job lists the executors, and all jobs and runs, to admins only. With another user the admin's state says so.
- XXL-Job 3.x keeps one session a user: give the plugin a user of its own, or your browser and the plugin end each other's sessions. When its session ends twice within 10 minutes, the plugin stops logging in and says why, until you press `R`.
- The plugin never adds, changes, starts, stops or deletes a job.
- Checked against XXL-Job 3.2.0 and 2.4.2 with a running executor.

## Needs

- UnifyTerm 0.30.0 or later; 0.21.0 for the admins view, 0.25.0 for the tree and the numbers, 0.26.0 for a job's runs (`L`), 0.32.0 for counts beside the filters.

## Install

With UnifyTerm 0.30.0 or later: `ut plugin install jobs`.

By hand: download the program for your system and check it against `SHA256SUMS.txt`. On macOS and Linux, make it runnable (`chmod +x`); on macOS, remove the quarantine mark first: `xattr -d com.apple.quarantine <the program>`. Then:

```
ut plugin check -- /path/to/unifyterm-jobs-0.1.0-<target>
ut plugin add jobs -- /path/to/unifyterm-jobs-0.1.0-<target>
```

Acceptance record: [`docs/acceptance-batch-1210.md`](https://github.com/newdee/ut-plugins/blob/jobs-v0.1.0/docs/acceptance-batch-1210.md).
