The ICS calendar plugin for [UnifyTerm](https://github.com/newdee/unifyterm): calendars published as ICS links (Google, Outlook, iCloud, Fastmail) in the agenda view. First release.

## New

- **The calendar (Ctrl-Alt-C).** The events of every calendar by day or week, each tagged with its calendar's name and color: time, title, place, your answer (with `email` set), the people invited with their answers, the organizer and description. All-day events stand above the hours.
- **Repeats followed:** repeat rules, extra dates, dates left out, and a repeat moved or cancelled on its own.
- **Time zones:** IANA names, the Windows names Outlook writes, else the file's own zone at its standard offset.
- **Links kept sealed:** `a` adds a calendar with a form (name, link shown as dots, color); the link goes to UnifyTerm's secrets, never to a file of the plugin's. `x` removes one added this way and deletes its link (asked first). Calendars can also be named in the settings.
- **Opens at once:** each calendar is read in the background every `poll_seconds` (15 minutes), asking only for what changed, and kept, so the agenda shows at once: a week was answered in 0.8 to 1.9 milliseconds here.
- **A tool for agents** (`ut mcp`, read only): `ics_calendar_events {from?, days?}`.

## Warning

Anyone who invites you writes an event's title, place and description; an agent that reads them through the tool may meet instructions written to mislead it. The tool only reads and puts each on one line.

## Needs

- UnifyTerm 0.11.0 or later (agenda, forms, secrets); 0.13.0 for `ut plugin install`; 0.14.0 for the key Ctrl-Alt-C.
- A calendar's secret ICS address (the README says where Google, Outlook and iCloud show it).

## Install

With UnifyTerm 0.13.0 or later: `ut plugin install ics`, then open the calendar and press `a`.

By hand: download the program for your system and check it against `SHA256SUMS.txt`. On macOS and Linux, make it runnable (`chmod +x`); on macOS, remove the quarantine mark first: `xattr -d com.apple.quarantine <the program>`. Then:

```
ut plugin check -- /path/to/unifyterm-ics-0.1.0-<target>
ut plugin add ics -- /path/to/unifyterm-ics-0.1.0-<target>
```

Tested: the tests pass on Windows 11 x64 here and on Windows, macOS and Linux on GitHub Actions, with UnifyTerm 0.14's own client and its own sealed secrets, and calendars served by the tests' own web server. A real calendar (Apple's public holidays for China): read in 1.2 to 1.3 seconds (2 runs), each week answered in 0.8 to 1.9 milliseconds.

Acceptance record: [`docs/acceptance-github-rss-ics-0.1.0.md`](https://github.com/newdee/ut-plugins/blob/ics-v0.1.0/docs/acceptance-github-rss-ics-0.1.0.md).
