The Kafka plugin for [UnifyTerm](https://github.com/newdee/unifyterm), 0.1.0: Kafka's topics, consumer groups and their lag, and the last messages, read only. New: the Kafka part of the `queues` plugin, now a plugin of its own.

## What it does

- **Topics**: each connection's topics as a tree, with backlog, in/s and out/s, groups and the largest lag. Filters: All, Lagging (over `lag_warn`, or rising), No consumers, Internal. Details: each partition's leader, offsets and replicas in sync, the topic's own config, then the groups that read it.
- **Groups**: consumer groups with state, members, topics, lag and trend. Details: each partition's offset, end, lag and the member reading it.
- **Charts**: the last hour of a topic's backlog and lag, or a group's lag, below each table.
- **`p` Peek**: the last messages of each partition, read with no group and committing nothing. Details show headers and the value (JSON laid out, text or hex).
- **`c`** goes to a topic's first group; **`T`** opens `kcat` with the connection's TLS, SASL mechanism and user; **`R`** reads again.
- **Agents**: the topics and groups views, `kafka_lag` (lag, trend, the last hour) and `kafka_peek` (after you say yes in that run).
- Connections are added in the window (the password kept as a UnifyTerm secret) or named in the settings with `password_env`. SASL PLAIN and SCRAM, TLS.

## From the queues plugin

- The window is the one queues showed for Kafka. What changed: no engine field (the plugin is Kafka's), no `P` (that is RabbitMQ's), and the agents' tools are named `kafka_lag` and `kafka_peek`.
- Connections are not moved by themselves. Copy the Kafka ones from `[[plugins.queues.settings.connections]]` to `[[plugins.kafka.settings.connections]]`, and add again those you added in queues' window, with their passwords. The README says how.
- The plugin carries only Kafka's client (librdkafka), not RabbitMQ's or RocketMQ's.

## Needs

- UnifyTerm 0.30.0 or later; 0.21.0 for the connections view, 0.23.0 for the charts, 0.25.0 for the tree and the numbers, 0.32.0 for counts beside the filters.
- Optional: `kcat` for `T`.

## Install

With UnifyTerm 0.30.0 or later: `ut plugin install kafka`.

By hand: download the program for your system and check it against `SHA256SUMS.txt`. On macOS and Linux, make it runnable (`chmod +x`); on macOS, remove the quarantine mark first: `xattr -d com.apple.quarantine <the program>`. Then:

```
ut plugin check -- /path/to/unifyterm-kafka-0.1.0-<target>
ut plugin add kafka -- /path/to/unifyterm-kafka-0.1.0-<target>
```

Acceptance record: [`docs/acceptance-batch-1211.md`](https://github.com/newdee/ut-plugins/blob/kafka-v0.1.0/docs/acceptance-batch-1211.md).
