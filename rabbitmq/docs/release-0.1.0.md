The RabbitMQ plugin for [UnifyTerm](https://github.com/newdee/unifyterm), 0.1.0: RabbitMQ's queues, their backlog and consumers, and the next messages, through the management API. New: the RabbitMQ part of the `queues` plugin, now a plugin of its own.

## What it does

- **Queues**: each connection's virtual hosts and their queues as a tree, with backlog (ready and unacked), in/s and out/s, consumers and state. Filters: All, Lagging (over `lag_warn`, or rising), No consumers, Internal. Details: ready, unacked, consumers, arguments (TTL, dead-letter exchange, max length), durable and policy.
- **Groups**: a queue's consumers, with their tags and hosts, the queue's backlog as lag, and its trend.
- **Charts**: the last hour of a queue's backlog, or a group's lag, below each table.
- **`P` Peek**: asks first, then takes the next messages and puts them back at once (RabbitMQ marks them redelivered and may change their order). Details show headers, properties and the payload (JSON laid out, text or hex).
- **`c`** goes to a queue's group; **`T`** opens the management page in your browser; **`R`** reads again.
- **Agents**: the topics and groups views and `rabbitmq_lag` (lag, trend, the last hour). Agents get no peek: it would take the messages.
- Connections are added in the window (the password kept as a UnifyTerm secret) or named in the settings with `password_env`.

## From the queues plugin

- The window is the one queues showed for RabbitMQ. What changed: no engine field and no SASL field (they were not RabbitMQ's); no `p`, which only said to press `P`; `P` reads "Peek at the next messages (taken and put back)"; no Partitions column in the queues view and no Partition column in the messages (a queue has none); the agents' tool is named `rabbitmq_lag`, and there is no peek tool (queues refused it for RabbitMQ anyway).
- Connections are not moved by themselves. Copy the RabbitMQ ones from `[[plugins.queues.settings.connections]]` to `[[plugins.rabbitmq.settings.connections]]`, and add again those you added in queues' window, with their passwords. The README says how.
- The plugin carries only RabbitMQ's HTTP client: no C or C++ library is built.

## Needs

- UnifyTerm 0.21.0 or later for the connections view; 0.22.0 for agents, 0.23.0 for the charts, 0.25.0 for the tree and the numbers, 0.32.0 for counts beside the filters.
- The management plugin on, and a user with the `monitoring` tag.

## Install

With UnifyTerm 0.21.0 or later: `ut plugin install rabbitmq`.

By hand: download the program for your system and check it against `SHA256SUMS.txt`. On macOS and Linux, make it runnable (`chmod +x`); on macOS, remove the quarantine mark first: `xattr -d com.apple.quarantine <the program>`. Then:

```
ut plugin check -- /path/to/unifyterm-rabbitmq-0.1.0-<target>
ut plugin add rabbitmq -- /path/to/unifyterm-rabbitmq-0.1.0-<target>
```

Acceptance record: [`docs/acceptance-batch-1211.md`](https://github.com/newdee/ut-plugins/blob/rabbitmq-v0.1.0/docs/acceptance-batch-1211.md).
