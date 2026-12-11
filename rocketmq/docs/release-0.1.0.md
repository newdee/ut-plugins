The RocketMQ plugin for [UnifyTerm](https://github.com/newdee/unifyterm), 0.1.0: RocketMQ's topics, consumer groups and their lag, and the last messages, read only. New: the RocketMQ part of the `queues` plugin, now a plugin of its own.

## What it does

- **Topics**: each connection's topics as a tree, with backlog, in/s and out/s, groups and the largest lag. Filters: All, Lagging (over `lag_warn`, or rising), No consumers, Internal (system, retry and dead-letter topics). Details: each queue's broker and offsets, permission and order, then the groups that read it.
- **Groups**: consumer groups with their consume type and model, members, topics, lag and trend. Details: each queue's offset, end, lag and the member reading it.
- **Charts**: the last hour of a topic's backlog and lag, or a group's lag, below each table.
- **`p` Peek**: the last messages of each queue, pulled by offset with no group and committing nothing. Details show properties, tags and the body (JSON laid out, text or hex).
- **`c`** goes to a topic's first group; **`T`** opens `mqadmin` (topic list, topic status, consumer progress); **`R`** reads again.
- **Agents**: the topics and groups views, `rocketmq_lag` (lag, trend, the last hour) and `rocketmq_peek` (after you say yes in that run).
- Connections are added in the window (the secret key kept as a UnifyTerm secret) or named in the settings with `password_env`. ACL by access key and secret key.

## From the queues plugin

- The window is the one queues showed for RocketMQ. What changed: no engine field; no TLS field (RocketMQ's client here has no TLS, so queues refused it anyway); no SASL or virtual host field; no `P`; the agents' tools are named `rocketmq_lag` and `rocketmq_peek`.
- Connections are not moved by themselves. Copy the RocketMQ ones from `[[plugins.queues.settings.connections]]` to `[[plugins.rocketmq.settings.connections]]`, and add again those you added in queues' window, with their secret keys. The README says how.
- The plugin carries only RocketMQ's client, not Kafka's or RabbitMQ's.

## Needs

- UnifyTerm 0.30.0 or later; 0.21.0 for the connections view, 0.23.0 for the charts, 0.25.0 for the tree and the numbers, 0.32.0 for counts beside the filters.
- Optional: `mqadmin` for `T`.

## Install

With UnifyTerm 0.30.0 or later: `ut plugin install rocketmq`.

By hand: download the program for your system and check it against `SHA256SUMS.txt`. On macOS and Linux, make it runnable (`chmod +x`); on macOS, remove the quarantine mark first: `xattr -d com.apple.quarantine <the program>`. Then:

```
ut plugin check -- /path/to/unifyterm-rocketmq-0.1.0-<target>
ut plugin add rocketmq -- /path/to/unifyterm-rocketmq-0.1.0-<target>
```

Acceptance record: [`docs/acceptance-batch-1211.md`](https://github.com/newdee/ut-plugins/blob/rocketmq-v0.1.0/docs/acceptance-batch-1211.md).
