The system logs plugin for [UnifyTerm](https://github.com/newdee/unifyterm), 0.1.0: this machine's own logs (Windows' event logs, Linux's journal, macOS's unified log), read only and shown the same way on all three. New.

## What it does

- **Sources**: Windows' channels (System, Application, Security, Setup, then those written in the last 24 hours that hold records; a product with two channels or more folded under its name), Linux's units and the identifiers of its errors, macOS's processes. Each with its errors, warnings and last error; a row with errors is red, and one that cannot be read says why (Security needs an administrator; the journal of others needs the `systemd-journal` or `adm` group). Filters: All, Failing, Quiet, with counts. Details: the last 5 errors, a Linux unit's state (`systemctl show`), a Windows channel's records and size.
- **Errors**: the last 24 hours' errors and warnings (macOS: the last hour), grouped by source, level and message, with the numbers, ids and times in the message set aside. Details: the message whole, when it came, and its last record's fields.
- **Log**: a source's lines (or all), with the volume of errors and warnings drawn over them, followed live while shown. **`l`** on a source or an error opens it (an error's: around its last time). **`e`** searches: a source, a text, a range from 15 minutes to 7 days, the least level. **`R`** reads again.
- **Agents**: the sources and errors views, and `syslog_lines` (lines of a source, a text, a level, the last minutes). It asks you first, naming what it reads, unless you set `agents_lines = "free"`. Agents change nothing.

## Things to know

- The plugin never writes, clears or rotates a log, and never asks for more rights.
- Windows is read through its own Event Log API, in the plugin: no `wevtutil`, no console code pages.
- macOS has no warning level, and its `logger` writes every priority as a Default record. Reading an hour of errors and faults takes `log show` about 4 s on a busy Mac; the newest 20,000 are kept, and the status line says so.
- The plugin's tests run on Windows (against this machine's own event logs, read only), Linux and macOS (with pretend `journalctl`, `systemctl` and `log`, and against the real journal and unified log with a made-up line written by `logger`).

## Needs

- UnifyTerm 0.26.0 or later; 0.30.0 for agents to ask you before reading lines; 0.32.0 for the counts beside the filters.
- Linux: `journalctl` (and `systemctl`, optional). macOS and Windows: nothing more.

## Install

With UnifyTerm 0.26.0 or later: `ut plugin install syslog`.

By hand: download the program for your system and check it against `SHA256SUMS.txt`. On macOS and Linux, make it runnable (`chmod +x`); on macOS, remove the quarantine mark first: `xattr -d com.apple.quarantine <the program>`. Then:

```
ut plugin check -- /path/to/unifyterm-syslog-0.1.0-<target>
ut plugin add syslog -- /path/to/unifyterm-syslog-0.1.0-<target>
```

Acceptance record: [`docs/acceptance-batch-1211.md`](https://github.com/newdee/ut-plugins/blob/syslog-v0.1.0/docs/acceptance-batch-1211.md).
