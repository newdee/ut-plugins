# unifyterm-elasticsearch

Log search in Elasticsearch and OpenSearch, in [UnifyTerm](https://github.com/newdee/unifyterm),
read only: when did the errors start, what do they say, which service writes them, what came
just before one, and is it still happening, without opening Kibana. The indices and data streams
with their health, a search drawn as a log with the volume of its errors and warnings over it,
its hits as a table, the hits around one, searches kept, a search followed live. Agents search
when you say yes.

The plugin only reads: `GET`, and `POST` to `_search`. It never creates, closes or deletes an
index, and never writes a document.

## Needs

- UnifyTerm 0.26.0 or later (the log with its volume, the tree); 0.30.0 for agents to ask you
  before they search; 0.32.0 for the counts beside the filters. `ut plugin install` needs 0.13.0.
- Elasticsearch 7, 8 or 9, or OpenSearch 2 or 3, and an account that may call what the plugin
  reads: `GET /`, `/_cluster/health`, `/_cat/indices`, an index's `_settings`, `_mapping` and
  `_alias`, and `POST <target>/_search`.

## Install

With UnifyTerm 0.26.0 or later: `ut plugin install elasticsearch`.

By hand: download the program for your system from the
[releases](https://github.com/newdee/ut-plugins/releases) and check it against `SHA256SUMS.txt`,
or build it (`cargo build --release -p unifyterm-elasticsearch`); on macOS and Linux `chmod +x`
it, and on macOS remove the quarantine mark (`xattr -d com.apple.quarantine
unifyterm-elasticsearch-*`). Then:

```
ut plugin check -- /path/to/unifyterm-elasticsearch
ut plugin add elasticsearch -- /path/to/unifyterm-elasticsearch
```

Then, in its Connections view, `a`: a name, the address (`https://host:9200`), and a user and
password or an API key (both kept in UnifyTerm's secrets). Adding or changing one reads it first
(`GET /`): a wrong address or account is refused with the server's words.

The settings, all optional:

```toml
[plugins.elasticsearch.settings]
refresh_seconds = 60       # how often the indices are read again (30 to 3600)
agents_search = "ask"      # "free": agents search without asking you
locale = "zh-CN"           # over UnifyTerm's language
# Connections named here too (the password or key from the environment, never in this file):
connections = [
  { name = "prod", address = "https://es.example:9200", user = "reader", password_env = "ES_PASSWORD" },
  { name = "lab", address = "https://localhost:9200", api_key_env = "ES_API_KEY", tls = "insecure", ui = "https://kibana.example" },
]
```

A connection's fields: `name`, `address`, `user`, `password` or `api_key` (Elasticsearch's
`Authorization: ApiKey`), `tls` (`insecure`: a test server's own certificate), `time_field`
(default `@timestamp`), `ui` (the Kibana or Dashboards address `T` opens).

## What it does

| In UnifyTerm | What the plugin does |
|---|---|
| Indices | A tree: connection, then its indices and data streams: name, health (green, yellow, red), documents, size, shards (primaries × replicas), created, state. Those starting with `.` show under the filter Internal only. Filters: All, Trouble (yellow or red, or a connection that failed), Internal, with counts. |
| Details of an index | Its settings (shards, replicas, lifecycle policy, created), aliases, the data stream it backs, and the fields of its mapping with their types (the first 200). A connection's: its version, how many indices, how long the read took. |
| `n` Search here | On an index or data stream (a connection: every index, `*`): a form of query, range and most; the hits open in the Search view. |
| `e` Search | A form: connection, target (an index, a data stream or a pattern, `logs-*`), query (Lucene's: `level:error AND "timeout"`; empty: everything), range (15 minutes, 1 hour, 6 hours, 24 hours, 7 days; default 1 hour), most (default 500, 50 to 5,000). It opens filled with the last search. |
| Search | The hits as a log, oldest first: time, level, `[source]`, message, with the volume of errors and warnings over them. The title says "500 of 12,345 hits, the newest" when cut. UnifyTerm's keys work: `v` least level, `&` only the lines found, `n`/`N`, `H`/`L`. Level: the first of `level`, `log.level`, `severity`, `levelname`, `severity_text`, `detected_level`, `log_level`, else one at the message's start (`ERROR`, `[WARN]`, `level=error`, `error: …`). Source: the first of `service.name`, `service`, `service_name`, `app`, `kubernetes.container.name`, `container`, `job`. Message: `message`, `msg`, `log` or `@message`, else the whole document on one line. |
| Hits | The same hits as a table, newest first: time, level (error red, warning yellow), source, message. Filters: All, Errors, Warnings. Details: the whole document, each field on its line, and its index. `c`: the 50 hits before and after it from the same index and source, in the Search view. |
| Searches | The last 20 searches and those kept: when, connection, target, query, range, hits. `r` runs one again; `w` keeps it (kept ones are never dropped) or no longer; `x` forgets it. Kept in the plugin's folder. |
| `p` Live | The last search followed: made again every 2 s for hits newer than the newest shown, by `time_field`. It stops when the view is left, or after 3 failures in a row (it says why). UnifyTerm keeps the newest 10,000 lines (its `log_lines`). |
| `T` | The connection's `ui` in your browser. |
| `R` | Read the indices again. |
| Status line | Connections, those that failed, the last search's hits. |
| Agents | `ut mcp` gives agents the indices view (`elasticsearch_read`) and `elasticsearch_search` (`connection`, `target`, `query`, `minutes` up to 10,080, `most` up to 500): hits newest first, each with time, level, source, message and index, marked as data. Logs may hold personal data and keys, so it asks you first, naming the connection, target and query, unless `agents_search` is `"free"`. Agents change nothing. |

## Things to know

- Bounds: a background read of a connection 30 s, at most 8 connections at once; details 8 s;
  a search 30 s; 5,000 hits a search; an answer 64 MiB (a search past it: ask for fewer hits);
  2,000 indices a connection (more: cut, and the
  connection's details say so); a document's fields 64 KiB.
- What a server says is cleaned where it comes in: names on one line, control characters left
  out; messages keep their ANSI colors (UnifyTerm draws them).
- A connection named in the settings is read-only in the window: change it in the settings.
