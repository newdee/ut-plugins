The Git plugin for [UnifyTerm](https://github.com/newdee/unifyterm), 0.3.0: it shows on the web page of `ut plugin serve` (UnifyTerm 0.41).

## Changed

- **The web page** (`ut plugin serve`, UnifyTerm 0.41): the plugin says it knows the page, so the page shows it. A run for the page reads when asked and follows nothing; every action does something or answers a note.
- On the web page: repositories are read when the page asks and on `r`; the views are told of changes only in the window.
- A read that takes longer than the page waits (9 s) is answered with what was read last (the first time: "Still working on it"), and the view reads again once it is read (from the shared plugin kit).

## Needs

- UnifyTerm 0.15.0 or later; 0.22.0 for agents; 0.25.0 for the branches, the numbers and the diff; 0.32.0 for the counts beside the filters; 0.41.0 for the web page.

## Install

With UnifyTerm 0.13.0 or later: `ut plugin update git`, or `ut plugin install git`.

By hand: download the program for your system and check it against `SHA256SUMS.txt`. On macOS and Linux, make it runnable (`chmod +x`); on macOS, remove the quarantine mark first: `xattr -d com.apple.quarantine <the program>`. Then:

```
ut plugin check -- /path/to/unifyterm-git-0.3.0-<target>
ut plugin add git -- /path/to/unifyterm-git-0.3.0-<target>
```

Acceptance record, with every action run on the web page: [`docs/acceptance-web-mode.md`](https://github.com/newdee/ut-plugins/blob/git-v0.3.0/docs/acceptance-web-mode.md).
