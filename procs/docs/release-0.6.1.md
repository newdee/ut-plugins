The processes plugin for [UnifyTerm](https://github.com/newdee/unifyterm): on macOS, every process under its parent.

## Fixed

- **macOS: another user's process now has its parent and its start.** In 0.6.0, root's and the system's processes (here 165 of 527) stood at the top of the tree, with no start time: sysinfo reads them with a call macOS refuses to one not the administrator. The plugin now reads those two from the kernel's table of processes, as `ps` does (`sysctl(KERN_PROC)`), without the administrator. Here every process but `launchd` is under its parent (571 of 572).
- Their rows show when they started, and are named by it: a PID the system gives again later is not taken for them.

Their user is still not shown on macOS: that is not changed.

## Not changed

Everything else is as in 0.6.0. Windows and Linux read as before.

## Needs

UnifyTerm 0.15.0 or later; 0.16.0 or later for the charts; 0.23.0 for the charts below the tables; 0.22.0 for agents to read the sockets; 0.25.0 for the tree and the numbers.

## Install

With UnifyTerm 0.15.0 or later: `ut plugin update procs`, or `ut plugin install procs`.

By hand: download the program for your system and check it against `SHA256SUMS.txt`. On macOS and Linux, make it runnable (`chmod +x`); on macOS, remove the quarantine mark first: `xattr -d com.apple.quarantine <the program>`. Then:

```
ut plugin check -- /path/to/unifyterm-procs-0.6.1-<target>
ut plugin add procs -- /path/to/unifyterm-procs-0.6.1-<target>
```

Tested: the tests pass on Windows 11 x64 and macOS on Apple silicon here, and on Windows, macOS and Linux on GitHub Actions. On macOS a test reads the kernel's table and finds this test's own process in it with its parent and start, and finds at most 5 processes at the top of the tree.

Acceptance record: [`docs/acceptance-tree-0.25.md`](https://github.com/newdee/ut-plugins/blob/procs-v0.6.1/docs/acceptance-tree-0.25.md).
