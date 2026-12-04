The processes plugin for [UnifyTerm](https://github.com/newdee/unifyterm): with UnifyTerm 0.25, the processes as a tree, under a line of the machine's numbers.

## New

- **The processes as a tree** (UnifyTerm 0.25). The table still opens flat, the busiest first; `t` shows each process under the process that started it, and back. `o` folds or opens a row, `O` every row.
- **A search finds a process with the processes above it.** `/` (a name or a PID) gives the processes found and their parents up the line, so each found one hangs under its own. Among the processes the filter keeps: with Mine, a parent of another user's is not shown, and its child is at the top.
- **The machine's numbers over the table** (UnifyTerm 0.25): CPU, memory (a share and the bytes used), how many processes, how many TCP connections. They are the whole machine's, whatever the filter.

A process is under its parent only when the parent still runs and started no later than it: a parent that ended, or whose PID the system has given to a newer process, leaves its child at the top. The same rule decides which processes are UnifyTerm's own and never ended.

On macOS, another user's process (root's and the system's daemons) is read without its parent, as without its user and its start (sysinfo cannot read them without the administrator): those stand at the top of the tree. Your own processes are under `launchd`.

## Not changed

The flat table, its filters, details, `x` and `X`, the charts, Connections, Listening, the status line and `procs_top` are as in 0.5.0. UnifyTerm 0.24 and earlier draw the table flat, without the numbers, as before.

## Needs

UnifyTerm 0.15.0 or later; 0.16.0 or later for the charts; 0.23.0 for the charts below the tables; 0.22.0 for agents to read the sockets; 0.25.0 for the tree and the numbers.

## Install

With UnifyTerm 0.15.0 or later: `ut plugin update procs`, or `ut plugin install procs`.

By hand: download the program for your system and check it against `SHA256SUMS.txt`. On macOS and Linux, make it runnable (`chmod +x`); on macOS, remove the quarantine mark first: `xattr -d com.apple.quarantine <the program>`. Then:

```
ut plugin check -- /path/to/unifyterm-procs-0.6.0-<target>
ut plugin add procs -- /path/to/unifyterm-procs-0.6.0-<target>
```

Tested: the tests pass on Windows 11 x64 and macOS on Apple silicon here, and on Windows, macOS and Linux on GitHub Actions. They use UnifyTerm 0.25's own client against the machine's own processes: a process the test starts is found under the test, and found by its PID with the line above it and nothing else.

Acceptance record: [`docs/acceptance-tree-0.25.md`](https://github.com/newdee/ut-plugins/blob/procs-v0.6.0/docs/acceptance-tree-0.25.md).
