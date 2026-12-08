The files plugin for [UnifyTerm](https://github.com/newdee/unifyterm): `h` goes up a folder, and the icons follow UnifyTerm's font.

## Changed

- **`h` goes up a folder** in Files, with UnifyTerm 0.36 or later: `l` goes into a folder, `h` back out, the cursor on the folder you left. `-` still does it too, and `h` works from an empty folder as well. On the row of views, `h` stays UnifyTerm's "view before" (`?` notes this beside `h`). Before 0.36, `h` is UnifyTerm's ("to the list"), and the plugin does not offer it.
- **The icons follow the font.** `icons = "auto"` is the new default: a Nerd Font's icons when UnifyTerm's window says its font (or one of its fallback fonts) draws them, emoji otherwise. UnifyTerm 0.36 tells this from the glyphs, not from the font's name, and restarts the plugins when the font changes. `icons = "nerd"` and `icons = "emoji"` still choose, whatever the font. With older UnifyTerm, `auto` is emoji, as in 0.1.1.
- With UnifyTerm 0.36, every plugin's text is drawn in UnifyTerm's font: the Nerd Font icons show in the list too, not only in the preview.

Nothing else changed: the same views, settings and actions as 0.1.1.

## Needs

- UnifyTerm 0.30.0 or later; 0.32.0 for the counts beside the filters; 0.35.0 for `x` through UnifyTerm; 0.36.0 for `h` and for `icons = "auto"` to see the font.

## Install

With UnifyTerm 0.30.0 or later: `ut plugin install files` (or `ut plugin update files`).

By hand: download the program for your system and check it against `SHA256SUMS.txt`. On macOS and Linux, make it runnable (`chmod +x`); on macOS, remove the quarantine mark first: `xattr -d com.apple.quarantine <the program>`. Then:

```
ut plugin check -- /path/to/unifyterm-files-0.1.2-<target>
ut plugin add files -- /path/to/unifyterm-files-0.1.2-<target>
```

Acceptance record: [`docs/acceptance-files-0.1.2.md`](https://github.com/newdee/ut-plugins/blob/files-v0.1.2/docs/acceptance-files-0.1.2.md).
