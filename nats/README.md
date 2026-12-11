# unifyterm-nats

NATS JetStream in [UnifyTerm](https://github.com/newdee/unifyterm). The streams with their
backlog, the consumers and how far behind they are (with a chart of the last hour), and the last
messages of a stream, read by sequence without a consumer. Agents read the lag, and peek when you
allow it.

The plugin reads and tells. It never publishes, acknowledges, purges or deletes, and makes no
stream or consumer.

Its window is the one of [kafka](../kafka/), [rabbitmq](../rabbitmq/) and
[rocketmq](../rocketmq/) (`ut-queuewin`), in NATS's words: streams, consumers, sequences,
subjects. This plugin carries only NATS's client.

## Needs

- UnifyTerm 0.30.0 or later (an agent's peek asks you first, `person/confirm`); 0.21.0 draws the
  connections view, 0.22.0 lets agents read the views, 0.23.0 the chart below a table, 0.25.0 the
  tree and the numbers, 0.32.0 the counts beside the filters. `ut plugin install` needs 0.13.0.
- A NATS server with JetStream (2.10 or later; checked with 2.11 and 2.12). Core NATS keeps no
  message, so there is nothing to show without JetStream: the plugin says so.
- Nothing else: the client (async-nats, NATS's own) is in the plugin. `T` opens the `nats` CLI
  when found on PATH or named in the setting `nats_cli`.

## Install

With UnifyTerm 0.30.0 or later: `ut plugin install nats`.

By hand: download the program for your system from the
[releases](https://github.com/newdee/ut-plugins/releases) and check it against `SHA256SUMS.txt`,
or build it (`cargo build --release -p unifyterm-nats`); on macOS and Linux `chmod +x` it, and on
macOS remove the quarantine mark (`xattr -d com.apple.quarantine unifyterm-nats-*`). Then:

```
ut plugin check -- /path/to/unifyterm-nats
ut plugin add nats -- /path/to/unifyterm-nats
```

The settings, all optional:

```toml
[plugins.nats.settings]
refresh_seconds = 10   # how often the connections are read while the window runs (5 to 600)
lag_warn = 1000        # a consumer's pending over this is "lagging" (the filter and the numbers)
peek_count = 20        # p reads the last so many messages of a stream (1 to 500)
nats_cli = "/usr/local/bin/nats"   # else found on PATH; or ["program", "first", "arguments"]
locale = "zh-CN"       # over UnifyTerm's language

# Connections may be written here too (changed here, not in the window). No password in this
# file: password_env names the environment variable that holds it.
[[plugins.nats.settings.connections]]
name = "orders"
address = "nats://nats-1.example:4222, nats://nats-2.example:4222"
user = "reader"            # none: the password is a token
password_env = "ORDERS_NATS_PASSWORD"
tls = "on"                 # off, on, or insecure (any certificate: a test server's own)
creds = "/home/me/.nkeys/reader.creds"   # an NGS or operator account's creds file
```

## What it does

| In UnifyTerm | What the plugin does |
|---|---|
| Connections | Your connections: name, address (`nats://host:4222`, `tls://host:4222` or `host:4222`, several split by commas; no user or password in it), user, password (with no user: the token; UnifyTerm keeps it as a secret), TLS, creds (the path of a `.creds` file). The state: when read, or why it fails (no answer, refused, JetStream not on). |
| Streams | A tree: each connection, its streams. Columns: name, kind, backlog (the largest pending of its consumers; with none, its messages), in/s (its last sequence between two reads) and out/s (its furthest consumer's), consumers, lag (the largest pending), state (sealed, mirror of …, sourced, or `95% full` near its message or byte limit). Filters: All, Lagging, No consumers, Internal (the streams of key-value buckets, `KV_*`, and object stores, `OBJ_*`, hidden elsewhere), each with its count. At most 2,000 streams a connection, said when more. |
| Details of a stream | Subjects, storage, retention, replicas, the cluster's leader and peers (current, behind or offline), messages, bytes, each limit and how much of it is used, discard, duplicates window, sequences, the first and last message's time, deleted; then the consumers that read it, each with its pending. |
| Consumers | A tree: connection, consumer. Columns: name (`stream/consumer`: two streams may each have a consumer of one name), state (pull or push, ephemeral, paused), members (a push consumer's bound deliverer, or a pull consumer's waiting requests), stream, lag (its pending: messages not yet delivered to it), trend (rising, falling, flat over the last four reads). Filters: All, Lagging, Empty (nothing reads it now); Rebalancing, Kafka's and RocketMQ's, stays at 0. |
| Details of a consumer | Pending, ack pending, redelivered, waiting pulls, delivered and acknowledged stream sequences, last active, filter subjects, deliver and ack policy, ack wait, max deliver, max ack pending. |
| Chart | Below each table: the cursor's stream (backlog, largest lag) or consumer (lag), one point a read, over the last hour. |
| Numbers | Connections, failing, streams, backlog, consumers lagging. |
| `p` Peek | The last `peek_count` messages of the stream, got by sequence (deleted ones skipped), with no consumer: nothing is acknowledged. In the Messages view: sequence, time, subject, size, headers. Details: the headers, then the body (JSON laid out, text, or else hex; the first 64 KiB). |
| `c` Readers | From a stream to its first consumer. |
| `T` Tool | `nats` in a tab: `stream ls`, `stream info <stream>` or `consumer info <stream> <consumer>`, with `-s <address>`, the user and the creds path; never the password (nats asks for it, or reads its own context). A name starting with `-` is not passed: `stream ls` opens. |
| `R` Read again | Reads every connection now. |
| Agents | `ut mcp` gives agents the streams and consumers views as tools, `nats_lag` (consumers with their pending, trend and the last hour as numbers) and `nats_peek` (the last messages; each run asks you first, as messages may hold personal data). |

## Safe by default

- Nothing is published, acknowledged, purged or deleted, and no stream or consumer is made. A peek
  asks for messages by sequence (JetStream's `MSG.GET`). Checked against real servers: a
  consumer's pending is the same after reads and peeks.
- Passwords and tokens are UnifyTerm's secrets (or `password_env`); the plugin keeps their names
  only, and of a creds file its path. No secret is shown, kept in a file, given to agents, or put
  in an error.
- A run for agents only reads: it refuses actions and changes to the connections, and peeks
  only after you said yes in that run.
- Names, subjects, headers and bodies come from others. Every name and word from a server is put
  on one line as soon as it is read: control and direction characters (which could move the
  terminal's cursor) become `�`. Other words are cut at 512 characters. A body is kept up to
  64 KiB; a peek gives at most 500 messages.
- Each request has 10 s and a connection's read 30 s.

## Not in this version

- Publishing, acknowledging, purging, deleting, creating or changing streams and consumers.
- Core NATS subjects without JetStream, key-value and object store contents (their streams are
  listed as internal), the server's monitoring port.
- TLS with a client certificate, NKey seeds alone (a creds file holds both the JWT and the seed).