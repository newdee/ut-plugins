The processes plugin for [UnifyTerm](https://github.com/newdee/unifyterm): CPU and memory colored by their value, and each process's last minute of CPU.

## New (UnifyTerm 0.26 or later)

- **A process's CPU is red from 10% of the machine**, the same line at which its row turns red and it is tagged "high CPU" (as before).
- **A column "Last minute"** beside the CPU draws the process's CPU of the last 60 seconds as a small line (a point each sample: 30 or 31 at 2 seconds). It comes from the history the charts already keep: nothing more is read.
- **The machine's numbers over the table:** CPU yellow from 60% and red from 85%; memory share yellow from 80% and red from 90%. CPU, memory and memory used each have a small line of their last 30 readings, kept by UnifyTerm.
- **The CPU charts** (the CPU view and the charts below the processes and the connections) draw the 60% and 85% lines.

## Not changed

- With UnifyTerm 0.25 or older: nothing of the above is sent; the manifest, the rows and the numbers are as in 0.6.1.
- Bytes take no color: the same gigabytes mean another thing on another machine.
- A row's CPU is a share of the whole machine: one full core is 3.1% of 32 cores. So a row's line is 10%, the machine's 60% and 85%.

## Needs

- UnifyTerm 0.15.0 or later; 0.16.0 or later for the charts; 0.23.0 for the chart below the table; 0.25.0 for the tree and the numbers; 0.26.0 for the colors and the lines.

## Install

With UnifyTerm 0.13.0 or later: `ut plugin update procs`, or `ut plugin install procs`.

By hand: download the program for your system and check it against `SHA256SUMS.txt`. On macOS and Linux, make it runnable (`chmod +x`); on macOS, remove the quarantine mark first: `xattr -d com.apple.quarantine <the program>`. Then:

```
ut plugin check -- /path/to/unifyterm-procs-0.7.0-<target>
ut plugin add procs -- /path/to/unifyterm-procs-0.7.0-<target>
```

Tested: the tests pass on Windows 11 x64 and macOS on Apple silicon here, and on Windows, macOS and Linux on GitHub Actions, with UnifyTerm 0.26's own client, against each machine's real processes; as UnifyTerm 0.26, 0.25, 0.24, 0.23, 0.22, 0.21, 0.16 and 0.15 start it.

Acceptance record: [`docs/acceptance-rules-0.26.md`](https://github.com/newdee/ut-plugins/blob/procs-v0.7.0/docs/acceptance-rules-0.26.md).
