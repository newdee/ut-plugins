# unifyterm-syslog

This machine's own logs in [UnifyTerm](https://github.com/newdee/unifyterm), the same on every
system: Windows' event logs, Linux's journal, macOS's unified log. Which service or program keeps
failing, what it said, when, and whether it still does: the log's sources with their errors and
warnings, the errors grouped by message, and the log itself with the volume of its errors and
warnings drawn over it, searched and followed live. Agents read lines when you say yes.

The plugin only reads: it never writes, clears or rotates a log, and never asks for more rights.

## Needs

- UnifyTerm 0.26.0 or later (the log with its volume, the tree); 0.30.0 for agents to ask you
  before they read lines; 0.32.0 for the counts beside the filters. `ut plugin install` needs
  0.13.0.
- Windows: nothing more (the plugin reads through Windows' own Event Log API). Security needs an
  administrator; the row says so otherwise.
- Linux: `journalctl` (systemd); `systemctl` for a unit's state, optional. To read every user's
  and the system's lines, be in the `systemd-journal` or `adm` group; otherwise you see your own,
  and the status line says so.
- macOS: `log` (part of macOS).

## Install

With UnifyTerm 0.26.0 or later: `ut plugin install syslog`.

By hand: download the program for your system from the
[releases](https://github.com/newdee/ut-plugins/releases) and check it against `SHA256SUMS.txt`,
or build it (`cargo build --release -p unifyterm-syslog`); on macOS and Linux `chmod +x` it, and on
macOS remove the quarantine mark (`xattr -d com.apple.quarantine unifyterm-syslog-*`). Then:

```
ut plugin check -- /path/to/unifyterm-syslog
ut plugin add syslog -- /path/to/unifyterm-syslog
```

The settings, all optional:

```toml
[plugins.syslog.settings]
range = 60                 # minutes a log shows when opened (1 to 10080)
refresh_seconds = 60       # how often the sources and errors are read again (30 to 3600)
agents_lines = "ask"       # "free": agents read lines without asking you
system = "journal"         # windows, journal or macos; default this machine's
journalctl = "/usr/bin/journalctl"   # when not on PATH (also systemctl, log)
locale = "zh-CN"           # over UnifyTerm's language
```

## What it does

| In UnifyTerm | What the plugin does |
|---|---|
| Sources | Windows: System, Application, Security, Setup, then the channels written in the last 24 hours that hold records; a product with two channels or more folded under its name. Linux: system units, user units, then the identifiers and commands of the errors and warnings. macOS: the processes of the last hour's errors and faults. Columns: name, errors, warnings, last error, and a note when it cannot be read (with what would give the right). A row with errors is red. Filters: All, Failing, Quiet, with counts. |
| Details of a source | Its last 5 errors; Linux: the unit's state (`systemctl show`: active, sub-state, result, restarts); Windows: the channel's records, size and whether it is full. |
| Errors | The errors and warnings of the last 24 hours (macOS: the last hour), grouped by source, level and message, with the numbers, ids and times in the message set aside ("took 1234 ms" and "took 987 ms" are one group): source, level, message, times, first, last. Filters: All, Errors, Warnings. |
| Details of an error | The message whole, when it came (the last 20 times), and its last record's fields (Windows: provider, event id, task, data; Linux: unit, PID, command; macOS: subsystem, category, process). |
| Log | The chosen source's lines (all sources when none is chosen), the last `range` minutes, at most 5,000, with the volume of errors and warnings over them, followed while shown (read again every 2 s). An error's log shows its source from 30 minutes before its last time to 5 minutes after. |
| `l` | On a source or an error: its log. On a product: all its channels. |
| `e` | Search: a source, a text (any case), a range (15 minutes to 7 days) and the least level; the log of what is found, followed. The form keeps the last search. |
| `R` | Read the sources and errors again. |
| Status line | The errors of the last hour and the sources failing; when the read was cut, or only your own lines could be read, it says so. |
| Agents | The sources and errors views, and `syslog_lines` (`source`, `text`, `minutes` up to 1,440, `level`, `most` up to 500): lines newest first, marked as data. Logs may hold personal data, so it asks you first, naming the source and text, unless `agents_lines` is `"free"`. Agents change nothing. |

## Things to know

- Windows reads in the plugin through the Event Log API, not `wevtutil`: one query over many
  channels fails whole when one cannot be read, and `wevtutil` writes in the console's code page.
- A Windows channel's file is written each time its service starts, records or not; a channel
  without records is not listed.
- macOS's `logger` writes every priority as a Default record, read as information; macOS has no
  warning level. Reading an hour of errors and faults takes `log show` about 4 s on a busy Mac;
  the newest 20,000 are kept.
- Bounds: each read 15 s; 5,000 lines a log (the newest); a message 16 KiB (cut with `…`); 500
  sources (over that, the quiet ones are left out first); the newest 20,000 errors and warnings
  grouped. The status line says when the sources and errors were cut or the read ran out of
  time.
