The files plugin for [UnifyTerm](https://github.com/newdee/unifyterm), 0.1.3: a fix to 0.1.2.

## Changed

- One entry is "1 entry", not "1 entries": in a folder's preview, a place's details and what agents read (`files_list`).

## Needs

- UnifyTerm 0.30.0 or later; 0.32.0 for the counts beside the filters; 0.35.0 for `x` through UnifyTerm; 0.36.0 for `h` and for `icons = "auto"` to see the font.

## Install

With UnifyTerm 0.30.0 or later: `ut plugin install files` (or `ut plugin update files`).

By hand: download the program for your system and check it against `SHA256SUMS.txt`. On macOS and Linux, make it runnable (`chmod +x`); on macOS, remove the quarantine mark first: `xattr -d com.apple.quarantine <the program>`. Then:

```
ut plugin check -- /path/to/unifyterm-files-0.1.3-<target>
ut plugin add files -- /path/to/unifyterm-files-0.1.3-<target>
```

Acceptance record: [`docs/acceptance-batch-2026-12-09.md`](https://github.com/newdee/ut-plugins/blob/files-v0.1.3/docs/acceptance-batch-2026-12-09.md).
