# nats: a design for the NATS plugin

## 1. What it solves

A person whose services talk over NATS JetStream asks: which streams are there, how many messages
and bytes each holds, which consumers read them, how far behind each consumer is and whether that
grows, which messages wait for an acknowledgement or were delivered again, and what the last
messages look like.

Core NATS (without JetStream) keeps no message: nothing waits, so there is no backlog to show. The
plugin reads JetStream only, and says so when a server has JetStream off.

## 2. One window with kafka, rabbitmq and rocketmq

Decided at building (2026-12-11), over this page's first draft (a window of its own): nats is the
fourth engine of `ut-queuewin`, the window of the queue plugins ([design-queues.md](design-queues.md)),
as a `Product` of its own with the feature `nats`.

- Why: the batch's rule 1 ([design-batch-1211.md](design-batch-1211.md) §1): two plugins over the
  same kind of thing keep one window design, so they read the same. A stream is a topic, a
  consumer is a group, its pending is a lag. And the window, its tools and its bounds are written
  and tested once.
- What the first draft had that the shared window does not: the filters Stuck, Redelivering and
  Limits, and the columns storage, replicas, bytes, ack pending and waiting. They go to the
  details (below), and a stream near its limits says so in its state. Lagging (over `lag_warn`, or
  rising three reads running) is the filter for a consumer that falls behind.

## 3. Words, and how NATS maps to the window

| NATS | The window | How |
|---|---|---|
| Server | Connection | `nats://host:4222` (several split by commas; `tls://` too) |
| Stream | Topic | Backlog: the largest pending of its consumers; with none, its messages. In/s: its last sequence between two reads. State: `sealed`, `mirror`, `sourced`, or `90% full` (messages or bytes near the limit). |
| Consumer | Group (named `stream/consumer`: its name is unique only in its stream) | Lag: its pending (`num_pending`: messages of its stream not yet delivered to it). Members: a push consumer's bound deliverer, or a pull consumer's waiting requests. No member: Empty (nothing reads it now). State: `pull` or `push`, and `ephemeral` or `paused` when it is. |
| A message by sequence | Peek | The last `peek_count` messages by sequence, oldest first as every engine shows them, deleted ones skipped: no consumer is made, nothing is acknowledged. |

Details of a stream: subjects, storage, retention, replicas and the cluster's leader and replicas
(current or behind), the limits and how full (messages, bytes, age), discard policy, duplicates
window, first and last sequence and time, messages, bytes, consumers. Then the consumers that read
it, each with its pending.

Details of a consumer: where it is (delivered and acknowledged sequences), ack pending, redelivered,
waiting pulls, last active, and its config (filter subjects, deliver and ack policy, ack wait, max
deliver, max ack pending).

## 4. Connections

Fields: name, address, user, password (with no user: the token), TLS (off, on, insecure), creds
(the path of an NGS or decentralized account's `.creds` file; the file holds the secret, the plugin
keeps its path). The setting `connections` names them too, with `password_env`. Adding one checks
its fields; the read says why it fails (no answer, refused, JetStream off).

## 5. Keys and agents

- `p` peeks; `c` goes to a stream's first consumer; `T` the `nats` CLI in a tab (`nats stream ls`,
  `nats stream info <stream>` or `nats consumer info <stream> <consumer>`, with `-s <address>`, the
  user and the creds path, never a password; found on PATH or named by the setting `nats_cli`);
  `R` reads again.
- Agents: the topics and groups views, `nats_lag`, and `nats_peek` (asks the person first in a
  run, as every peek does). Nothing that publishes, purges, deletes, or creates or changes a
  stream or consumer.

## 6. Client

async-nats (NATS's own Rust client) with its JetStream API, on a tokio runtime of the engine's own
(two threads, so the connection's pings go on between reads): account info, stream list and info,
consumer list and info, a message by sequence. Each call 10 s; a read 30 s; 2,000 streams and
2,000 consumers a server (more: cut, said), as the window's other engines.

## 7. How it is built and checked

- Plugin `nats` (`unifyterm-nats`): a `main` naming its `Product`, on `ut-queuewin` with the
  feature `nats` (the engine `queuewin/src/engines/nats.rs`).
- Tests: the engine's mapping from NATS's answers, unit by unit; a real `nats-server -js` named by
  `NATS_TEST_ADDRESS` (skipped when unset), its streams and consumers made by the test's setup,
  with lag made by publishing and not consuming.
- Acceptance: nats-server 2.11 and 2.12 with JetStream in docker, a user and password, a token;
  deleted after.
