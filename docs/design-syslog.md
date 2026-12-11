# syslog: a design for the system logs plugin

## 1. What it solves

A person asks of their own machine: what went wrong on it lately, which service or program keeps
failing, what did it say, and is it still happening. Each system keeps these logs its own way
(Windows' event logs, Linux's journal, macOS's unified log), each read with a different tool. The
plugin shows all three the same way: the sources of the log, the errors grouped, and the log itself
as UnifyTerm draws logs (time, level, the volume over it).

## 2. The system's own tools

The plugin reads the logs the way each system offers, in its machine-readable form; it never
writes or clears a log.

| System | Sources | Lines | Follow |
|---|---|---|---|
| Windows | the Event Log API (`wevtapi.dll`): the channels written in the last 24 hours that hold records (`EvtGetLogInfo`; a channel's file is written each time its service starts, records or not: 214 here, 49 with records), and System, Application, Security, Setup always | `EvtQuery` a channel at a time (XPath of time and level, newest first; a channel that cannot be read says so and the others are read), each record as XML with its message (`EvtFormatMessage`) | read again every 2 s, the records after the newest told |
| Linux | `journalctl --field _SYSTEMD_UNIT` (the units), and the sources of the errors and warnings: a line's source is its unit, else its user unit, else its identifier (`SYSLOG_IDENTIFIER`), else its command (`_COMM`) | `journalctl -o json --no-pager -r --since … --until … -n <n> [-u unit \| --user-unit unit \| -t identifier \| _COMM=command] [-p level]` | read again every 2 s |
| macOS | the processes of the last hour's errors and faults (a subsystem is in a line's fields) | `log show --style ndjson --start … --end … --predicate <…>` | read again every 2 s |

- Why the API on Windows, not `wevtutil`: one query over many channels fails whole when one of
  them is not readable (Security, without an administrator: measured, exit 5); finding the
  channels written lately takes one `wevtutil gli` a channel (1,240 here, 19 ms each); and
  `wevtutil` writes in the console's code page. No maintained crate wraps the API safely, so
  `windows.rs` is the second place `unsafe` is allowed (procs's sysctl is the first), small and
  only calls of the API.
- Following reads again every 2 s on all three (as the log search plugins do), not
  `journalctl -f` or `log stream`: one way to follow, and a closed log stops at once.
- Each program can be named in the settings (`journalctl`, `systemctl`, `log`), and `system`
  chooses the reader (`windows`, `journal`, `macos`; default this machine's): the tests drive the
  journal's and macOS's readers with pretend programs on every system.

- Levels, the same words for all three: Windows' Critical and Error are errors, Warning a warning,
  Information and Verbose the rest; the journal's priorities 0 to 3 are errors, 4 a warning;
  macOS's Fault and Error are errors (macOS has no warning level), Default, Info and Debug the rest.
- Without the rights to read a source (Windows' Security channel needs an administrator; the
  journal of other users needs the `systemd-journal` or `adm` group), the source says so in its
  row, with what would give the right; the plugin never asks for more rights.
- WSL: a Linux of its own; the plugin running on Windows reads Windows.

## 3. The window

- **View `sources`**: a tree table with details.
  - Rows: Windows: channel (System, Application, Security, Setup, then the others written in the
    last 24 hours that hold records, `Microsoft-Windows-…` folded under their product when it has
    two channels or more here). Linux: system
    units, then user units, identifiers, commands. macOS: process (flat; a line's subsystem and
    category are in its fields).
  - Columns: name (grows), errors, warnings, last error (when), and a note when it cannot be read
    (with what would give the right). A row with errors is red; one with a note and no errors
    yellow. Of the last 24 hours (macOS: the
    last hour, `log show` reads slowly). No count of all lines: no system counts a source's lines
    without reading them all.
  - Filters: All, Failing (errors in the last 24 hours), Quiet (no errors or warnings in the
    last 24 hours).
    Counts.
  - Details: the last 5 errors of the source (time and message); Linux: the unit's state from
    `systemctl show` (active, failed, restarts); Windows: the channel's size and whether it is
    full.
  - Keys: `l` its log (view `log`, the source chosen); `R` read again. A row with children (a
    Windows product) shows the log of all its children.
- **View `errors`**: a table with details: the last 24 hours' errors and warnings, grouped by
  source and message (numbers, ids and times in the message set aside when grouping, so "took
  1234 ms" and "took 987 ms" are one group).
  - Columns: source, level, message (grows), times, first, last.
  - Filters: All, Errors, Warnings. Counts.
  - Details: the message whole, the times it came (the last 20), the fields of its last record
    (Windows: event id, provider, task; Linux: unit, PID, executable; macOS: subsystem, category,
    process path).
  - Keys: `l` the log of its source around its last time (view `log`).
- **View `log`**: a log component with its volume (`volume: true`): the chosen source's lines
  (all sources when none is chosen), the last `range` (setting, default 1 hour), at most 5,000,
  then followed while shown. UnifyTerm's keys: `v` least level, `&` only the lines found, `n N`,
  `H L` the volume's stretches, `o` read again.
  - Key `e` search (a log takes `n` for its next hit): a form with the source, a text, the range (15 minutes, 1 hour, 6 hours, 24
    hours, 7 days) and the least level.
- Reads: the sources and errors when the window starts and every `refresh_seconds` (default 60,
  30 to 3600); the log when shown and followed.
- Status line: errors of the last hour, the sources failing.

## 4. Agents

- Made read tools over `sources` and `errors`.
- `syslog_lines {source?, text?, minutes?, level?, most?}`: lines of the last `minutes` (default
  60, at most 1,440), at most `most` (default 100, at most 500), newest first, marked as data.
  Logs may hold personal data, so it asks the person first (UnifyTerm's `person/confirm`, naming
  the source and text), unless the setting `agents_lines` is `"free"` (default `"ask"`).
- Nothing changes anything: the plugin never clears, writes or rotates a log.

## 5. Bounds

Each tool run 15 s (a follow runs while shown, and stops after 3 failed reads in a row); 5,000
lines a read (UnifyTerm keeps the lines told); a message 16 KiB; 500 sources; the errors view groups
the last 24 hours' newest 20,000 errors and warnings (more: cut, said). One reading thread, and one
more for each log shown.

## 6. How it is built and checked

- Crate `syslog` (`unifyterm-syslog`): one file a system (`windows.rs`, `journal.rs`,
  `macos.rs`) behind one trait, `group.rs` (the message's shape for grouping), `words.rs`,
  `main.rs`. A line is the log search plugins' `Hit` (logwin): its level, source, message and
  fields, drawn and detailed the same. The log search window itself is not shared: it is made for
  connections to servers, and this plugin has none.
- Tests: the journal's and macOS's output faked by pretend programs (`examples/fake_journalctl`,
  `examples/fake_log`, `examples/fake_systemctl`: JSON lines and ndjson copied in shape from real
  output), driven through UnifyTerm's protocol crate on every system; the Windows reader against
  this machine's own event logs (read only), and its XML reading with made-up records.
- Acceptance: the real reader on each system (Windows here; Linux in WSL, whose journal runs; the
  Mac), with made-up lines written first where a person may write them (`logger` on Linux and
  macOS) and found again; on Windows writing a record needs an administrator, so the test reads
  the records there: System, Application, Security, Setup listed first, and System's lines of the
  last week found, each of source System. macOS's `logger` writes every priority as a Default
  record (measured), read as info; the journal keeps the priority.
