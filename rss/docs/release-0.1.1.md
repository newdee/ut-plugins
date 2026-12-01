The RSS plugin for [UnifyTerm](https://github.com/newdee/unifyterm). A fix for agents' tools.

## Fixed

- **Agents read the feeds as they are now.** When UnifyTerm runs the plugin only for agents' tools (`ut mcp`) and no window keeps the feeds, the plugin used to read them once and give the same articles for as long as it ran. It now reads them again once `poll_seconds` has passed; what a window's run keeps is used while it is that fresh.

## Changed

- A start for a purpose this version does not know (a later UnifyTerm's) starts nothing but the hello.
- In what agents read, a form feed in a title or a feed's name is a space, as a line break already was.

## Needs

- UnifyTerm 0.11.0 or later; 0.13.0 for `ut plugin install`; 0.14.0 for the key Ctrl-Alt-R.

## Install

With UnifyTerm 0.13.0 or later: `ut plugin update rss`, or `ut plugin install rss`.

By hand: download the program for your system and check it against `SHA256SUMS.txt`. On macOS and Linux, make it runnable (`chmod +x`); on macOS, remove the quarantine mark first: `xattr -d com.apple.quarantine <the program>`. Then:

```
ut plugin check -- /path/to/unifyterm-rss-0.1.1-<target>
ut plugin add rss -- /path/to/unifyterm-rss-0.1.1-<target>
```

Tested: the tests pass on Windows 11 x64 here and on Windows, macOS and Linux on GitHub Actions, with UnifyTerm 0.14's own reading of the protocol and feeds served by the tests' own web server.

Acceptance record: [`docs/acceptance-docker-procs-0.1.0.md`](https://github.com/newdee/ut-plugins/blob/rss-v0.1.1/docs/acceptance-docker-procs-0.1.0.md).
