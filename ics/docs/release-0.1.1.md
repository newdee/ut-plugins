The ICS calendar plugin for [UnifyTerm](https://github.com/newdee/unifyterm). A fix for agents' tool.

## Fixed

- **Agents read the calendars as they are now.** When UnifyTerm runs the plugin only for agents' tools (`ut mcp`) and no window keeps the calendars, the plugin used to read them once and give the same events for as long as it ran. It now reads them again once `poll_seconds` has passed (a calendar that has not changed is answered by its server as such, and costs little); what a window's run keeps is used while it is that fresh.

## Changed

- A start for a purpose this version does not know (a later UnifyTerm's) starts nothing but the hello.
- In what agents read, a form feed in a title, a place or a name is a space, as a line break already was.

## Needs

- UnifyTerm 0.11.0 or later; 0.13.0 for `ut plugin install`; 0.14.0 for the key Ctrl-Alt-C.

## Install

With UnifyTerm 0.13.0 or later: `ut plugin update ics`, or `ut plugin install ics`.

By hand: download the program for your system and check it against `SHA256SUMS.txt`. On macOS and Linux, make it runnable (`chmod +x`); on macOS, remove the quarantine mark first: `xattr -d com.apple.quarantine <the program>`. Then:

```
ut plugin check -- /path/to/unifyterm-ics-0.1.1-<target>
ut plugin add ics -- /path/to/unifyterm-ics-0.1.1-<target>
```

Tested: the tests pass on Windows 11 x64 here and on Windows, macOS and Linux on GitHub Actions, with UnifyTerm 0.14's own client and its own sealed secrets, and calendars served by the tests' own web server.

Acceptance record: [`docs/acceptance-docker-procs-0.1.0.md`](https://github.com/newdee/ut-plugins/blob/ics-v0.1.1/docs/acceptance-docker-procs-0.1.0.md).
