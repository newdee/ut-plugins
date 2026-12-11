# queues: a design for the message queues plugin

Split on 2026-12-11 into the plugins kafka, rabbitmq and rocketmq, one a product, on the library `ut-queuewin`. The window below is theirs, each showing only its engine's fields and actions in its engine's words; queues 0.2.0, its last release, keeps all three. The nats plugin is the library's fourth engine ([design-nats.md](design-nats.md)). How and why: [design-batch-1211.md](design-batch-1211.md) §5.

## 1. What it solves

A person who runs services on Kafka, RabbitMQ or RocketMQ asks: which topics and queues are there,
how much is waiting, who consumes it and how far behind they are, is the lag growing, and what do
the last messages look like. The plugin answers for all three engines in one window, read only,
like db does for databases.

## 2. Words

- A **connection**: one cluster (Kafka bootstrap servers; a RabbitMQ management address; a
  RocketMQ name server), with its account.
- A **topic** (Kafka, RocketMQ) or a **queue** (RabbitMQ): where messages wait. Both are rows of
  the same tree; the kind column tells which.
- A **group**: Kafka's and RocketMQ's consumer group; RabbitMQ's consumers of a queue.
- **Backlog**: messages not yet consumed. Kafka: the sum over partitions of end offset minus the
  slowest group's offset (or minus the start offset when no group reads it); RabbitMQ: ready plus
  unacked; RocketMQ: the sum of each queue's max offset minus the group's offset.
- **Lag**: a group's backlog on a topic.

## 3. Connections (sources view `connections`)

