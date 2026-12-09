The files plugin for [UnifyTerm](https://github.com/newdee/unifyterm), 0.2.1: a fix to 0.2.0.

## Fixed

- Windows: a path written with `/` (the setting `start = "~/projects"`, a folder typed in the copy or move form, a path an agent gives) is taken in Windows' own form, `\`. Before, the details, the status line and the rows' paths mixed both, as `C:/Users/a/projects\notes.md`.
- Places added by an older version with `/` are read in the same form, so `x` removes them.

## Needs

- UnifyTerm 0.30.0 or later; 0.32.0 for the counts beside the filters; 0.35.0 for `x` through UnifyTerm; 0.36.0 for `h` and for `icons = "auto"` to see the font; 0.38.0 for the colors and for pictures, PDFs, Markdown and JSON in the details.

## Install

With UnifyTerm 0.30.0 or later: `ut plugin install files` (or `ut plugin update files`).

By hand: download the program for your system and check it against `SHA256SUMS.txt`. On macOS and Linux, make it runnable (`chmod +x`); on macOS, remove the quarantine mark first: `xattr -d com.apple.quarantine <the program>`. Then:

```
ut plugin check -- /path/to/unifyterm-files-0.2.1-<target>
ut plugin add files -- /path/to/unifyterm-files-0.2.1-<target>
```

Acceptance record: [`docs/acceptance-files-0.2.0.md`](https://github.com/newdee/ut-plugins/blob/files-v0.2.1/docs/acceptance-files-0.2.0.md) (section 0.2.1).
