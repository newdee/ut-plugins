The processes plugin for [UnifyTerm](https://github.com/newdee/unifyterm): a process is no longer taken for one above UnifyTerm by a pid given again.

## Fixed

- **`x` and `X` could refuse to end a process, saying it was UnifyTerm itself or one above it, when it was not.** The plugin never ends UnifyTerm or the processes above it, and finds them up the line of parents. On Windows, a process keeps the pid of its parent after that parent ends, and the system may give that pid to a newer process: that one was then taken for an ancestor. A parent now has to have started no later than its child; the line ends at one that started after.

## Not changed

Everything else is as in 0.4.0. UnifyTerm and the processes above it are still never ended.

## Needs

UnifyTerm 0.15.0 or later; 0.16.0 or later for the charts; 0.23.0 for the chart below the table.

## Install

With UnifyTerm 0.15.0 or later: `ut plugin update procs`, or `ut plugin install procs`.

By hand: download the program for your system and check it against `SHA256SUMS.txt`. On macOS and Linux, make it runnable (`chmod +x`); on macOS, remove the quarantine mark first: `xattr -d com.apple.quarantine <the program>`. Then:

```
ut plugin check -- /path/to/unifyterm-procs-0.4.1-<target>
ut plugin add procs -- /path/to/unifyterm-procs-0.4.1-<target>
```

Tested: the tests pass on Windows 11 x64 here and on Windows, macOS and Linux on GitHub Actions, with UnifyTerm 0.24's own client against the machine's own processes.

Acceptance record: [`docs/acceptance-formats-0.24.md`](https://github.com/newdee/ut-plugins/blob/procs-v0.4.1/docs/acceptance-formats-0.24.md) (the section on CI).
