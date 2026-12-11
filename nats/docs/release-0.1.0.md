The NATS plugin for [UnifyTerm](https://github.com/newdee/unifyterm), 0.1.0: NATS JetStream's streams, consumers and how far behind they are, and the last messages, read only. New plugin.

## What it does

- **Streams**: each connection's JetStream streams as a tree, with backlog (the largest pending of their consumers), in/s and out/s, consumers, the largest lag, and a state that says sealed, a mirror, sourced, or how full when near a limit. Filters: All, Lagging (over `lag_warn`, or rising), No consumers, Internal (key-value and object store streams). Details: subjects, storage, retention, replicas and the cluster's peers, each limit and how much of it is used, sequences and times; then the consumers that read it.
- **Consumers**: with their kind (pull or push, ephemeral, paused), who reads them now, their stream, lag (pending) and trend. Details: ack pending, redelivered, waiting pulls, delivered and acknowledged sequences, last active, filter subjects and policies.
- **Charts**: the last hour of a stream's backlog and lag, or a consumer's lag, below each table.
- **`p` Peek**: the last messages of a stream, got by sequence with no consumer, so nothing is acknowledged. Details show headers and the body (JSON laid out, text or hex).
- **`c`** goes to a stream's first consumer; **`T`** opens the `nats` CLI (`stream ls`, `stream info`, `consumer info`), never with the password; **`R`** reads again.
- **Agents**: the streams and consumers views, `nats_lag` (pending, trend, the last hour) and `nats_peek` (after you say yes in that run).
- Connections are added in the window (the password or token kept as a UnifyTerm secret) or named in the settings with `password_env`. User and password, token, or a `.creds` file; TLS on, or insecure for a test server's own certificate.
- The window is the one of the kafka, rabbitmq and rocketmq plugins, in NATS's words; the plugin carries only NATS's own client (async-nats).

## Needs

- UnifyTerm 0.30.0 or later; 0.21.0 for the connections view, 0.23.0 for the charts, 0.25.0 for the tree and the numbers, 0.32.0 for counts beside the filters.
- A NATS server with JetStream (checked with 2.11 and 2.12).
- Optional: the `nats` CLI for `T`.

## Install

With UnifyTerm 0.30.0 or later: `ut plugin install nats`.

By hand: download the program for your system and check it against `SHA256SUMS.txt`. On macOS and Linux, make it runnable (`chmod +x`); on macOS, remove the quarantine mark first: `xattr -d com.apple.quarantine <the program>`. Then:

```
ut plugin check -- /path/to/unifyterm-nats-0.1.0-<target>
ut plugin add nats -- /path/to/unifyterm-nats-0.1.0-<target>
```

Acceptance record: [`docs/acceptance-batch-1211.md`](https://github.com/newdee/ut-plugins/blob/nats-v0.1.0/docs/acceptance-batch-1211.md).