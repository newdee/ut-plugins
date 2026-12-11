# elasticsearch and loki: a design for the two log search plugins

Two plugins, one window: `elasticsearch` (Elasticsearch and OpenSearch, one API) and `loki` (Grafana
Loki). Each installs alone and carries only its own client; the window below is the same in both,
written once in a crate they share (`logwin`). Where this page says "a connection" it is a cluster in
elasticsearch and a Loki in loki; the engine-only parts say which.

## 1. What it solves

A person whose services write their logs to Elasticsearch, OpenSearch or Loki asks: when did the
errors start, what do they say, which service writes them, what came just before one, and is it
still happening. Today that means opening Kibana or Grafana. The plugin answers in one window, read
only, with the log drawn as UnifyTerm draws logs: lines with their time and level, and their volume
over them.

## 2. Words

- A **connection**: one cluster or one Loki, with its account.
- A **target**: what a search reads. Elasticsearch and OpenSearch: an index, a data stream or a
  pattern (`logs-*`). Loki: a stream selector (`{app="api"}`).
- A **search**: a target, a query, a time range and a most. Elasticsearch and OpenSearch: the query
  is Lucene's (`query_string`: `level:error AND "timeout"`); empty is everything. Loki: the query is
  LogQL's pipeline after the selector (`|= "timeout" | json`).
- A **hit**: one log line found (a document; a Loki entry).

## 3. Connections (sources view `connections`)

