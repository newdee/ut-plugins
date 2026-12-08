The files plugin for [UnifyTerm](https://github.com/newdee/unifyterm): Nerd Font icons, and `x` opened by UnifyTerm.

## New

- **`icons = "nerd"`** in the settings shows a Nerd Font's icons in place of the emoji: in Files, Places, Found and the details. They are keepane's (its dashboard's Files), so both look the same; kinds only this plugin marks (links, music, video, disk images, Java and others) have their own. Use it when UnifyTerm's font is a Nerd Font: other fonts draw them as boxes. Not set, or `"emoji"`: the emoji, as before. Another value is said in the status line, and the emoji are used.

## Changed

- **`x`** with UnifyTerm 0.35 or later asks UnifyTerm to open the file (`host/open` with a path), so the program stays open when the plugin stops. With older UnifyTerm the plugin opens it itself, as before, and the program may close when UnifyTerm stops the plugin (on Windows it does). A file gone since it was listed is said, and nothing is opened.

Nothing else changed: the same views, settings and actions as 0.1.0.

## Needs

- UnifyTerm 0.30.0 or later; 0.32.0 for the counts beside the filters; 0.35.0 for `x` through UnifyTerm.

## Install

With UnifyTerm 0.30.0 or later: `ut plugin install files` (or `ut plugin update files`).

By hand: download the program for your system and check it against `SHA256SUMS.txt`. On macOS and Linux, make it runnable (`chmod +x`); on macOS, remove the quarantine mark first: `xattr -d com.apple.quarantine <the program>`. Then:

```
ut plugin check -- /path/to/unifyterm-files-0.1.1-<target>
ut plugin add files -- /path/to/unifyterm-files-0.1.1-<target>
```

Tested: the tests pass on Windows 11 x64, Linux (WSL) and macOS on Apple silicon here; `ut plugin check` of UnifyTerm accepts it.

Acceptance record: [`docs/acceptance-files-0.1.1.md`](https://github.com/newdee/ut-plugins/blob/files-v0.1.1/docs/acceptance-files-0.1.1.md).