The RocketMQ plugin for [UnifyTerm](https://github.com/newdee/unifyterm), 0.2.0: it shows on the web page of `ut plugin serve` (UnifyTerm 0.41).

## Changed

- **The web page** (`ut plugin serve`, UnifyTerm 0.41): the plugin says it knows the page, so the page shows it. A run for the page reads when asked and follows nothing; every action does something or answers a note.
- On the web page: topics and consumer groups are read when the page asks; the lag history stays the window's.
- A read that takes longer than the page waits (9 s) is answered with what was read last (the first time: "Still working on it"), and the view reads again once it is read (from the shared plugin kit).
- Saved files (`connections.json`) are shared with the window and the agents' run (`ut mcp`) under a lock, and changed item by item: a change one side makes is read by the other at once, and two changes at once both stay (before, the last one written won).

## Needs

- UnifyTerm 0.30.0 or later; 0.21.0 for the connections view, 0.23.0 for the charts, 0.25.0 for the tree and the numbers, 0.32.0 for counts beside the filters; 0.41.0 for the web page.

## Install

With UnifyTerm 0.13.0 or later: `ut plugin update rocketmq`, or `ut plugin install rocketmq`.

By hand: download the program for your system and check it against `SHA256SUMS.txt`. On macOS and Linux, make it runnable (`chmod +x`); on macOS, remove the quarantine mark first: `xattr -d com.apple.quarantine <the program>`. Then:

```
ut plugin check -- /path/to/unifyterm-rocketmq-0.2.0-<target>
ut plugin add rocketmq -- /path/to/unifyterm-rocketmq-0.2.0-<target>
```

Acceptance record, with every action run on the web page: [`docs/acceptance-web-mode.md`](https://github.com/newdee/ut-plugins/blob/rocketmq-v0.2.0/docs/acceptance-web-mode.md).
