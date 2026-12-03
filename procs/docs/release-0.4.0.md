The processes plugin for [UnifyTerm](https://github.com/newdee/unifyterm): the machine's CPU, and the process at the cursor's, drawn below the table.

## New (UnifyTerm 0.23 or later)

- **A chart below the processes table.** It draws the machine's CPU and, as a second line, the share of it the process at the cursor takes. It follows the cursor: move to another process and the chart shows that one. `Tab` goes rows, chart, list of views. `z` lets the part you are in fill the view, and `z` again gives the chart its third back. On the chart, its own keys work (`1`-`9` hide or show a line, `h` `l` move along it).
- The machine's line keeps its place as the cursor moves: hidden with its number, it stays hidden.

## Not changed

- In the side column, the table shows its rows only, as before.
- The CPU, Memory, Network and Disks charts, and `c` and `m` on a process, are as in 0.3.0.
- With UnifyTerm 0.22 or older, the table is drawn alone, as before.

## Needs

UnifyTerm 0.15.0 or later; 0.16.0 or later for the charts; 0.23.0 for the chart below the table.

## Install

With UnifyTerm 0.15.0 or later: `ut plugin update procs`, or `ut plugin install procs`.

By hand: download the program for your system and check it against `SHA256SUMS.txt`. On macOS and Linux, make it runnable (`chmod +x`); on macOS, remove the quarantine mark first: `xattr -d com.apple.quarantine <the program>`. Then:

```
ut plugin check -- /path/to/unifyterm-procs-0.4.0-<target>
ut plugin add procs -- /path/to/unifyterm-procs-0.4.0-<target>
```

Tested: the tests pass on Windows 11 x64 here and on Windows, macOS and Linux on GitHub Actions, with UnifyTerm 0.23's own client against the machine's own processes (and two of the tests' own); as UnifyTerm 0.23, 0.22, 0.16 and 0.15 start it.

Acceptance record: [`docs/acceptance-chart-below-0.23.md`](https://github.com/newdee/ut-plugins/blob/procs-v0.4.0/docs/acceptance-chart-below-0.23.md).
