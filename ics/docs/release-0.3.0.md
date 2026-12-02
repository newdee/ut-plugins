The ICS calendar plugin for [UnifyTerm](https://github.com/newdee/unifyterm): agents propose calendars; you give the link.

## New (UnifyTerm 0.22 or later)

- **Agents propose calendars.** `ut mcp` gives agents `ics_propose`: a calendar's name and color. A name taken (or proposed already), an empty name, or a color not offered is refused, with why. The proposal waits in the Calendars view as "proposed by <agent>", and the window tells you. There, `y` opens the add form filled in, and you give the link: an agent never gives or sees one. `n` declines. At most 50 wait.

## Not changed

- The agents' tool `ics_calendar_events` is as before (any day, 1 to 31 days).
- With UnifyTerm 0.21 or older, the plugin is as in 0.2.1. The calendars, the Calendars view and the kept files are as before.

## Needs

- UnifyTerm 0.11.0 or later; 0.13.0 for `ut plugin install`; 0.14.0 for the key Ctrl-Alt-C; 0.20.0 for the filters changed at once; 0.21.0 for the Calendars view; 0.22.0 for agents' proposals.

## Install

With UnifyTerm 0.13.0 or later: `ut plugin update ics`, or `ut plugin install ics`.

By hand: download the program for your system and check it against `SHA256SUMS.txt`. On macOS and Linux, make it runnable (`chmod +x`); on macOS, remove the quarantine mark first: `xattr -d com.apple.quarantine <the program>`. Then:

```
ut plugin check -- /path/to/unifyterm-ics-0.3.0-<target>
ut plugin add ics -- /path/to/unifyterm-ics-0.3.0-<target>
```

Tested: the tests pass on Windows 11 x64 here and on Windows, macOS and Linux on GitHub Actions, with UnifyTerm 0.22's own client and its own sealed secrets (a window's run and an agents' run on the same folder), and calendars served by the tests' own web server; as UnifyTerm 0.22, 0.21 and 0.14 start it.

Acceptance record: [`docs/acceptance-agents-0.22.md`](https://github.com/newdee/ut-plugins/blob/ics-v0.3.0/docs/acceptance-agents-0.22.md).
