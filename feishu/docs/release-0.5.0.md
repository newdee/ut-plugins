The Feishu plugin for [UnifyTerm](https://github.com/newdee/unifyterm), 0.5.0: it shows on the web page of `ut plugin serve` (UnifyTerm 0.41).

## Changed

- **The web page** (`ut plugin serve`, UnifyTerm 0.41): the plugin says it knows the page, so the page shows it. A run for the page reads when asked and follows nothing; every action does something or answers a note.
- On the web page: no event connection and no sync loop; a list reads one round when the last is older than a poll (it waits at most 6 s); `r` reads at once; a reply makes the next list read.
- A read that takes longer than the page waits (9 s) is answered with what was read last (the first time: "Still working on it"), and the view reads again once it is read (from the shared plugin kit).
- Saved files (`state.json` (read marks: each chat read as far as either side read it)) are shared with the window and the agents' run (`ut mcp`) under a lock, and changed item by item: a change one side makes is read by the other at once, and two changes at once both stay (before, the last one written won).

## Needs

- UnifyTerm 0.10.0 or later; 0.11.0 for the calendar, the agents' tools, the side column and the longer reply wait; 0.12.0 for `send_reply`; 0.13.0 for `ut plugin install`; 0.14.0 for the key Ctrl-Alt-F; 0.24.0 for rich-text messages as Markdown; 0.41.0 for the web page.

## Install

With UnifyTerm 0.13.0 or later: `ut plugin update feishu`, or `ut plugin install feishu`.

By hand: download the program for your system and check it against `SHA256SUMS.txt`. On macOS and Linux, make it runnable (`chmod +x`); on macOS, remove the quarantine mark first: `xattr -d com.apple.quarantine <the program>`. Then:

```
ut plugin check -- /path/to/unifyterm-feishu-0.5.0-<target>
ut plugin add feishu -- /path/to/unifyterm-feishu-0.5.0-<target>
```

Acceptance record, with every action run on the web page: [`docs/acceptance-web-mode.md`](https://github.com/newdee/ut-plugins/blob/feishu-v0.5.0/docs/acceptance-web-mode.md).
