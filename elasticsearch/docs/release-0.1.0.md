The Elasticsearch plugin for [UnifyTerm](https://github.com/newdee/unifyterm), 0.1.0: log search in Elasticsearch and OpenSearch, read only. New.

## What it does

- **Indices**: each connection's indices and data streams with their health, documents, size, shards and creation date. Filters: All, Trouble (yellow or red, or a connection that failed), Internal (those starting with `.`), with counts. Details: settings, aliases, the data stream it backs, and its mapping's fields.
- **Search** (`e`, or `n` on an index): a target (an index, a data stream or a pattern), a Lucene query, a range from 15 minutes to 7 days, and how many hits (50 to 5,000). The hits are drawn as a log with the volume of errors and warnings over them; each line's level, source and message are read from the usual fields (`log.level`, `service.name`, `message`, …).
- **Hits**: the same hits as a table, with each document whole in the details. **`c`** shows the 50 hits before and after one, from the same index and source.
- **Searches**: the last 20, and those you keep (`w`); `r` runs one again.
- **`p`**: the search followed live, every 2 s. **`T`**: the connection's Kibana or Dashboards. **`R`**: read again.
- **Agents**: the indices view, and `elasticsearch_search`, which asks you first each time (logs can hold personal data) unless you set `agents_search = "free"`. Agents change nothing.

## Things to know

- The plugin only reads: `GET`, and `POST` to `_search`. A connection's password or API key is kept in UnifyTerm's secrets.
- Elasticsearch 7, 8 and 9, and OpenSearch 2 and 3. Checked against Elasticsearch 8 and 9 and OpenSearch 3 in docker, fed with made-up logs; the plugin's tests run on Windows, Linux and macOS.

## Needs

- UnifyTerm 0.26.0 or later; 0.30.0 for agents to ask you before searching; 0.32.0 for the counts beside the filters.

## Install

With UnifyTerm 0.26.0 or later: `ut plugin install elasticsearch`.

By hand: download the program for your system and check it against `SHA256SUMS.txt`. On macOS and Linux, make it runnable (`chmod +x`); on macOS, remove the quarantine mark first: `xattr -d com.apple.quarantine <the program>`. Then:

```
ut plugin check -- /path/to/unifyterm-elasticsearch-0.1.0-<target>
ut plugin add elasticsearch -- /path/to/unifyterm-elasticsearch-0.1.0-<target>
```

Acceptance record: [`docs/acceptance-batch-1211.md`](https://github.com/newdee/ut-plugins/blob/elasticsearch-v0.1.0/docs/acceptance-batch-1211.md).
