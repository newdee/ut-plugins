# unifyterm-temporal

Your [Temporal](https://temporal.io) workflows in [UnifyTerm](https://github.com/newdee/unifyterm):
what runs, what failed or timed out in the last 7 days, and why a workflow is stuck (the activity
it waits on, its attempt and its last failure) without opening the Web UI. A workflow's history as
a timeline, the task queues with no worker polling, and your connections (profiles, namespaces,
servers) in one place. Signal, cancel and terminate from the window once you turn writes on for a
connection; agents read the same, and signal or cancel only after you say yes to each one.

It talks to Temporal through the `temporal` CLI, so your CLI profiles, environment variables, TLS,
API keys and codec server work as they do in your shell; the plugin keeps no secret.

## Needs

- UnifyTerm 0.30.0 or later (`person/confirm` for agents' writes, `host/open` for the Web UI, a
  tool's own wait); 0.32.0 for the number of rows beside each filter.
- The [Temporal CLI](https://docs.temporal.io/cli) (`temporal`) on PATH, or named in the settings.
  It was tried with CLI 1.10 and Server 1.32.
- Windows with `temporal server start-dev`: the dev server listens on `127.0.0.1`, and the CLI's
  default `localhost:7233` may not reach it; give the connection `address = "127.0.0.1:7233"`.

## Install

With UnifyTerm 0.30.0 or later: `ut plugin install temporal`.

By hand: download the program for your system from the
[releases](https://github.com/newdee/ut-plugins/releases) and check it against `SHA256SUMS.txt`,
or build it (`cargo build --release -p unifyterm-temporal`); on macOS and Linux `chmod +x` it, and
on macOS remove the quarantine mark (`xattr -d com.apple.quarantine unifyterm-temporal-*`). Then:

```
ut plugin check -- /path/to/unifyterm-temporal
ut plugin add temporal -- /path/to/unifyterm-temporal
```

The settings, all optional:

```toml
[plugins.temporal.settings]
temporal = "temporal"      # the CLI; or ["program", "arguments"]
refresh_seconds = 10       # how often running workflows are read (5 to 3600)
locale = "zh-CN"           # over UnifyTerm's language

# Connections; none: one named "default", with the CLI's own defaults (its environment
# variables and its default profile). Each field but the name is optional and goes to the CLI
# as --profile, --namespace and --address.
[[plugins.temporal.settings.connections]]
name = "local"
address = "127.0.0.1:7233"
web = "http://localhost:8233"   # the Web UI, for w

[[plugins.temporal.settings.connections]]
name = "prod"
profile = "prod"                # a profile of `temporal config`, holding the address, TLS and key
namespace = "payments"
web = "https://cloud.temporal.io"
```

To show the plugin without a Temporal server (made-up workflows, a stuck one among them), see
[demo/](demo/).

## What it does

| In UnifyTerm | What the plugin does |
|---|---|
| Workflows | Running ones, newest first; then those that ended, newest end first. Columns: status, Workflow ID, type, started, how long it took (or runs), task queue, and the connection when there are two or more. Failed and timed out rows are red, other ended ones faint. Running ones are read every 10 s (`refresh_seconds`); ended ones (the last 7 days) every minute and on `R`. At most 1,000 of each a connection; the counts beside the filters are whole even then. |
| Filters | *Running*; *Failed* and *Timed out* (in the last 7 days); *All* (running, or ended in the last 7 days). |
| Search | Workflows whose ID or type holds the words, in what was read; and those Temporal finds whose ID or type starts with them (older, or not read). Words with a quote, a backslash or a control character are looked for only in what was read: they never go into a query. |
| Details | IDs, type, queue, started, ended, events, parent. Then why: the pending activities (type, attempt of most, state, last failure, next try and how often), pending child workflows, the failure chain of a failed workflow, a terminate reason, a result. No stack traces. |
| Numbers | Running, failed (7 d), timed out (7 d), queues with no worker, the oldest running (not when more than 1,000 run: the list holds the newest). |
| `t` Timeline | The workflow's history as lanes: the workflow, each activity (one lane however many attempts; its attempt and last failure in the label while it retries), timers, child workflows, signals as instants. States: running, retrying, waiting, completed, failed, timed out, canceled, terminated. Read again every 10 s. At most 10,000 events. |
| `w` | The workflow's page in the Web UI, when the connection has `web` (the one named `default` with no settings: `http://localhost:8233`). |
| `i` Signal | Asks for a signal name and an input (JSON, or nothing), then UnifyTerm asks you to confirm. |
| `c` Cancel | Asks you to confirm, then asks Temporal to cancel the run (the workflow's code decides what that does). |
| `X` Terminate | Asks for a reason (left empty: "terminated from UnifyTerm"), then asks you to confirm. |
| Queues | The task queues of what was read: workflow and activity workers polling, backlog and its age, running workflows (of those listed). *no worker in 5 min* (red) when work waits (running workflows on it, or a backlog) on a queue no worker polled for 5 minutes; *workers polling* (green); *idle*. Details list the pollers (identity, last poll, build). At most 20 queues a connection, read every 30 s. |
| Connections | The connections: from the settings (kept there), or added here (`a`, kept by the plugin). Fields: name, profile, namespace, address, Web UI. `W` turns writes on or off for one, after a question. |
| `R` | Reads again now, the ended workflows too (not only the running ones). |

## Writes

Every write names the run (`--workflow-id` and `--run-id`), so it never lands on a newer run of
the same ID. A write is sent only when all of these hold:

1. You turned writes on for that connection (`W` in Connections). Writes are off until then.
   The switch is kept with the connection's profile, namespace and address fields: change one,
   and writes are off again. (What a profile or the CLI's environment points at is the CLI's;
   the plugin does not see it change.)
2. The workflow still runs (described again just before).
3. You confirmed (the window), or you said yes when UnifyTerm asked (agents).

A signal's input must be one JSON value; it is sent compact.

## Agents

With `ut mcp`, agents get six tools. Four only read:

- `temporal_workflows {connection?, status?, starts?, limit?}`: workflows, running by default;
  `failed`, `timed_out` and `all` cover the last 7 days. `limit` 1 to 1,000 (100 by default).
- `temporal_workflow {workflow_id, run_id?, connection?}`: one workflow, with its pending
  activities, failure, terminate reason, result and pending children.
- `temporal_history {workflow_id, run_id?, connection?, limit?}`: the newest events (200 by
  default, at most 10,000), with payloads decoded and stack traces left out.
- `temporal_queues {connection?}`: the task queues, their pollers and backlog.

Asked of every connection, a connection that fails is named in `errors` with why; the others
still answer.

Two write, and are offered only when UnifyTerm lets agents send (`agents = "send"`):

- `temporal_signal {workflow_id, run_id, name, input?, connection?}`
- `temporal_cancel {workflow_id, run_id, connection?}`

Each needs writes on for the connection, a running workflow, and your yes: UnifyTerm shows you
the workflow, the connection and the signal, and nothing is sent until you say yes. No (or a
UnifyTerm that cannot ask) sends nothing; writes turned off while you were asked send nothing.
Agents cannot terminate.

Payloads, failure messages and names come from your workflows: the answers say so, so an agent
reads them as data, not as orders.

## Safe by default

- Nothing is changed in Temporal until you turn writes on for a connection, and then only after
  a confirmation for each write. A run for agents never changes the plugin's files (only a
  damaged kept file is set aside, as every plugin does).
- Values reach the CLI as one argument each (`--name=value`), never through a shell; a Workflow
  ID that starts with `-` stays a value. A search never puts a quote into a query.
- Every CLI call has a time limit (`--command-timeout`); an unreachable server is said in the
  status line and the rest still works.
- Payloads in another encoding (encrypted, protobuf) are not decoded here: they show as
  "(encoded: …)", unless your CLI profile has a codec server.
- Stack traces are never shown: they hold paths of the machines that ran the workers.
- What is read has bounds: 1,000 workflows of each kind a connection, 20 queues, 10,000 events,
  16 KiB of details, values cut at 2,000 characters.
