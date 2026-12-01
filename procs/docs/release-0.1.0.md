The process plugin for [UnifyTerm](https://github.com/newdee/unifyterm): the machine's processes, the busiest first. First release; it needs UnifyTerm 0.15 and nothing else.

## New

- **Processes (Ctrl-Alt-P).** A table of the machine's processes: name, PID, CPU, memory, user, when it started, and a load tag ("high CPU" in red at 10% of the machine or more, "big memory" at 1 GiB or more). The busiest first. Filters: all, mine, busy. Beside it, the process's details: path, parent, status, CPU of one core, disk read and written, and its command line.
- **In the side column:** the busiest processes while you work.
- **End, force end** (`k`, `K`) every process marked, after you confirm. `k` asks a process to end (SIGTERM) on macOS and Linux; Windows has no such request, so there both end it at once. UnifyTerm itself and the processes above it are never ended, and a PID given since to another process is not ended in its place.
- **A tool for agents** (`ut mcp`, read only): `procs_top`, the busiest by CPU or memory, without command lines (they may hold passwords and keys).
- Works the same on Windows, macOS and Linux (the Rust library sysinfo).

## Needs

- UnifyTerm 0.15.0 or later.

## Install

With UnifyTerm 0.15.0 or later: `ut plugin install procs`.

By hand: download the program for your system and check it against `SHA256SUMS.txt`. On macOS and Linux, make it runnable (`chmod +x`); on macOS, remove the quarantine mark first: `xattr -d com.apple.quarantine <the program>`. Then:

```
ut plugin check -- /path/to/unifyterm-procs-0.1.0-<target>
ut plugin add procs -- /path/to/unifyterm-procs-0.1.0-<target>
```

Tested: the tests pass on Windows 11 x64 here and on Windows, macOS and Linux on GitHub Actions, with UnifyTerm 0.15's own reading of the protocol, against each machine's real processes (they start, find and end processes of their own).

Acceptance record: [`docs/acceptance-docker-procs-0.1.0.md`](https://github.com/newdee/ut-plugins/blob/procs-v0.1.0/docs/acceptance-docker-procs-0.1.0.md).
