# unifyterm-procs

The machine's processes in [UnifyTerm](https://github.com/newdee/unifyterm): a table of them (CPU,
memory, user, when they started), the busiest first, each one's details beside it, and ending the
processes you mark, after you confirm. The table can stand in the side column, where the busiest
show while you work.

It needs nothing else: it reads Windows, macOS and Linux itself (the Rust library sysinfo).

## Needs

- UnifyTerm 0.15.0 or later (tables). `ut plugin install` needs 0.13.0.

## Install

With UnifyTerm 0.15.0 or later: `ut plugin install procs`.

By hand: download the program for your system from the
[releases](https://github.com/newdee/ut-plugins/releases) and check it against `SHA256SUMS.txt`,
or build it (`cargo build --release -p unifyterm-procs`); on macOS and Linux `chmod +x` it, and on
macOS remove the quarantine mark. Then:

```
ut plugin check -- /path/to/unifyterm-procs
ut plugin add procs -- /path/to/unifyterm-procs
```

The settings, all optional:

```toml
[plugins.procs.settings]
refresh_seconds = 2          # how often the processes are sampled (2 to 600, default 2)
locale = "zh-CN"             # over UnifyTerm's language
```

## What it does

| In UnifyTerm | What the plugin does |
|---|---|
| Processes (Ctrl-Alt-P) | A table: name, PID, CPU, memory, user, started, load. Most CPU first, then most memory. Filters: All (first), Mine (your user's), Busy (10% of the machine's CPU or more, or 1 GiB of memory or more). A process at 10% or more is red and tagged "high CPU"; one at 1 GiB or more is tagged "big memory". UnifyTerm sorts (`s`), searches (`/`, also by PID) and marks (`Space`). |
| The side column | The first column and the load tag of the busiest processes. |
| Details | Path, parent, status, CPU of one core, read and written, started, and the command line. |
| `k` End | Asks every process marked (or the one at the cursor) to end, after you confirm: SIGTERM on macOS and Linux. Windows has no such request: there it ends them at once. |
| `K` Force end | Ends them at once (SIGKILL), after you confirm. |
| The status line | `CPU 31% · memory 18.4 / 32.0 GiB · 412 processes`. |

UnifyTerm itself and every process above it (its shell, …) are never ended. A row is named by its
PID and the moment the process started, so a PID the system has since given to another process is
not ended in its place.

The CPU column is a share of the whole machine (as Windows's Task Manager shows it); the details
give it of one core too (as `top` does).

## Tools for agents

`ut mcp` offers `procs_top {by?, limit?}`: the busiest processes by CPU or memory (10 by default,
at most 50) with PID, name, CPU, memory and user. It only reads, and gives no command lines: they
may hold passwords and keys.

## Not yet

- CPU and memory over time (UnifyTerm's chart view is planned for 0.16).
- Ending a process together with the processes it started.

## Tests

`cargo test -p unifyterm-procs` runs the plugin as UnifyTerm 0.15 runs it, against this machine's
real processes: the tests start processes of their own, find them, and end them.
