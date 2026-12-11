The Loki plugin for [UnifyTerm](https://github.com/newdee/unifyterm), 0.1.0: log search in Grafana Loki, read only. New.

## What it does

- **Labels**: each connection's labels of the last 24 hours and their values. Filters: All, Trouble (a connection that failed), Internal (labels starting with `__`), with counts. Details: a label's values, a value's streams.
- **Search** (`e`, or `n` on a label or a value): a stream selector, a LogQL pipeline (`|= "timeout" | json`), a range from 15 minutes to 7 days, and how many lines (50 to 5,000). The lines are drawn as a log with the volume of errors and warnings over them; each line's level and source come from the line itself (JSON) or the labels (`level`, `detected_level`, `service_name`, …).
- **Hits**: the same lines as a table; the details keep a line's stream labels apart from its structured metadata and parsed labels (Loki 3). **`c`** shows the 50 lines before and after one in the same stream.
- **Searches**: the last 20, and those you keep (`w`); `r` runs one again.
- **`p`**: the search followed live, every 2 s, as Loki's own `tail` does, without a websocket. **`T`**: the connection's Grafana. **`R`**: read again.
- **Agents**: the labels view, and `loki_search`, which asks you first each time (logs can hold personal data) unless you set `agents_search = "free"`. Agents change nothing.

## Things to know

- The plugin only reads. A connection's password is kept in UnifyTerm's secrets; a tenant goes as `X-Scope-OrgID`.
- Loki 2.9 and 3. Checked against both in docker, fed with made-up lines; the plugin's tests run on Windows, Linux and macOS.

## Needs

- UnifyTerm 0.26.0 or later; 0.30.0 for agents to ask you before searching; 0.32.0 for the counts beside the filters.

## Install

With UnifyTerm 0.26.0 or later: `ut plugin install loki`.

By hand: download the program for your system and check it against `SHA256SUMS.txt`. On macOS and Linux, make it runnable (`chmod +x`); on macOS, remove the quarantine mark first: `xattr -d com.apple.quarantine <the program>`. Then:

```
ut plugin check -- /path/to/unifyterm-loki-0.1.0-<target>
ut plugin add loki -- /path/to/unifyterm-loki-0.1.0-<target>
```

Acceptance record: [`docs/acceptance-batch-1211.md`](https://github.com/newdee/ut-plugins/blob/loki-v0.1.0/docs/acceptance-batch-1211.md).
