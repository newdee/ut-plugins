# unifyterm-rabbitmq

RabbitMQ in [UnifyTerm](https://github.com/newdee/unifyterm). The queues by virtual host with
their backlog (ready and unacknowledged) and rates, their consumers, and the next messages of a
queue when you confirm it. Agents read the backlog.

The plugin reads through RabbitMQ's management API. It never publishes, purges or deletes, for
anyone. Its one change is the peek `P`, which you confirm first (below).

It was the RabbitMQ part of the `queues` plugin, which is now one plugin a product:
[kafka](../kafka/), rabbitmq and [rocketmq](../rocketmq/). The window is the same
(`ut-queuewin`), and this plugin carries only RabbitMQ's HTTP client.

## Needs

- UnifyTerm 0.21.0 or later (the connections view); 0.22.0 lets agents read the views, 0.23.0
  draws the chart below a table, 0.25.0 the tree and the numbers, 0.32.0 the counts beside the
  filters. `ut plugin install` needs 0.13.0.
- The management plugin on, and a user with the `monitoring` tag.
- Nothing else: the HTTP client is in the plugin.

## Install

With UnifyTerm 0.21.0 or later: `ut plugin install rabbitmq`.

By hand: download the program for your system from the
[releases](https://github.com/newdee/ut-plugins/releases) and check it against `SHA256SUMS.txt`,
or build it (`cargo build --release -p unifyterm-rabbitmq`); on macOS and Linux `chmod +x` it,
and on macOS remove the quarantine mark (`xattr -d com.apple.quarantine unifyterm-rabbitmq-*`).
Then:

```
ut plugin check -- /path/to/unifyterm-rabbitmq
ut plugin add rabbitmq -- /path/to/unifyterm-rabbitmq
```

The settings, all optional:

```toml
[plugins.rabbitmq.settings]
refresh_seconds = 10   # how often the connections are read while the window runs (5 to 600)
lag_warn = 1000        # a queue's backlog over this is "lagging" (the filter and the numbers)
peek_count = 20        # P takes the next so many messages and puts them back (1 to 500)
locale = "zh-CN"       # over UnifyTerm's language

# Connections may be written here too (changed here, not in the window). No password in this file:
# password_env names the environment variable that holds it.
[[plugins.rabbitmq.settings.connections]]
name = "shop"
address = "https://rabbit.example:15672"   # the management plugin's address
user = "monitor"
password_env = "SHOP_RABBIT_PASSWORD"
vhost = "shop"         # empty: every virtual host the user sees
tls = "insecure"       # https only: take any certificate (a test server's own); the scheme decides TLS
```

### From the queues plugin

Your RabbitMQ connections are not moved by themselves:

1. Connections in queues' settings: copy each `[[plugins.queues.settings.connections]]` whose
   `engine` is `rabbitmq` to `[[plugins.rabbitmq.settings.connections]]`. The `engine` line may
   stay or go.
2. Connections added in queues' window: add them again in this window. Their passwords were
   UnifyTerm secrets of the queues plugin: type each one again.
3. Remove the queues plugin when nothing is left in it (`ut plugin remove queues`). This also
   takes `[plugins.queues.settings]` out of the settings: copy what you need first.

## What it does

| In UnifyTerm | What the plugin does |
|---|---|
| Connections | Your connections: name, address (`http(s)://host:15672`: the scheme decides TLS), user, password (UnifyTerm keeps it as a secret), TLS (`insecure` takes any certificate), virtual host. The state: when read, or why it fails. |
| Queues | A tree: each connection, each virtual host, its queues. Columns: name, kind, backlog (ready and unacked), in/s and out/s (between two reads), groups, lag, state (running, idle, flow, …). Filters: All, Lagging, No consumers, Internal (`amq.*` and those RabbitMQ marks internal, hidden elsewhere), each with its count. At most 2,000 queues a connection, said when more. |
| Details of a queue | Ready, unacked, consumers, its arguments (TTL, dead-letter exchange, max length), durable, policy; then its consumers as a group, with the lag. |
| Groups | A queue's consumers are its group. Columns: name (`vhost/queue`), state, members, queues, lag (the queue's backlog), trend (rising, falling, flat over the last four reads). Filters: All, Lagging (Empty and Rebalancing, Kafka's and RocketMQ's, stay at 0). |
| Details of a group | Its members: consumer tag and host. |
| Chart | Below each table: the cursor's queue (backlog) or group (lag), one point a read, over the last hour. |
| Numbers | Connections, failing, queues, backlog, groups lagging. |
| `P` Peek | RabbitMQ has no way to read a queue without taking: `P` asks first, then takes the next `peek_count` messages and puts them back at once. RabbitMQ marks them redelivered and may change their order; the note says so. The Messages view: each message's place in what was taken, time, routing key (the Key column), size, headers. Details: the headers and properties, then the payload (JSON laid out, text, or else hex; the first 64 KiB). |
| `c` Readers | From a queue to its group. |
| `T` Page | In your browser: the queue's management page, a virtual host's queue list, or the overview. |
| `R` Read again | Reads every connection now. |
| Agents | `ut mcp` gives agents the topics and groups views as tools, and `rabbitmq_lag` (groups with their lag, trend and the last hour as numbers). Agents get no peek: it would take the messages. |

## Safe by default

- Nothing is published, purged or deleted. `P` is the one action that changes something
  (redelivered marks, maybe the order): the window asks first; agents may not do it.
- Passwords are UnifyTerm's secrets (or `password_env`); the plugin keeps their names only. No
  password is shown, kept in a file, given to agents, or put in an error.
- A run for agents only reads: it refuses actions and changes to the connections.
- Names, headers and payloads come from others. Every name and word from the server is put on one
  line as soon as it is read: control and direction characters (which could move the terminal's
  cursor) become `�`. Names keep their spaces and length, as they also address the server; a
  queue whose name held such characters is listed, but its peek fails. Other words (states,
  consumer tags, headers) are cut at 512 characters. A payload is kept up to 64 KiB; a peek gives
  at most 500 messages.
- Each request has 10 s and a connection's read 30 s.

## Not in this version

- Publishing, purging, deleting, creating queues, exchanges or bindings.
- Reading without the management plugin (AMQP).
