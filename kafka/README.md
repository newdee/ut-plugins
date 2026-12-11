# unifyterm-kafka

Kafka in [UnifyTerm](https://github.com/newdee/unifyterm). The topics with their backlog, the
consumer groups and how far behind they are (with a chart of the last hour), and the last
messages of a topic, read without a group and without a commit. Agents read the lag, and peek
when you allow it.

The plugin reads and tells. It never produces, deletes or moves an offset, for anyone.

It was the Kafka part of the `queues` plugin, which is now one plugin a product: kafka,
[rabbitmq](../rabbitmq/) and [rocketmq](../rocketmq/). The window is the same
(`ut-queuewin`), and this plugin carries only Kafka's client.

## Needs

- UnifyTerm 0.30.0 or later (an agent's peek asks you first, `person/confirm`); 0.21.0 draws the
  connections view, 0.22.0 lets agents read the views, 0.23.0 the chart below a table, 0.25.0 the
  tree and the numbers, 0.32.0 the counts beside the filters. `ut plugin install` needs 0.13.0.
- Nothing else: the Kafka client (librdkafka) is in the plugin. `T` opens `kcat` when found on
  PATH or named in the setting `kcat`.
- An account that may describe the cluster, the topics and the groups.

## Install

With UnifyTerm 0.30.0 or later: `ut plugin install kafka`.

By hand: download the program for your system from the
[releases](https://github.com/newdee/ut-plugins/releases) and check it against `SHA256SUMS.txt`,
or build it (`cargo build --release -p unifyterm-kafka`; it needs cmake and Perl for
librdkafka); on macOS and Linux `chmod +x` it, and on macOS remove the quarantine mark
(`xattr -d com.apple.quarantine unifyterm-kafka-*`). Then:

```
ut plugin check -- /path/to/unifyterm-kafka
ut plugin add kafka -- /path/to/unifyterm-kafka
```

The settings, all optional:

```toml
[plugins.kafka.settings]
refresh_seconds = 10   # how often the connections are read while the window runs (5 to 600)
lag_warn = 1000        # a group's lag over this is "lagging" (the filter and the numbers)
peek_count = 20        # p reads the last so many of each partition (1 to 500)
kcat = "/usr/local/bin/kcat"   # else found on PATH; or ["program", "first", "arguments"]
locale = "zh-CN"       # over UnifyTerm's language

# Connections may be written here too (changed here, not in the window). No password in this file:
# password_env names the environment variable that holds it.
[[plugins.kafka.settings.connections]]
name = "events"
address = "kafka-1.example:9092,kafka-2.example:9092"
user = "reader"
password_env = "EVENTS_PASSWORD"
mechanism = "SCRAM-SHA-512"   # none, PLAIN, SCRAM-SHA-256, SCRAM-SHA-512
tls = "on"             # off, on, insecure (a test server's own certificate)
```

### From the queues plugin

Your Kafka connections are not moved by themselves:

1. Connections in queues' settings: copy each `[[plugins.queues.settings.connections]]` whose
   `engine` is `kafka` to `[[plugins.kafka.settings.connections]]`. The `engine` line may stay
   or go.
2. Connections added in queues' window: add them again in this window. Their passwords were
   UnifyTerm secrets of the queues plugin: type each one again.
3. Remove the queues plugin when nothing is left in it (`ut plugin remove queues`). This also
   takes `[plugins.queues.settings]` out of the settings: copy what you need first.

## What it does

| In UnifyTerm | What the plugin does |
|---|---|
| Connections | Your connections: name, address (`host:9092,host:9092`), user (SASL), password (UnifyTerm keeps it as a secret), TLS, SASL mechanism. The state: when read, or why it fails. |
| Topics | A tree: each connection, its topics. Columns: name, kind, partitions, backlog, in/s and out/s (between two reads), groups, lag (the largest group's). Filters: All, Lagging, No consumers, Internal (only the internal ones, such as `__consumer_offsets`, hidden elsewhere), each with its count. At most 2,000 topics a connection, said when more. |
| Details of a topic | Each partition's leader, start and end, replicas in sync, the config set on the topic; then the groups that read it, each with its lag. |
| Groups | A tree: connection, group. Columns: name, state (Stable, Empty, Rebalancing, Dead), members, topics, lag, trend (rising, falling, flat over the last four reads). Filters: All, Lagging, Empty (no members but committed offsets), Rebalancing. |
| Details of a group | Each partition: its topic, the group's offset, the end, the lag, and the member reading it (client and host). |
| Chart | Below each table: the cursor's topic (backlog, largest lag) or group (lag), one point a read, over the last hour. |
| Numbers | Connections, failing, topics, backlog, groups lagging. |
| `p` Peek | The last `peek_count` messages of each partition, read with no group and committing nothing, in the Messages view: partition, offset, time, key, size, headers. Details: the headers, then the value (JSON laid out, text, or else hex; the first 64 KiB). |
| `c` Readers | From a topic to the first group that reads it. |
| `T` Tool | `kcat -L` for the cluster or the topic, in a tab, with the connection's TLS, SASL mechanism and user (`-X`). No password is passed: kcat cannot ask for one, so put `sasl.password` in kcat's own config file (`~/.config/kcat.conf`). A topic whose name starts with `-` is not passed (kcat would read it as an option): the cluster's view opens. |
| `R` Read again | Reads every connection now. |
| Agents | `ut mcp` gives agents the topics and groups views as tools, `kafka_lag` (groups with their lag, trend and the last hour as numbers) and `kafka_peek` (the last messages; each run asks you first, as messages may hold personal data). |

## Safe by default

- Nothing is produced, deleted or committed. A group's offsets are read by OffsetFetch from a
  client that never joins the group; a peek assigns offsets by hand and commits nothing (its group
  id never shows on the cluster). Checked against a real broker: a group's offsets are the same
  after reads and peeks.
- Passwords are UnifyTerm's secrets (or `password_env`); the plugin keeps their names only. No
  password is shown, kept in a file, given to agents, or put in an error.
- A run for agents only reads: it refuses actions and changes to the connections, and peeks
  only after you said yes in that run.
- Names, headers and values come from others. Every name and word from a broker is put on one
  line as soon as it is read: control and direction characters (which could move the terminal's
  cursor) become `�`. Names keep their spaces and length, as they also address the broker; a
  topic whose name held such characters is listed, but its peek fails. Other words (states,
  client ids, headers) are cut at 512 characters. A message's value is kept up to 64 KiB; a peek
  gives at most 500 messages.
- Each request has 10 s and a connection's read 30 s.

## Not in this version

- Producing, deleting, moving offsets, creating topics.
