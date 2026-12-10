The message queues plugin for [UnifyTerm](https://github.com/newdee/unifyterm) ("消息队列"), 0.1.2: Kafka, RabbitMQ and RocketMQ in one window, read only. New.

0.1.2 is the first published version. 0.1.0 and 0.1.1 were tagged, but the release workflow could not build their programs (on Windows, Git Bash's perl could not build OpenSSL; for Linux, librdkafka's build found no C++ compiler for musl), so neither was published. The plugin is the same.

## What it does

- **Topics**: each connection's topics or queues as a tree, with backlog, in/s and out/s, groups and the largest lag. Filters: All, Lagging (over `lag_warn`, or rising), No consumers, Internal. Details: partitions or queues with their offsets (Kafka: leaders and replicas in sync, the topic's own config; RabbitMQ: arguments and policy), then the groups that read it.
- **Groups**: consumer groups (RabbitMQ: a queue's consumers) with state, members, topics, lag and trend. Details: each partition's offset, end, lag and the member reading it.
- **Charts**: the last hour of a topic's backlog and lag, or a group's lag, below each table.
- **`p` Peek** (Kafka, RocketMQ): the last messages of each partition or queue, read with no group and committing nothing. Details show headers and the value (JSON laid out, text or hex).
- **`P` Peek on RabbitMQ**: asks first, because RabbitMQ can only take messages and put them back (they are marked redelivered).
- **`c`** goes to a topic's first group; **`T`** opens `kcat`, `mqadmin` or RabbitMQ's management page; **`R`** reads again.
- **Agents**: the topics and groups views, `queues_lag` (lag, trend, the last hour) and `queues_peek` (Kafka and RocketMQ, after you say yes in that run; RabbitMQ refused).
- Connections are added in the window (the password kept as a UnifyTerm secret) or named in the settings with `password_env`.

## Engines

- Kafka through librdkafka (in the plugin): SASL PLAIN and SCRAM, TLS. A group's offsets are read without joining it.
- RabbitMQ through its management HTTP API (a user with the `monitoring` tag).
- RocketMQ through rocketmq-rust's admin client, ACL by access key and secret. Not yet: TLS. With Java consumers, which member holds a queue is not shown (the client library cannot read their answer yet).
- Checked against Kafka 3.9.1 (KRaft, SASL PLAIN), RabbitMQ 4.4 and RocketMQ 5.3.2.

## Needs

- UnifyTerm 0.30.0 or later; 0.21.0 for the connections view, 0.23.0 for the charts, 0.25.0 for the tree and the numbers, 0.32.0 for counts beside the filters.
- Optional: `kcat` and `mqadmin` for `T`.

## Install

With UnifyTerm 0.30.0 or later: `ut plugin install queues`.

By hand: download the program for your system and check it against `SHA256SUMS.txt`. On macOS and Linux, make it runnable (`chmod +x`); on macOS, remove the quarantine mark first: `xattr -d com.apple.quarantine <the program>`. Then:

```
ut plugin check -- /path/to/unifyterm-queues-0.1.2-<target>
ut plugin add queues -- /path/to/unifyterm-queues-0.1.2-<target>
```

Acceptance record: [`docs/acceptance-batch-1210.md`](https://github.com/newdee/ut-plugins/blob/queues-v0.1.2/docs/acceptance-batch-1210.md).
