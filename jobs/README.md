# unifyterm-jobs

Scheduled jobs in [UnifyTerm](https://github.com/newdee/unifyterm) ("定时任务" in Chinese): the
jobs of your XXL-Job admins in one window. Each executor with its jobs, their schedule, state,
last result and next run; the runs of the last day with the admin's trigger message and the
run's log; and a job run once, now, after you confirm. Agents read jobs, runs and logs, and run a
job only when you say yes.

The plugin reads, and runs a job once when you ask. It never adds, changes, starts, stops or
deletes a job: that stays in the admin's web page (`T` opens it).

## Needs

- UnifyTerm 0.30.0 or later (an agent's `jobs_run` asks you first, `person/confirm`); 0.21.0
  draws the admins view, 0.22.0 lets agents read the views, 0.25.0 the tree and the numbers,
  0.26.0 the runs of one job (`L`), 0.32.0 the counts beside the filters. `ut plugin install`
  needs 0.13.0.
- An XXL-Job admin, 2.x or 3.x (checked with 2.4.2 and 3.2.0), and a user of it with the admin
  role: XXL-Job lists the executors, and every executor's jobs and runs, to admins only. With
  another user the admin's state says so.
- A user of its own for the plugin, on XXL-Job 3.x: 3.x keeps one session a user, so a login in
  your browser ends the plugin's session and the plugin's login ends yours. When its session ends
  twice within 10 minutes, the plugin stops logging in and says why, until you read again (`R`).
- Nothing else: the plugin speaks to the admin as its web page does.

## Install

With UnifyTerm 0.30.0 or later: `ut plugin install jobs`.

By hand: download the program for your system from the
[releases](https://github.com/newdee/ut-plugins/releases) and check it against `SHA256SUMS.txt`,
or build it (`cargo build --release -p unifyterm-jobs`); on macOS and Linux `chmod +x` it, and on
macOS remove the quarantine mark (`xattr -d com.apple.quarantine unifyterm-jobs-*`). Then:

```
ut plugin check -- /path/to/unifyterm-jobs
ut plugin add jobs -- /path/to/unifyterm-jobs
```

The settings, all optional:

```toml
[plugins.jobs.settings]
refresh_seconds = 30   # how often the admins are read while the window runs (10 to 3600)
runs_hours = 24        # the runs of the last so many hours (1 to 168), at most 2,000
locale = "zh-CN"       # over UnifyTerm's language

# Admins may be written here too (changed here, not in the window). No password in this file:
# password_env names the environment variable that holds it.
[[plugins.jobs.settings.admins]]
name = "prod"
address = "https://xxl.example/xxl-job-admin"   # the admin's root, as its web page opens
user = "ops-reader"
password_env = "XXL_PROD_PASSWORD"
```

## What it does

| In UnifyTerm | What the plugin does |
|---|---|
| Admins | Your admins: name, address (the admin's root, `http://host:8080/xxl-job-admin`), user, password (UnifyTerm keeps it as a secret). The state: how many jobs, or why it fails. |
| Jobs | A tree: (each admin, when there are more, when its read fails, or when it was cut at 2,000 jobs or runs, its row saying so) each executor (title and app name; how many of its machines are online, or, for addresses written by hand, how many there are), its jobs. Columns: description, id, schedule (`CRON 0 0 2 * * ?`, `FIX_RATE 60`, or none), state (running or stopped: whether the admin schedules it), last run, result (success, failed, running), next run, handler, owner. A job whose last run failed is red. Filters: All, Failed (the last run failed), Running now, Stopped, each with its count. |
| Details of a job | Its executor, schedule, handler, parameter, route, block and misfire strategies, glue type, child jobs, alarm mail, timeout, retries, next run; the executor's addresses online; its last 5 runs. |
| Runs | The runs of the last `runs_hours`, newest first: when, job, executor address, trigger (triggered, failed), handle (success, failed, timed out, running), took, retries, alarm. Filters: All, Failed, Running. |
| Details of a run | Its fields and the executor's message; then the admin's trigger message (as text) and the run's log, read from the executor through the admin: its first 1 MiB is shown. The executor sends the log whole, in one answer: a log over 16 MiB cannot be read, and the details say so. The log is read when the cursor comes to the run: a running run's log is as it was then (go away and back to read it again). |
| Numbers | Admins, failing, jobs, jobs whose last run failed, running; over the runs: runs, failed, running. |
| `r` Run once | A form: the parameter (empty: the job's saved one; at most 512 characters, as XXL-Job keeps) and the executor address (empty: the job's route strategy chooses). You confirm, the admin triggers it, and the job's runs open, where the new run shows. |
| `L` Runs of the job | The job's runs, the cursor on the newest. |
| `T` Admin page | The admin's page for the job (its executor's job list) or the run (its log list), in your browser. |
| `R` Read again | Reads every admin now. |
| Agents | `ut mcp` gives agents the jobs and runs views as tools (without job parameters: they may hold keys), `jobs_log` (the log of a run the runs view lists) and `jobs_run` (a job once: each call asks you first, showing the job, the whole parameter and the admin). |

## Safe by default

- The one change the plugin makes is a run you asked for: in the window, with a confirm; from an
  agent, after you said yes in that run. It never touches a job's settings or schedule.
- Passwords are UnifyTerm's secrets (or `password_env`); the plugin keeps their names only. The
  admin's session cookie is kept in memory, never in a file. A password goes only to the admin's
  login.
- A job's parameter may hold a key: it is shown to you, never given to agents. They see the
  job's other fields, and where a run's log or message repeats a parameter of the admin's jobs
  or the run's own (programs often log theirs), they read `‹parameter›` in its place. So
  `jobs_log` gives the logs of the runs read (the last `runs_hours`) only: an older run's own
  parameter is not known.
- A run for agents only reads: it refuses actions and changes to the admins.
- Names, messages and logs come from others. Every name and word from the admin is put on one
  line where it is read; a trigger message's HTML becomes text; a log, which the admin gives
  HTML-escaped, is shown as written; in a log or message every
  control or direction character (which could move the terminal's cursor) becomes `�`. The
  admin's error messages are put on one line and cut at 300 characters, without the Java behind
  them (what follows `###`, and the exception's class before its words).
- Each request has 10 s and an admin's read 30 s.

## Not in this version

- Adding, changing, starting, stopping or deleting jobs; stopping a running run; managing
  executors. Use the admin's web page (`T`).
- Users without the admin role (XXL-Job gives them no list of their executors to read).
- Other schedulers (PowerJob, DolphinScheduler, Kubernetes CronJobs).
