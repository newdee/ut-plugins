# unifyterm-rocketmq

RocketMQ in [UnifyTerm](https://github.com/newdee/unifyterm). The topics with their backlog, the
consumer groups and how far behind they are (with a chart of the last hour), and the last
messages of a topic, read by offset without a group. Agents read the lag, and peek when you allow
it.

The plugin reads and tells. It never produces, deletes or moves an offset, for anyone.

It was the RocketMQ part of the `queues` plugin, which is now one plugin a product:
[kafka](../kafka/), [rabbitmq](../rabbitmq/) and rocketmq. The window is the same
(`ut-queuewin`), and this plugin carries only RocketMQ's client.

## Needs

- UnifyTerm 0.30.0 or later (an agent's peek asks you first, `person/confirm`); 0.21.0 draws the
  connections view, 0.22.0 lets agents read the views, 0.23.0 the chart below a table, 0.25.0 the
  tree and the numbers, 0.32.0 the counts beside the filters. `ut plugin install` needs 0.13.0.
- Nothing else: the client (rocketmq-rust's) is in the plugin. `T` opens `mqadmin` when found on
  PATH or named in the setting `mqadmin`.
- With ACL on: an access key that may read the topics and groups and pull (a peek pulls as
  `TOOLS_CONSUMER`).

## Install

With UnifyTerm 0.30.0 or later: `ut plugin install rocketmq`.

By hand: download the program for your system from the
[releases](https://github.com/newdee/ut-plugins/releases) and check it against `SHA256SUMS.txt`,
or build it (`cargo build --release -p unifyterm-rocketmq`); on macOS and Linux `chmod +x` it,
and on macOS remove the quarantine mark (`xattr -d com.apple.quarantine unifyterm-rocketmq-*`).
Then:

```
ut plugin check -- /path/to/unifyterm-rocketmq
ut plugin add rocketmq -- /path/to/unifyterm-rocketmq
```

The settings, all optional:

```toml
[plugins.rocketmq.settings]
refresh_seconds = 10   # how often the connections are read while the window runs (5 to 600)
lag_warn = 1000        # a group's lag over this is "lagging" (the filter and the numbers)
peek_count = 20        # p reads the last so many of each queue (1 to 500)
mqadmin = "/opt/rocketmq/bin/mqadmin"   # else found on PATH; or ["program", "first", "arguments"]
locale = "zh-CN"       # over UnifyTerm's language

# Connections may be written here too (changed here, not in the window). No secret key in this
# file: password_env names the environment variable that holds it.
[[plugins.rocketmq.settings.connections]]
name = "orders"
address = "ns-1.example:9876;ns-2.example:9876"   # the name servers
user = "reader-access-key"   # with ACL: the access key
password_env = "ORDERS_SECRET_KEY"
```

### From the queues plugin

Your RocketMQ connections are not moved by themselves:

1. Connections in queues' settings: copy each `[[plugins.queues.settings.connections]]` whose
   `engine` is `rocketmq` to `[[plugins.rocketmq.settings.connections]]`. The `engine` line may
   stay or go.
2. Connections added in queues' window: add them again in this window. Their secret keys were
   UnifyTerm secrets of the queues plugin: type each one again.
3. Remove the queues plugin when nothing is left in it (`ut plugin remove queues`). This also
   takes `[plugins.queues.settings]` out of the settings: copy what you need first.

## What it does

| In UnifyTerm | What the plugin does |
|---|---|
| Connections | Your connections: name, address (the name servers, `host:9876;host:9876`), user (the ACL access key), password (the secret key; UnifyTerm keeps it as a secret). The state: when read, or why it fails. |
| Topics | A tree: each connection, its topics. Columns: name, kind, partitions (message queues), backlog, in/s and out/s (between two reads), groups, lag (the largest group's). Filters: All, Lagging, No consumers, Internal (only RocketMQ's system, retry and dead-letter topics, hidden elsewhere), each with its count. At most 2,000 topics a connection, said when more. |
| Details of a topic | Each queue's broker and offsets, permission and order; then the groups that read it, each with its lag. |
| Groups | A tree: connection, group. Columns: name, state (push or pull, clustering or broadcasting, or Empty), members, topics, lag, trend (rising, falling, flat over the last four reads). Filters: All, Lagging, Empty (no client online but offsets kept), Rebalancing. |
| Details of a group | Each queue: its topic, the group's offset, the end, the lag, and the member reading it. |
| Chart | Below each table: the cursor's topic (backlog, largest lag) or group (lag), one point a read, over the last hour. |
| Numbers | Connections, failing, topics, backlog, groups lagging. |
| `p` Peek | The last `peek_count` messages of each queue, pulled by offset with no group and committing nothing, in the Messages view: partition (broker and queue, `broker-a:3`), offset, time, keys, size, headers (properties and tags). Details: the properties and tags, then the body (JSON laid out, text, or else hex; the first 64 KiB). |
| `c` Readers | From a topic to the first group that reads it. |
| `T` Tool | `mqadmin` in a tab: the topic list, a topic's status, or a group's consumer progress, on the connection's name servers. With ACL, mqadmin's own config holds the keys. A topic or group whose name starts with `-` is not passed (mqadmin would read it as an option): the topic list opens. |
| `R` Read again | Reads every connection now. |
| Agents | `ut mcp` gives agents the topics and groups views as tools, `rocketmq_lag` (groups with their lag, trend and the last hour as numbers) and `rocketmq_peek` (the last messages; each run asks you first, as messages may hold personal data). |

## Safe by default

- Nothing is produced, deleted or committed. A peek pulls by offset and commits nothing. Checked
  against a real cluster: a group's offsets are the same after reads and peeks.
- Secret keys are UnifyTerm's secrets (or `password_env`); the plugin keeps their names only. No
  key is shown, kept in a file, given to agents, or put in an error (the client may repeat it:
  the plugin replaces it with `***`).
- A run for agents only reads: it refuses actions and changes to the connections, and peeks
  only after you said yes in that run.
- Names, properties and bodies come from others. Every name and word from a server is put on one
  line as soon as it is read: control and direction characters (which could move the terminal's
  cursor) become `�`. Names keep their spaces and length, as they also address the server; a
  topic whose name held such characters is listed, but its peek fails. Other words (states,
  client ids, properties) are cut at 512 characters. A body is kept up to 64 KiB; a peek gives at
  most 500 messages.
- Each request has 10 s and a connection's read 30 s.

## Not in this version

- Producing, deleting, resetting offsets, creating topics.
- TLS (the client is built without it).
- With Java consumers, which member holds a queue (the client library cannot read their answer
  yet).
