# unifyterm-loki

Log search in Grafana Loki, in [UnifyTerm](https://github.com/newdee/unifyterm), read only: when
did the errors start, what do they say, which service writes them, what came just before one,
and is it still happening, without opening Grafana. The labels and their values, a LogQL search
drawn as a log with the volume of its errors and warnings over it, its lines as a table, the
lines around one, searches kept, a search followed live. Agents search when you say yes.

The plugin only reads (`GET`): it never pushes or deletes a line.

## Needs

- UnifyTerm 0.26.0 or later (the log with its volume, the tree); 0.30.0 for agents to ask you
  before they search; 0.32.0 for the counts beside the filters. `ut plugin install` needs 0.13.0.
- Loki 2.9 or 3.

## Install

With UnifyTerm 0.26.0 or later: `ut plugin install loki`.

By hand: download the program for your system from the
[releases](https://github.com/newdee/ut-plugins/releases) and check it against `SHA256SUMS.txt`,
or build it (`cargo build --release -p unifyterm-loki`); on macOS and Linux `chmod +x` it, and on
macOS remove the quarantine mark (`xattr -d com.apple.quarantine unifyterm-loki-*`). Then:

```
ut plugin check -- /path/to/unifyterm-loki
ut plugin add loki -- /path/to/unifyterm-loki
```

Then, in its Connections view, `a`: a name, the address (`http://host:3100`), and, when Loki asks
for them, a user and password (kept in UnifyTerm's secrets) and a tenant. Adding or changing one
reads it first (`/loki/api/v1/labels`): a wrong address or account is refused with the server's
words.

The settings, all optional:

```toml
[plugins.loki.settings]
refresh_seconds = 60       # how often the labels are read again (30 to 3600)
agents_search = "ask"      # "free": agents search without asking you
locale = "zh-CN"           # over UnifyTerm's language
# Connections named here too (the password from the environment, never in this file):
connections = [
  { name = "prod", address = "https://loki.example", user = "reader", password_env = "LOKI_PASSWORD", tenant = "team-a", ui = "https://grafana.example" },
]
```

A connection's fields: `name`, `address`, `user`, `password`, `tenant` (Loki's `X-Scope-OrgID`),
`tls` (`insecure`: a test server's own certificate), `ui` (the Grafana address `T` opens).

## What it does

| In UnifyTerm | What the plugin does |
|---|---|
| Labels | A tree: connection, then each label of the last 24 hours, then its values: name, how many values. Labels starting with `__` show under the filter Internal only. Filters: All, Trouble (a connection that failed), Internal, with counts. |
| Details of a label or value | A label's values (the first 200); a value's streams (the first 200). A connection's: its version, how many labels, how long the read took. The Values column of a connection's row counts all its values shown. |
| `n` Search here | On a label (`{service_name=~".+"}`) or a value (`{service_name="api"}`): a form of query, range and most; the lines open in the Search view. A connection's row cannot be searched: a stream selector needs a label. |
| `e` Search | A form: connection, target (a stream selector, `{service_name="api"}`), query (LogQL after the selector: `\|= "timeout" \| json`; empty: every line), range (15 minutes, 1 hour, 6 hours, 24 hours, 7 days; default 1 hour), most (default 500, 50 to 5,000). It opens filled with the last search. |
| Search | The lines as a log, oldest first: time, level, `[source]`, message, with the volume of errors and warnings over them. The title says how many when cut. UnifyTerm's keys work: `v` least level, `&` only the lines found, `n`/`N`, `H`/`L`. Level: a JSON line's own (`level`, `severity`, …), else the stream's or Loki's labels (`level`, `detected_level`, …), else one at the message's start (`ERROR`, `[WARN]`, `level=error`, `error: …`). Source: the first of `service_name`, `app`, `container`, `job` (and the others Elasticsearch documents use), the same way. |
| Hits | The same lines as a table, newest first: time, level (error red, warning yellow), source, message. Filters: All, Errors, Warnings. Details: the line, its stream's labels, and (Loki 3) its structured metadata and the labels the query's parsers found, apart. `c`: the 50 lines before and after it in the same stream, in the Search view. |
| Searches | The last 20 searches and those kept: when, connection, target, query, range, hits. `r` runs one again; `w` keeps it (kept ones are never dropped) or no longer; `x` forgets it. Kept in the plugin's folder. |
| `p` Live | The last search followed: made again every 2 s for lines newer than the newest shown, as Loki's own `tail` does, without a websocket. It stops when the view is left, or after 3 failures in a row (it says why). UnifyTerm keeps the newest 10,000 lines (its `log_lines`). |
| `T` | The connection's `ui` in your browser. |
| `R` | Read the labels again. |
| Status line | Connections, those that failed, the last search's hits. |
| Agents | `ut mcp` gives agents the labels view (`loki_read`) and `loki_search` (`connection`, `target`, `query`, `minutes` up to 10,080, `most` up to 500): lines newest first, each with time, level, source, message and stream, marked as data. Logs may hold personal data and keys, so it asks you first, naming the connection, target and query, unless `agents_search` is `"free"`. Agents change nothing. |

## Things to know

- Bounds: a background read of a connection 30 s, at most 8 connections at once; details 8 s;
  a search 30 s; 5,000 lines a search; an answer 64 MiB (a search past it: ask for fewer
  lines); 2,000 label values a connection (more: cut, and the
  connection's details say so).
- Loki 3 is asked to keep a line's structured metadata and parsed labels apart from its stream's
  (`X-Loki-Response-Encoding-Flags: categorize-labels`); Loki 2.9 puts them among the stream's
  labels, and the plugin tells them apart by the stream selector it asked for.
- What a server says is cleaned where it comes in: names on one line, control characters left
  out; messages keep their ANSI colors (UnifyTerm draws them).
- A connection named in the settings is read-only in the window: change it in the settings.
