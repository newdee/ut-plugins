The database plugin for [UnifyTerm](https://github.com/newdee/unifyterm), 0.1.2: three keys that UnifyTerm takes first now have keys of their own.

## Changed (keys)

- **Preview with a filter is `V`** (was `f`; `v` is still Preview). `f` is the next filter in every view, so the action never ran by its key.
- **Run a statement is `r`** (was `q`). `q` leaves UnifyTerm's plugin window in every view.
- **Open in a terminal is `T`** (was `t`). Tables is a tree, and `t` there switches between a tree and flat rows.

## Needs

- UnifyTerm 0.30.0 or later (0.25.0 draws the tree and the numbers).
- Nothing else: the drivers are in the plugin, SQLite built in.
## Install

With UnifyTerm 0.30.0 or later: `ut plugin install db`.

By hand: download the program for your system and check it against `SHA256SUMS.txt`. On macOS and Linux, make it runnable (`chmod +x`); on macOS, remove the quarantine mark first: `xattr -d com.apple.quarantine <the program>`. Then:

```
ut plugin check -- /path/to/unifyterm-db-0.1.2-<target>
ut plugin add db -- /path/to/unifyterm-db-0.1.2-<target>
```

Acceptance record: [`docs/acceptance-keys-2026-12-09.md`](https://github.com/newdee/ut-plugins/blob/db-v0.1.2/docs/acceptance-keys-2026-12-09.md).
