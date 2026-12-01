The process plugin for [UnifyTerm](https://github.com/newdee/unifyterm): the machine's CPU and memory over time, and each process's, as UnifyTerm 0.16's charts.

## New (UnifyTerm 0.16)

- **CPU chart.** The machine's CPU over 15 minutes, 1 hour or 6 hours. It also stands in the side column, as a small line.
- **Memory chart.** The machine's memory used.
- **From the table.** `c` on a process opens its CPU chart, `m` its memory chart: that process beside the machine.

A point at each sample (every `refresh_seconds`, 2 by default): the charts read the system no more. The history begins when the plugin starts (the system keeps none) and is kept in memory only: the machine's for 6 hours, each process's for the last 15 minutes.

## Changed

- **End is `x`, force end `X`** (they were `k` and `K`). UnifyTerm's table takes `k` itself (it moves up), so `k` never ended anything. Both keys now stand only on the processes table.

## Not changed

With UnifyTerm 0.15 the charts and their keys are not offered; the table and the tool are as in 0.1.0.

## Needs

UnifyTerm 0.15.0 or later; 0.16.0 or later for the charts.

## Install

With UnifyTerm 0.15.0 or later: `ut plugin update procs`, or `ut plugin install procs`.

By hand: download the program for your system and check it against `SHA256SUMS.txt`. On macOS and Linux, make it runnable (`chmod +x`); on macOS, remove the quarantine mark first: `xattr -d com.apple.quarantine <the program>`. Then:

```
ut plugin check -- /path/to/unifyterm-procs-0.2.0-<target>
ut plugin add procs -- /path/to/unifyterm-procs-0.2.0-<target>
```

Tested: the tests pass on Windows 11 x64 here and on Windows, macOS and Linux on GitHub Actions, with UnifyTerm 0.16's own reading of the protocol (and as UnifyTerm 0.15 starts it), against each system's real processes.

Acceptance record: [`docs/acceptance-docker-procs-0.2.0.md`](https://github.com/newdee/ut-plugins/blob/procs-v0.2.0/docs/acceptance-docker-procs-0.2.0.md).
