The processes plugin for [UnifyTerm](https://github.com/newdee/unifyterm), 0.8.0: the number of processes, connections and sockets beside each filter.

## Changed

- **Counts beside the filters** (UnifyTerm 0.32), in all three tables: Processes (All, Mine, Busy: the processes a search finds, not the ones above them in the tree), Connections (All, Established, Mine, Outside) and Listening (All, TCP, UDP, Mine, Open).
- Text from outside (names, titles, messages) shown on one line now shows a control character or a direction override as `�` instead of keeping it (from the shared plugin kit): such a character could move the terminal's cursor or turn the text around.

## Needs

- UnifyTerm 0.15.0 or later; 0.16.0 or later for the charts; 0.23.0 for the chart below the table; 0.25.0 for the tree and the numbers; 0.26.0 for the colors and the lines; 0.32.0 for the counts beside the filters.

## Install

With UnifyTerm 0.13.0 or later: `ut plugin update procs`, or `ut plugin install procs`.

By hand: download the program for your system and check it against `SHA256SUMS.txt`. On macOS and Linux, make it runnable (`chmod +x`); on macOS, remove the quarantine mark first: `xattr -d com.apple.quarantine <the program>`. Then:

```
ut plugin check -- /path/to/unifyterm-procs-0.8.0-<target>
ut plugin add procs -- /path/to/unifyterm-procs-0.8.0-<target>
```

Acceptance record: [`docs/acceptance-batch-2026-12-09.md`](https://github.com/newdee/ut-plugins/blob/procs-v0.8.0/docs/acceptance-batch-2026-12-09.md).
