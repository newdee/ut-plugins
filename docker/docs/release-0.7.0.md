The Docker plugin for [UnifyTerm](https://github.com/newdee/unifyterm), 0.7.0: the number of containers beside each filter.

## Changed

- **Counts beside the filters** (UnifyTerm 0.32): Running, All, Stopped and each Compose project show how many containers they keep, of those a search finds. A project's own row is not counted.
- Text from outside (names, titles, messages) shown on one line now shows a control character or a direction override as `�` instead of keeping it (from the shared plugin kit): such a character could move the terminal's cursor or turn the text around.
- A file the plugin keeps is written through a temporary file named for the process and the write, so two runs at once (the window's and `ut mcp`'s) never write over each other's half-written file (from the shared plugin kit).

## Needs

- UnifyTerm 0.15.0 or later; 0.16.0 or later for the charts; 0.17.0 or later for logs opened from a row only; 0.23.0 for the chart below the table; 0.25.0 for the projects' rows and the numbers; 0.26.0 for the colors, the lines, the log's bars and the timeline; 0.32.0 for the counts beside the filters.
- The docker command, and an engine it reaches (Docker Desktop, a remote engine, …).

## Install

With UnifyTerm 0.13.0 or later: `ut plugin update docker`, or `ut plugin install docker`.

By hand: download the program for your system and check it against `SHA256SUMS.txt`. On macOS and Linux, make it runnable (`chmod +x`); on macOS, remove the quarantine mark first: `xattr -d com.apple.quarantine <the program>`. Then:

```
ut plugin check -- /path/to/unifyterm-docker-0.7.0-<target>
ut plugin add docker -- /path/to/unifyterm-docker-0.7.0-<target>
```

Acceptance record: [`docs/acceptance-batch-2026-12-09.md`](https://github.com/newdee/ut-plugins/blob/docker-v0.7.0/docs/acceptance-batch-2026-12-09.md).
