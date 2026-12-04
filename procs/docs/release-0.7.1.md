The processes plugin for [UnifyTerm](https://github.com/newdee/unifyterm): the chart below the table draws the process at the cursor alone, colored as its row.

## Changed (UnifyTerm 0.26 or later)

- **The chart below the processes and below the connections draws the process at the cursor alone**, red from 10% of the machine, the same line as its CPU cell, its row and its "high CPU" tag. In 0.7.0 it also drew the machine's CPU, and one chart has one color rule: the process's line turned red only from 60%, while its row was red from 10%. The machine's CPU is over the processes, with its own line, and in the CPU view (or `c` on a process); below the connections it is no longer drawn.
- **That chart's height follows the line** (it was always up to 100%): on 32 cores a process using one full core is 3.1% of the machine, and was 3% of the chart's height. The 10% line shows once a point reaches it.
- A connection no process holds (one of the system's) has an empty chart below it.

## Not changed

- The CPU chart (the view, and `c` on a process) still draws the machine and the process, with the 60% and 85% lines.
- With UnifyTerm 0.25 or older: as in 0.7.0 and 0.6.1, the chart below the table draws the machine and the process.

## Needs

- UnifyTerm 0.15.0 or later; 0.16.0 or later for the charts; 0.23.0 for the chart below the table; 0.25.0 for the tree and the numbers; 0.26.0 for the colors and the lines.

## Install

With UnifyTerm 0.13.0 or later: `ut plugin update procs`, or `ut plugin install procs`.

By hand: download the program for your system and check it against `SHA256SUMS.txt`. On macOS and Linux, make it runnable (`chmod +x`); on macOS, remove the quarantine mark first: `xattr -d com.apple.quarantine <the program>`. Then:

```
ut plugin check -- /path/to/unifyterm-procs-0.7.1-<target>
ut plugin add procs -- /path/to/unifyterm-procs-0.7.1-<target>
```

Tested: the tests pass on Windows 11 x64 and macOS on Apple silicon here, and on Windows, macOS and Linux on GitHub Actions, with UnifyTerm 0.26's own client, against each machine's real processes; as UnifyTerm 0.26, 0.25, 0.24, 0.23, 0.22, 0.21, 0.16 and 0.15 start it.

Acceptance record: [`docs/acceptance-procs-0.7.1.md`](https://github.com/newdee/ut-plugins/blob/procs-v0.7.1/docs/acceptance-procs-0.7.1.md).