Fields: `name`, `engine` (kafka, rabbitmq, rocketmq), `address` (Kafka `host:9092,host:9092`;
RabbitMQ `http(s)://host:15672`; RocketMQ `host:9876`), `user` (RocketMQ: the ACL access key), `password` (secret; RocketMQ: the secret
key), `tls` (off, on, insecure: a test server's own certificate; RocketMQ: off only), `mechanism` (Kafka SASL: none, PLAIN, SCRAM-SHA-256, SCRAM-SHA-512), `vhost`
(RabbitMQ; empty is all the user sees). The setting `connections` may name them too, with
`password_env` for the password; `connections.json` keeps those added here (a secret's name,
never a password).

## 4. The window

- **View `topics`**: a tree table with details and a chart below (UnifyTerm 0.23).
  - Rows: connection → (RabbitMQ: vhost →) topic or queue. Internal ones (`__consumer_offsets`,
    `amq.*`, RocketMQ's system topics) are hidden unless the filter Internal is on.
  - Columns: name (grows), kind, partitions (Kafka, RocketMQ queues), backlog, in/s and out/s (from
    two reads), groups, lag (the largest group's), state (RabbitMQ: running, idle, flow).
  - Filters: All, Lagging (a group's lag over `lag_warn`, default 1,000, or growing three reads
    running), No consumers, Internal. Counts.
  - Details: Kafka: each partition's leader, start and end offsets, replicas in sync; the topic's
    config that differs from the default. RabbitMQ: arguments (TTL, DLX, max length), durable,
    consumers, the policy. RocketMQ: each queue's broker and offsets. Then the groups that read it,
    each with its lag.
  - Chart: the cursor's topic, backlog and the largest lag over the last hour (one point a read).
  - Keys: `p` peek (below); `P` peek on RabbitMQ (`confirm` first: a GET takes and puts back);
    `c` to the first group that reads it (`g` is UnifyTerm's first row); `R`; `T` the engine's own
    tool (Kafka `kcat -L -b … [-X protocol, mechanism, user; never the password] [-t topic]` in a tab, RocketMQ `mqadmin topicList`/`topicStatus`/
    `consumerProgress` in a tab, RabbitMQ's management page in the browser; `kcat` and `mqadmin`
    found on PATH or named by the settings of those names).
- **View `groups`**: a tree table: connection → group.
  - Columns: name, state (Stable, Empty, Rebalancing, Dead), members, topics, lag, trend (rising,
    falling, flat over the last reads).
  - Filters: All, Lagging, Empty (no members but committed offsets), Rebalancing. Counts.
  - Details: each partition (or queue): its topic, the group's offset, the end, the lag, and the
    member (client id, host) reading it.
  - Chart: the cursor's group's lag over the last hour.
- **View `messages`**: the last messages of what `p` was pressed on.
  - Kafka: the last `peek_count` (default 20, at most 500) of each partition, or of one partition
    when the cursor was on it; read with no group (nothing committed, no consumer shown to others).
    RocketMQ: the same, by queue offset. RabbitMQ: `GET` with `ackmode=ack_requeue_true` gives
    the next messages to be delivered (the oldest, not the last); they go back to the queue, but
    RabbitMQ marks them redelivered and may change their order. So `p` on a RabbitMQ queue reads
    nothing and says to press `P`, whose `confirm` says this (UnifyTerm asks only a tool's
    `person/confirm`, so the window asks through the action).
  - Columns: partition/queue, offset, time, key, size, headers (count).
  - Details: headers, then the value: JSON laid out (`json`), text as it is, other bytes as hex
    (the first 64 KiB; a value cut inside a character stays text).
  - Filter (`/`): text in the key or the value.
- Reads every `refresh_seconds` (default 10, 5 to 600) while the window's run lives; at once on `R`
  and after a connection is added or changed. `lag_warn` (default 1,000) and `peek_count` (default
  20, 1 to 500) are settings too.
- Status line: topics, groups lagging, connections failed.

## 5. Agents

- Made read tools over `topics` and `groups` (a run for agents reads the connections itself when
  its last read is older than `refresh_seconds`), plus `queues_lag {connection?, group?}`: groups with
  their lag and trend, the last hour as numbers (at most 12, spread evenly), from `lag.json` that the
  window's run writes after each read; older than five reads, it reads now (no trend, no hour).
- `queues_peek {connection, topic, partition?, count?}`: Kafka and RocketMQ only (reading changes
  nothing there); asks the person first in a run (messages may hold personal data). RabbitMQ is
  refused for agents (peeking changes the queue).
- Nothing that produces, deletes, purges or moves offsets: not in this version, for anyone.

## 6. Clients

- Kafka: rdkafka (librdkafka, built from its source with cmake, statically; SSL and SASL through
  its vendored OpenSSL). Metadata, watermarks, group list and description, committed offsets per
  group by OffsetFetch from a consumer with that group's id that never subscribes (so it never
  joins; rdkafka 0.38 has no admin call for it), each member's partitions from its assignment
  bytes, and a peek consumer that assigns explicit offsets and commits nothing (librdkafka needs a
  `group.id` for `assign`: `unifyterm-queues-peek`, which never shows on the cluster). Building
  needs cmake and Perl (Windows: Strawberry Perl; `CMAKE` may name Visual Studio's cmake).
- RabbitMQ: the management plugin's HTTP API (`/api/whoami` to check the address and account,
  `/api/queues` paged by 500 with only the columns used, `/api/consumers`,
  `/api/queues/{vhost}/{name}/get`), through ureq as the other plugins. The user needs the
  `monitoring` tag.
- RocketMQ: rocketmq-rust's admin client (`rocketmq-client-rust` 1.1, on a tokio runtime of its
  own): topics from each master broker's topic config; each queue's offsets by min/max offset,
  32 at a time (its topic-stats call fails on a Java 5.3.2 broker: the answer has no
  `topicPutTps`); groups from the subscription groups, offsets from consume stats, members and
  state from the consumer connection; a peek pulls by offset as `TOOLS_CONSUMER`, committing
  nothing. Which client holds a queue is asked of each client, but rocketmq-rust cannot read a
  Java client's answer yet (`cachedMsgSizeInMiB`), so the member stays empty with Java clients.
  TLS is refused with a clear reason (the client is built without it). The ACL access key and
  secret are the user and password.

## 7. Bounds

Each request 10 s; a read 30 s; 2,000 topics and 2,000 groups a connection (more: cut, said);
messages 64 KiB each kept and shown, 500 a peek; the chart keeps an hour in memory.

What a server says is cleaned where it comes in, once, for every engine (`engines::plain_read`,
`plain_messages`): names on one line, control and direction characters `�` (the row id's
separator `\u{1f}` among them), spaces and length kept as they address the server; other words
(states, client ids, headers, config values) also cut at 512 characters.

## 8. How it is built and checked

- Library `ut-queuewin` (was the crate `queues`), one file an engine behind one trait (as db's engines), each engine behind a cargo feature of its name; the plugins `kafka`, `rabbitmq`, `rocketmq` and `queues` are a `main` each.
- Tests: RabbitMQ's API faked in the tests; Kafka and RocketMQ through servers in tests named by
  `QUEUES_TEST_KAFKA`, `QUEUES_TEST_RABBITMQ`, `QUEUES_TEST_ROCKETMQ` (skipped when unset).
- Acceptance: Kafka 3.x (KRaft), RabbitMQ 4 with management, RocketMQ 5, each in docker (the
  binaries run in WSL if docker's ports do not reach this machine), deleted after.
