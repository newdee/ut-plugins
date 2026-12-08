The database plugin for [UnifyTerm](https://github.com/newdee/unifyterm), 0.1.1: a fix to 0.1.0.

## Changed

- One row is "1 row", not "1 rows": in a statement's result, its note, a table's count (`c`) and "1 row changed".
- Text from outside (names, titles, messages) shown on one line now shows a control character or a direction override as `�` instead of keeping it (from the shared plugin kit): such a character could move the terminal's cursor or turn the text around.

## Needs

- UnifyTerm 0.30.0 or later (0.25.0 draws the tree and the numbers).
- Nothing else: the drivers are in the plugin, SQLite built in.

## Install

With UnifyTerm 0.30.0 or later: `ut plugin install db`.

By hand: download the program for your system and check it against `SHA256SUMS.txt`. On macOS and Linux, make it runnable (`chmod +x`); on macOS, remove the quarantine mark first: `xattr -d com.apple.quarantine <the program>`. Then:

```
ut plugin check -- /path/to/unifyterm-db-0.1.1-<target>
ut plugin add db -- /path/to/unifyterm-db-0.1.1-<target>
```

Acceptance record: [`docs/acceptance-batch-2026-12-09.md`](https://github.com/newdee/ut-plugins/blob/db-v0.1.1/docs/acceptance-batch-2026-12-09.md).
