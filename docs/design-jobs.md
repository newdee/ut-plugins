# jobs: a design for the job scheduling plugin (XXL-Job)

## 1. What it solves

A person whose services run scheduled jobs in XXL-Job asks: which jobs are there and when do they
run, which failed and why (the log), what ran just now, and can I run this one once, now. The
plugin answers in one window. Named `jobs`, not `xxl-job`: another scheduler (PowerJob,
DolphinScheduler, Kubernetes CronJobs) can be an engine later, as db has engines.

## 2. Admins (sources view `admins`)

Fields: `name`, `address` (the admin's root, as its web page is opened:
`http://host:8080/xxl-job-admin`), `user`, `password` (secret). The setting `admins` may name them
too.

Login: the admin's own login (the form its web page posts), the cookie kept in memory only, logged
in again once on a redirect to the login page. The exact paths differ between XXL-Job 2.4 and 3.x;
both are checked against real admins in docker when built.

## 3. The window

- **View `jobs`**: a tree table with details.
  - Rows: admin (when more than one) → executor (its app name and title) → job.
  - Columns: description (grows), id, schedule (`CRON 0 0 2 * * ?`, `FIX_RATE 60`, or none), state
    (running, stopped: the job's trigger state), last run (time, colored by its result), result
    (success, failed, running), next run, handler, owner.
  - Filters: All, Failed (the last run failed), Running now, Stopped. Counts.
  - Details: the job's fields (route strategy, block strategy, timeout, retries, alarm mail,
    glue type, child jobs), the executor's addresses (online), then its last 5 runs.
  - Keys:
    - `r` run once: a form with the job's parameter (filled with its saved one) and the executor
      address (empty: the route strategy decides); shows what will run where; asks; then triggers.
      The runs view shows the new run.
    - `L` the job's runs (the runs view, filtered to it).
    - `T` the admin's web page for the job, in the browser.
    - `R` read again.
- **View `runs`**: the runs (XXL-Job's logs).
  - Rows: newest first; the last 24 hours (setting `runs_hours`, 1 to 168), at most 2,000.
  - Columns: when (trigger time), job, executor address, trigger (result), handle (result),
    took, retries, alarm.
  - Filters: All, Failed, Running. Counts.
  - Details: the trigger message (as the admin wrote it), then the run's log, read from the
    executor through the admin (its log page's request, by line), whole up to 1 MiB. A running run's
    log is read again while the cursor stays on it, every 2 s.
- Reads every `refresh_seconds` (default 30, 10 to 3600) while a jobs view is shown; on `R`.

## 4. Agents

- Made read tools over `jobs` and `runs`, plus `jobs_log {admin?, run}`: a run's log, marked as
  the program's own words.
- `jobs_run {admin?, job, parameter?}`: asks the person first, every time (`person/confirm`, with
  the job, the parameter and the admin), as db's `execute` does. Refused when the person says no or
  cannot be asked.
- No tool adds, changes, starts, stops or deletes a job.

## 5. Not now

Adding, changing, starting, stopping, deleting jobs; killing a running run; executors' management.
Those stay in the admin's web page (`T`).

## 6. How it is built and checked

- Crate `jobs` (`unifyterm-jobs`): `xxl.rs` (login and the admin's requests, through ureq; see §7), `kept.rs`,
  `tools.rs`, `words.rs`, `main.rs`.
- Tests: a fake admin in the tests (login, paging, a failed run's log, trigger), driven through
  UnifyTerm's protocol crate.
- Acceptance: XXL-Job 3.x and 2.4 admins with an executor running a sample job (their docker
  images, MySQL beside them), deleted after.

## 7. As built (0.1.0)

What changed from the plan above, and why:

- **When it reads**: every `refresh_seconds` while the window runs (as queues), not only while a
  jobs view is shown: a view opens on a read already made, and UnifyTerm is told when it changed.
- **Last run**: a job whose last run failed is a red row (the result column says which), rather
  than a colored time cell.
- **A read cut short**: at 2,000 jobs or runs an admin's read stops; its row then shows in the jobs view (as for an error, not red) and says so, also with one admin.
- **HTTP client**: ureq (as queues), not reqwest: blocking calls fit the plugin's threads, and it
  is already in the workspace.
- **Login**: 3.x's `auth/doLogin` first, then 2.x's `login`. A version answers the other's login
  with 404 (3.x) or a redirect to its login page (2.x): either means "not this one".
- **Logged out**: 2.x redirects to `toLogin`; 3.x answers code 203 "not login". 3.x also answers
  a refusal (no permission) with code 203: only the words "not login" mean logged out.
- **One session a user (3.x)**: a new login of the same user ends the earlier session (checked on
  3.2.0; 2.4.2 keeps both). The plugin logs in again once when its session ends; when it ends
  again within 10 minutes, another login took it, and logging in again would end that one: the
  plugin stops reading that admin and says so, until `R` (or the admin is changed).
- **Admin role**: XXL-Job lists the executors (`jobgroup/pageList`) to admins only, and 3.x
  refuses the jobs and runs of all executors (`jobGroup=0`) to others. Users without the admin
  role are not served in 0.1.0; their admin's state says why.
- **`r`'s form**: a form's values are fixed in the manifest, so the parameter field cannot hold
  each job's saved parameter. It is empty, and empty means the job's saved parameter, which the
  plugin sends (the admin would run with an empty one).
- **`L`**: a table opened from a row is not told the row (UnifyTerm puts the cursor on the item
  `open` names). The plugin keeps the job `L` or `r` was last on, and the view `job_runs` lists
  its runs, the cursor on the newest.
- **A running run's log**: UnifyTerm reads a row's details when the cursor comes to it, not again
  while it stays (0.40). The log is as it was then; moving away and back reads it again.
- **A run's log**: the executor sends the log from the line asked to its end, in one answer: the
  plugin shows its first 1 MiB, and a log over 16 MiB (the most of one answer) is said unread.
- **Runs**: read newest first and stopped at the cutoff, not with the admin's `filterTime` (it is
  in the admin's time zone).
- **Agents**: a job's (and a run's) parameter is left out of what agents read: it may hold a key.
  A program often logs its parameter: in the logs and messages agents read, each parameter of
  the admin's jobs and the run's own (and each of its lines, of 4 characters or more; as
  written and as cleaned for the terminal, a tab `�`) becomes
  `‹parameter›`. `jobs_log` gives only the logs of runs read: an older run's own parameter is
  not known.
- **Parameter length**: XXL-Job keeps a run's parameter in `executor_param varchar(512)`; `r`
  and `jobs_run` refuse a longer one before anything is sent (`jobs_run` before asking), and
  `jobs_run` shows the person the whole parameter. (Both versions answer `success` to a longer
  one, then fail to write its run: `Data too long for column 'executor_param'`.)
- **Text**: a trigger message's HTML becomes text (`<br>` a line; a `<` that opens no tag, as in
  `<<<<<< </span>`, stays); logs and messages keep their lines, each control or direction
  character `U+FFFD`. The admin's error messages are cut before `###` and after the last
  `Exception: `.
- **Logs come escaped**: both versions give a log in `logDetailCat` HTML-escaped (`&lt;`,
  `&amp;`, `&quot;`, `&#39;`), as their page shows it. The client reads the entities (`&amp;`
  last) where the log enters, so the person sees it as written and a parameter it repeats is
  found.
