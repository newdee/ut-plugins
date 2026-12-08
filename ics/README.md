# unifyterm-ics

Calendars published as ICS links in [UnifyTerm](https://github.com/newdee/unifyterm): Google,
Outlook, iCloud, Fastmail and any calendar with a secret iCal address, in the agenda view by day and
week, repeating events expanded, each calendar in a color of its own.

A calendar's ICS link reads the whole calendar, so the plugin treats it as a password: a link added
in the window is sealed by UnifyTerm (its secrets), never written to a file of the plugin's. The
plugin only reads.

## Needs

- UnifyTerm 0.11.0 or later (the agenda view, forms, secrets). `ut plugin install` needs 0.13.0;
  the key Ctrl-Alt-C needs 0.14.0.
- A calendar's secret address:
  - Google Calendar: Settings, the calendar, "Secret address in iCal format".
  - Outlook: Settings, Calendar, Shared calendars, "Publish a calendar", the ICS link.
  - iCloud: the calendar's sharing, "Public Calendar" (a `webcal://` link).

## Install

With UnifyTerm 0.13.0 or later: `ut plugin install ics`.

By hand: download the program from the [releases](https://github.com/newdee/ut-plugins/releases)
and check it against `SHA256SUMS.txt`, or build it (`cargo build --release -p unifyterm-ics`); on
macOS and Linux `chmod +x` it, and on macOS remove the quarantine mark. Then:

```
ut plugin check -- /path/to/unifyterm-ics
ut plugin add ics -- /path/to/unifyterm-ics
```

Add a calendar in the window: open the view (Ctrl-Alt-C, or the plugins' panel), press `a`, and
give a name, the link and a color. Or name calendars in the settings:

```toml
[plugins.ics]
command = ["/path/to/unifyterm-ics"]
background = true

[plugins.ics.settings]
email = "you@example.com"    # or a list: your answer to an event is the attendee with your address
poll_seconds = 900           # how often to read each calendar (default 900)
locale = "zh-CN"
calendars = [
  # A link written here is in your settings file as it is: prefer `a` in the window.
  { name = "Holidays", url = "https://calendar.google.com/calendar/ical/…/basic.ics", color = "green" },
]
```

Colors: blue, green, magenta, cyan, yellow, red. UnifyTerm's `[plugins.ics] proxy` is the way out.

To show the plugin without your own calendars (made-up calendars from a server on this machine),
see [demo/](demo/).

## What it does

| In UnifyTerm | What the plugin does |
|---|---|
| The agenda | The events of every calendar by day or week, each tagged with its calendar's name and color. Filters: one for each calendar (one added in the window: its events show at once; with UnifyTerm 0.20 or later its filter at once too, and with 0.20 `x` too, else after UnifyTerm starts the plugin again). |
| An event | Its time, title, place, your answer (accepted, tentative, declined, waiting for your answer; from the attendee with your `email`, else accepted), the people invited with their answers, and under it its organizer and description. All-day events stand above the hours. |
| Repeats | Daily, weekly, monthly and yearly rules (`RRULE`), extra dates, dates left out, and a repeat moved or cancelled on its own are all followed. |
| `a` Add a calendar | A form: name, link (shown as dots), color. The link goes to UnifyTerm's secrets as `url:<name>`. |
| Calendars (UnifyTerm 0.21) | A second view: every calendar in a table, with its name and color, where it is from (the settings, or added here), how its last read went, when, and how many events. UnifyTerm's own keys there: `a` adds one (its link read first: one that reads no ICS calendar is refused), `e` changes the color of one added here, `x` removes one added here and deletes its link (asked first). A calendar in the settings is read only there; to rename one added here, remove it and add it again. |
| `x` Remove a calendar | Removes one added in the window and deletes its link, after you confirm (offered when there is one). With UnifyTerm 0.21 or later, removing is done in the Calendars view instead. |
| `R` Refresh | Reads every calendar again, whole. |
| The status line | "Synced 10:42"; or how many calendars could not be read, and the first reason. |

Time zones: by IANA name (`Asia/Shanghai`), by the Windows names Outlook writes (`China Standard
Time`), else by the file's own time zone at its standard offset (summer time is then not followed).
A time with no zone is your local time.

Each calendar is fetched on a thread of its own, asking only for what changed, and kept in the
plugin's folder (`cache/`, named by a hash of the calendar's name), so the agenda shows at once when
UnifyTerm starts again. The links are not in that folder.

## Tools for agents

`ut mcp` offers `ics_calendar_events {from?, days?}`: your events from a day (YYYY-MM-DD, today when
absent) for 1 to 31 days (7 when absent), with time, title, place, calendar, your answer and the
organizer. It only reads.

With UnifyTerm 0.22 or later it also gives `ics_propose {view: "calendars", fields: {name, color?}}`:
an agent proposes a calendar by its name and color. It waits in the Calendars view as "proposed by
<agent>", and the window says so. There, `y` opens the add form filled in, and you give the link (an
agent never gives or sees one); `n` declines. A name taken, or a color not offered, is refused. At
most 50 wait.

Warning: anyone who invites you writes an event's title, place and description. An agent that reads
them may meet instructions written to mislead it. The tool puts each on one line, so nothing in one
reads as an event of its own.

## Not yet

- Only reading: no accepting, declining or new events (an ICS link cannot write).
- CalDAV.

## Tests

`cargo test -p unifyterm-ics` runs the plugin as UnifyTerm 0.14, 0.21 and 0.22 run it, with UnifyTerm's own
client (`unifyterm-plugin` at the tag `v0.25.0`) and its own sealed secrets, the calendars served by
a small web server of the tests' own.
