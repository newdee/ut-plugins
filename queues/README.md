# unifyterm-queues

Message queues in [UnifyTerm](https://github.com/newdee/unifyterm) ("消息队列" in Chinese):
Kafka, RabbitMQ and RocketMQ in one window. The topics and queues with their backlog, the
consumer groups and how far behind they are (with a chart of the last hour), and the last
messages of a topic, read without consuming them. Agents read the lag, and peek when you allow
it.

The plugin reads and tells. It never produces, deletes, purges or moves an offset, on any engine,
for anyone.

**0.2.0 is its last release.** It is split into one plugin a product: [kafka](../kafka/),
[rabbitmq](../rabbitmq/) and [rocketmq](../rocketmq/), each with this window for its product and
only its own client. Install those instead; their READMEs say how to move your connections. This
plugin keeps working as before, and its status line says where it went.

## Needs

- UnifyTerm 0.30.0 or later (an agent's peek asks you first, `person/confirm`); 0.21.0 draws the
  connections view, 0.22.0 lets agents read the views, 0.23.0 the chart below a table, 0.25.0 the
  tree and the numbers, 0.32.0 the counts beside the filters. `ut plugin install` needs 0.13.0.
- Nothing else: the Kafka client (librdkafka), the RabbitMQ HTTP client and the RocketMQ client
  are in the plugin. `T` opens `kcat` (Kafka) or `mqadmin` (RocketMQ) when found on PATH or named
  in the settings of those names.
- The account: Kafka, one that may describe the cluster, topics and groups; RabbitMQ, a user with
  the `monitoring` tag (the management plugin on); RocketMQ, with ACL on, an access key that may
  read the topics and groups and pull (a peek pulls as `TOOLS_CONSUMER`).

## Install

With UnifyTerm 0.30.0 or later: `ut plugin install queues`.

By hand: download the program for your system from the
[releases](https://github.com/newdee/ut-plugins/releases) and check it against `SHA256SUMS.txt`,
or build it (`cargo build --release -p unifyterm-queues`; it needs cmake and Perl for librdkafka);
on macOS and Linux `chmod +x` it, and on macOS remove the quarantine mark
(`xattr -d com.apple.quarantine unifyterm-queues-*`). Then:

```
ut plugin check -- /path/to/unifyterm-queues
ut plugin add queues -- /path/to/unifyterm-queues
```

The settings, all optional:

```toml
[plugins.queues.settings]
refresh_seconds = 10   # how often the connections are read while the window runs (5 to 600)
lag_warn = 1000        # a group's lag over this is "lagging" (the filter and the numbers)
peek_count = 20        # p reads the last so many of each partition or queue (1 to 500)
kcat = "/usr/local/bin/kcat"       # else found on PATH; or ["program", "first", "arguments"]
mqadmin = "/opt/rocketmq/bin/mqadmin"
locale = "zh-CN"       # over UnifyTerm's language

# Connections may be written here too (changed here, not in the window). No password in this file:
# password_env names the environment variable that holds it.
[[plugins.queues.settings.connections]]
name = "events"
engine = "kafka"       # kafka, rabbitmq or rocketmq
address = "kafka-1.example:9092,kafka-2.example:9092"
user = "reader"
password_env = "EVENTS_PASSWORD"
mechanism = "SCRAM-SHA-512"   # none, PLAIN, SCRAM-SHA-256, SCRAM-SHA-512
tls = "on"             # off, on, insecure (a test server's own certificate)

[[plugins.queues.settings.connections]]
name = "shop"
engine = "rabbitmq"
address = "https://rabbit.example:15672"   # the management plugin's address
user = "monitor"
password_env = "SHOP_RABBIT_PASSWORD"
vhost = "shop"         # empty: every virtual host the user sees
```

## What it does

| In UnifyTerm | What the plugin does |
|---|---|
| Connections | Your connections: name, engine, address (Kafka `host:9092,host:9092`; RabbitMQ `http(s)://host:15672`; RocketMQ the name servers, `host:9876;host:9876`), user (RocketMQ: the ACL access key), password (UnifyTerm keeps it as a secret; RocketMQ: the secret key), TLS (RocketMQ: off only), SASL mechanism (Kafka), virtual host (RabbitMQ). The state: when read, or why it fails. |
| Topics | A tree: each connection, (RabbitMQ: each virtual host,) its topics or queues. Columns: name, kind, partitions (RocketMQ: queues), backlog, in/s and out/s (between two reads), groups, lag (the largest group's), state (RabbitMQ). Filters: All, Lagging, No consumers, Internal (only the internal ones: `__consumer_offsets`, `amq.*`, RocketMQ's system, retry and dead-letter topics, hidden elsewhere), each with its count. At most 2,000 topics a connection, said when more. |
| Details of a topic | Kafka: each partition's leader, start and end, replicas in sync, the config set on the topic. RabbitMQ: its arguments (TTL, dead-letter exchange, max length), durable, consumers, policy. RocketMQ: each queue's broker and offsets, permission and order. Then the groups that read it, each with its lag. |
| Groups | A tree: connection, group. Columns: name, state (Kafka's: Stable, Empty, Rebalancing, Dead; RocketMQ's: push or pull, clustering or broadcasting, or Empty), members, topics, lag, trend (rising, falling, flat over the last four reads). Filters: All, Lagging, Empty (no members but committed offsets), Rebalancing. RabbitMQ: a queue's consumers are its group. |
| Details of a group | Each partition or queue: its topic, the group's offset, the end, the lag, and the member reading it (client and host). |
| Chart | Below each table: the cursor's topic (backlog, largest lag) or group (lag), one point a read, over the last hour. |
| Numbers | Connections, failing, topics, backlog, groups lagging. |
| `p` Peek | Kafka and RocketMQ: the last `peek_count` messages of each partition or queue (or of the one under the cursor), read with no group and committing nothing, in the Messages view: partition, offset, time, key, size, headers. Details: the headers, then the value (JSON laid out, text, or else hex; the first 64 KiB). |
| `P` Peek, RabbitMQ | RabbitMQ has no way to read a queue without taking: `P` asks first, then takes the next `peek_count` messages and puts them back at once. RabbitMQ marks them redelivered and may change their order; the note says so. `p` on a RabbitMQ queue says to use `P`. |
| `c` Readers | From a topic to the first group that reads it. |
| `T` Tool | Kafka: `kcat -L` for the cluster or the topic, in a tab, with the connection's TLS, SASL mechanism and user (`-X`). No password is passed: kcat cannot ask for one, so put `sasl.password` in kcat's own config file (`~/.config/kcat.conf`). RocketMQ: `mqadmin` (topic list, topic status, consumer progress) in a tab; with ACL, mqadmin's own config holds the keys. RabbitMQ: its management page in your browser. A topic or group whose name starts with `-` is not passed (the tool would read it as an option): the cluster's view opens. |
| `R` Read again | Reads every connection now. |
| Agents | `ut mcp` gives agents the topics and groups views as tools, `queues_lag` (groups with their lag, trend and the last hour as numbers) and `queues_peek` (Kafka and RocketMQ: the last messages; each run asks you first, as messages may hold personal data; RabbitMQ is refused). |

## Safe by default

- Nothing is produced, deleted, purged or committed. Kafka's group offsets are read by
  OffsetFetch from a client that never joins the group; a peek assigns offsets by hand and
  commits nothing (its group id never shows on the cluster). RocketMQ's peek pulls by offset and
  commits nothing. Checked against real servers: a group's offsets are the same after reads and
  peeks.
- RabbitMQ's peek is the one that changes something (redelivered marks, maybe the order): the
  window asks first; agents may not do it.
- Passwords are UnifyTerm's secrets (or `password_env`); the plugin keeps their names only. No
  password is shown, kept in a file, given to agents, or put in an error (RocketMQ's client may
  repeat it: the plugin replaces it with `***`).
- A run for agents only reads: it refuses actions and changes to the connections, and peeks
  only after you said yes in that run.
- Names, headers and values come from others. Every name and word from a server is put on one
  line as soon as it is read: control and direction characters (which could move the terminal's
  cursor) become `�`. Names keep their spaces and length, as they also address the server; a
  queue whose name held such characters is listed, but its peek fails. Other words (states,
  client ids, headers) are cut at 512 characters. A message's value is kept up to 64 KiB; a peek
  gives at most 500 messages.
- Each request has 10 s and a connection's read 30 s.

## Not in this version

- Producing, deleting, purging, moving offsets, creating topics or queues.
- TLS to RocketMQ (the client is built without it).
- Pulsar, ActiveMQ and others. (NATS JetStream has its own plugin, `nats`.)
