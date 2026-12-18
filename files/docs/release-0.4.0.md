The files plugin for [UnifyTerm](https://github.com/newdee/unifyterm), 0.4.0: it shows on the web page of `ut plugin serve` (UnifyTerm 0.41).

## Changed

- **The web page** (`ut plugin serve`, UnifyTerm 0.41): the plugin says it knows the page, so the page shows it. A run for the page reads when asked and follows nothing; every action does something or answers a note.
- On the web page: it starts in the window's folder, then browses on its own (what agents read as "now" stays the window's); `p` gives the path to copy; giving a file to an agent answers that the window does it.
- Copy and move (`c`, `m`) answer when they are done, with the result or why they failed; before, a run that does not watch never told it.
- Opening or trashing a file that is no longer there says "It is not there any more: <name>" ("它已经不在了"), instead of "IO error" or the system's raw error; a trash the system refuses says the system's words.
- A read that takes longer than the page waits (9 s) is answered with what was read last (the first time: "Still working on it"), and the view reads again once it is read (from the shared plugin kit).
- Saved files (`places.json`) are shared with the window and the agents' run (`ut mcp`) under a lock, and changed item by item: a change one side makes is read by the other at once, and two changes at once both stay (before, the last one written won).

## Needs

- UnifyTerm 0.30.0 or later; 0.32.0 for the counts beside the filters; 0.35.0 for `x` through UnifyTerm; 0.36.0 for `h` and for `icons = "auto"` to see the font; 0.38.0 for the colors and for pictures, PDFs, Markdown and JSON in the details; 0.40.0 for the whole-file preview, videos in the details and the wider details; 0.41.0 for the web page.

## Install

With UnifyTerm 0.13.0 or later: `ut plugin update files`, or `ut plugin install files`.

By hand: download the program for your system and check it against `SHA256SUMS.txt`. On macOS and Linux, make it runnable (`chmod +x`); on macOS, remove the quarantine mark first: `xattr -d com.apple.quarantine <the program>`. Then:

```
ut plugin check -- /path/to/unifyterm-files-0.4.0-<target>
ut plugin add files -- /path/to/unifyterm-files-0.4.0-<target>
```

Acceptance record, with every action run on the web page: [`docs/acceptance-web-mode.md`](https://github.com/newdee/ut-plugins/blob/files-v0.4.0/docs/acceptance-web-mode.md).
