The Docker plugin for [UnifyTerm](https://github.com/newdee/unifyterm), 0.8.0: it shows on the web page of `ut plugin serve` (UnifyTerm 0.41).

## Changed

- **The web page** (`ut plugin serve`, UnifyTerm 0.41): the plugin says it knows the page, so the page shows it. A run for the page reads when asked and follows nothing; every action does something or answers a note.
- On the web page: containers are read when the page asks; nothing is followed (`docker stats`, `docker events` run only for the window); logs open as asked, and a log opened again goes on from its last line.
- `r` (refresh) reads at once where no rounds run; before, it woke nothing there.
- A read that takes longer than the page waits (9 s) is answered with what was read last (the first time: "Still working on it"), and the view reads again once it is read (from the shared plugin kit).

## Needs

- UnifyTerm 0.15.0 or later; 0.16.0 or later for the charts; 0.17.0 or later for logs opened from a row only; 0.23.0 for the chart below the table; 0.25.0 for the projects' rows and the numbers; 0.26.0 for the colors, the lines, the log's bars and the timeline; 0.32.0 for the counts beside the filters; 0.41.0 for the web page.

## Install

With UnifyTerm 0.13.0 or later: `ut plugin update docker`, or `ut plugin install docker`.

By hand: download the program for your system and check it against `SHA256SUMS.txt`. On macOS and Linux, make it runnable (`chmod +x`); on macOS, remove the quarantine mark first: `xattr -d com.apple.quarantine <the program>`. Then:

```
ut plugin check -- /path/to/unifyterm-docker-0.8.0-<target>
ut plugin add docker -- /path/to/unifyterm-docker-0.8.0-<target>
```

Acceptance record, with every action run on the web page: [`docs/acceptance-web-mode.md`](https://github.com/newdee/ut-plugins/blob/docker-v0.8.0/docs/acceptance-web-mode.md).