Fields: `name`, `address` (`https://host:9200`;
`http://host:3100`), `user`, `password` (secret), `api_key` (secret; Elasticsearch's
`Authorization: ApiKey`; elasticsearch only), `tenant` (Loki's `X-Scope-OrgID`; loki only), `tls` (on, insecure: a test server's
own certificate), `time_field` (default `@timestamp`; elasticsearch only), `ui` (optional: the Kibana, Dashboards or
Grafana address `T` opens). The setting `connections` may name them too, with `password_env` and
`api_key_env`; `connections.json` keeps those added here (a secret's name, never its value).
Adding or changing one reads it first (`/` of Elasticsearch and OpenSearch, `/loki/api/v1/labels`
of Loki): a wrong address or account is refused with the server's words.

## 4. The window

- **View `indices`**: a tree table with details.
  - Rows: connection → index or data stream (Elasticsearch, OpenSearch; those starting with `.`
    hidden unless the filter Internal is on); connection → label → value (Loki: each label of the
    last 24 hours, and its values).
  - Columns: name (grows), health (green, yellow, red), docs, size, shards (primaries ×
    replicas), created. Loki: label, values (a label's; a connection's: all its values shown).
  - Filters: All, Trouble (red or yellow health, or a connection that failed), Internal. Counts.
  - Details: Elasticsearch, OpenSearch: settings (shards, replicas, lifecycle policy, created),
    aliases, the data stream it backs, the fields of its mapping with their types (the first 200).
    Loki: the label's values (the first 200), with each value's streams.
  - Keys: `n` search here (a form of query, range and most; the row is the target: an index or
    data stream; Loki: a label, `{label=~".+"}`, or a value, `{label="value"}`; an Elasticsearch
    or OpenSearch connection row searches `*`, a Loki one cannot be searched: a stream selector
    needs a label); `R` read again;
    `T` the connection's `ui` in the browser.
- **The search form** (`e`, on the search, hits, searches and live views; a log takes `n` for its
  next hit): connection, target, query, range (15 minutes, 1 hour,
  6 hours, 24 hours, 7 days, default 1 hour), most (default 500, 50 to 5,000). It opens filled with
  the last search.
- **View `search`**: a log component with its volume (`volume: true`), the last search's hits.
  - Lines, oldest first: time, level, `[source]`, message. Level: the first of `level`,
    `log.level`, `severity`, `levelname`, `severity_text`, `detected_level`, `log_level` in the
    document (a Loki line that is a JSON object is one), then among Loki's labels; else a level at
    the message's start (`ERROR`, `[WARN]`, `level=error`, `error: …`). Source: the first of
    `service.name`, `service`, `service_name`, `app`, `kubernetes.container.name`, `container`,
    `job`, the same way. Message: `message`, `msg`, `log`, `@message`; else the whole document on
    one line (a Loki line that is not JSON is its message).
  - The title says how many: "500 of 12,345 hits, the newest" when cut.
  - UnifyTerm's keys work: `v` least level, `&` only the lines found, `n`/`N`, `H`/`L` the
    volume's stretches, `o` open again (the same hits).
  - Keys: `e` search; `p` follow: the same search, live (view `live`); `l` is a log's next view.
- **View `hits`**: the same hits as a table, newest first, with details.
  - Columns: time, level (error red, warning yellow), source, message (grows).
  - Filters: All, Errors, Warnings. Counts.
  - Details: the whole document, each field on its line (sorted; nested ones as JSON laid out);
    the index or stream it came from.
  - Keys: `c` around it: the 50 hits before and after it from the same source (same index and
    `source`; Loki: the same stream), in view `search`; `e` search.
- **View `searches`**: the last 20 searches and those kept. Columns: when, connection, target,
  query, range, hits. Keys: `r` run it again (view `search`); `w` keep it (kept ones are never
  dropped) or no longer; `x` forget it. Kept in the plugin's folder.
- **View `live`**: a log component with its volume, the last search followed: the search again
  every 2 s for hits newer than the newest shown (Elasticsearch by `time_field`; Loki by its
  `start`, as its own `tail` does, without a websocket). It stops when the view is left, or after
  3 failures in a row (saying why). UnifyTerm keeps the newest lines (its `log_lines`, 10,000
  unless set).
- Reads: the indices when the window starts and every `refresh_seconds` (default 60, 30 to
  3600); a search when asked only. Status line: connections, failed, the last search's hits.

## 5. Agents

- Made read tools over `indices`. Not over `hits`: those are the person's search, kept only in
  the window's run; an agent searches with the tool below, which asks.
- `elasticsearch_search` / `loki_search` `{connection, target, query?, minutes?, most?}`: hits of the last `minutes` (default
  60, at most 10,080), at most `most` (default 100, at most 500), newest first, each with time,
  level, source, message and its index, marked as data. Logs may hold personal data and keys, so
  it asks the person first (UnifyTerm's `person/confirm`, naming the connection, target and query),
  unless the setting `agents_search` is `"free"` (default `"ask"`).
- Nothing changes anything: there is nothing to change.

## 6. Clients

- Elasticsearch and OpenSearch: their REST API over the kit's fetcher (ureq, rustls): `GET /`
  (version and the engine's name), `GET /_cluster/health`, `GET /_cat/indices?format=json&bytes=b`,
  `GET /<index>/_settings`, `/_mapping`, `/_alias`, `POST /<target>/_search` (`query_string`,
  a `range` on `time_field`, `sort` by it, `size`, `track_total_hits`). Elasticsearch 7, 8 and 9;
  OpenSearch 2 and 3.
- Loki: its HTTP API: `/loki/api/v1/labels`, `/label/<name>/values`, `/series`, `/query_range`
  (`direction=backward`, `limit`). Loki 2.9 and 3. Loki 3 is asked to keep a line's structured
  metadata and parsed labels apart from its stream's (`X-Loki-Response-Encoding-Flags:
  categorize-labels`); Loki 2.9 puts them among the stream's labels, and the plugin tells them
  apart by the stream selector it asked for.
- Requests are only reads: `GET`, and `POST` to `_search`. No index is created, closed or deleted.

## 7. Bounds

A background read of a connection 30 s, 8 connections at once; a read the window waits for (a
row's details) 8 s; a search 30 s; 5,000 hits a search; an answer 64 MiB (more: refused, saying to ask for fewer
hits); a document 64 KiB kept and shown; 2,000
indices and 2,000 label values a connection (more: cut, said in the connection's details).
What a server says is cleaned where it comes in: names on one line, control characters left out,
long words cut at 512 characters; messages keep their ANSI colors (UnifyTerm draws them).

## 8. How it is built and checked

- Crates `elasticsearch` (`unifyterm-elasticsearch`) and `loki` (`unifyterm-loki`), each its
  engine's client and words; `logwin` (a library, not released alone): the search form, the log,
  hits and searches views, kept searches, following, the agents' search tool, behind one trait an
  engine fills (list targets, a target's details, search, newer than).
- Tests: each engine's API faked in the tests (answers shaped as the real servers answer, checked
  byte by byte against them at acceptance); the real servers named by `ELASTICSEARCH_TEST_ADDRESS`,
  `OPENSEARCH_TEST_ADDRESS`, `LOKI_TEST_ADDRESS` (skipped when unset).
- Acceptance: Elasticsearch 8 and 9, OpenSearch 3 and Loki 3 in docker, fed with made-up logs of
  three made-up services; deleted after.
