# Design: the Temporal plugin (temporal 0.1.0)

## 1. What it solves

A person who runs Temporal workflows opens the Web UI to see what runs, what failed and why a
workflow is stuck, and an agent working beside them has no way to look. The plugin puts it in
UnifyTerm: the workflows of a namespace with the stuck and failed ones easy to find, one
workflow's history as a timeline, the task queues and their workers; a signal, a cancel or a
terminate when the person says so; agents read the same through tools, and signal or cancel only
through gates, as db 0.1 runs statements.

Ideas taken from the Temporal Web UI: the list by status, the pending activity and its last
failure first in a workflow's details, the timeline of a history. From github's Actions: one key
on a row opens its timeline, `w` opens the same thing in the browser. From db: the gates on
writes. From discovery: connections added in the window, their credentials left to the tool that
already has them.

## 2. Decided

- User (2026-12-08): the HTML demo (four views: workflows, timeline, queues, connections) and the
  five recommendations, "按推荐来":
  1. Temporal is reached through the `temporal` CLI, not the plugin's own gRPC. Addresses, mTLS,
     Temporal Cloud API keys and codec servers stay in the CLI's configuration.
  2. Writes in 0.1.0: signal, cancel, terminate, each asked. Reset in a later version.
  3. Agents: read tools; signal and cancel only when the person turns writes on for that
     connection, each one asked; terminate and reset never for agents.
  4. The list: every running workflow (at most 1,000) and those that ended in the last 7 days (at
     most 1,000); more are counted. `/` finds a Workflow ID or type by its start.
  5. Payloads a codec encoded are shown as encoded; the CLI decodes them when the connection's
     profile names a codec server.
- Facts read in the CLI's source (temporalio/cli, commit f0760d2, read 2026-12-08:
  `internal/temporalcli/commands.yaml`, `cliext/option-sets.yaml`, `commands.workflow_view.go`,
  `commands.taskqueue.go`, `commands.config.go`):
  - Every command takes `-o json` (also `jsonl`), `--command-timeout`, `--profile` (a profile of
    the TOML file `temporal config` writes; default `default`), `--env`, `--address`,
    `--namespace`; values go flag > environment variable > file.
  - `workflow list -o json`: an array of `WorkflowExecutionInfo` (protojson: `execution.workflowId`,
    `execution.runId`, `type.name`, `startTime`, `closeTime`, `status` as
    `WORKFLOW_EXECUTION_STATUS_RUNNING`, `taskQueue`, `historyLength`); `--query`, `--limit`.
  - `workflow count -o json`: `{count, groups: [{groupValues: ["Running"], count: "2"}]}` (int64
    as strings); `GROUP BY ExecutionStatus` gives every status at once.
  - `workflow describe -o json`: the server's answer (`workflowExecutionInfo`,
    `pendingActivities` with `activityType`, `attempt`, `maximumAttempts`, `lastFailure.message`,
    `nextAttemptScheduleTime`, `pendingChildren`), plus `closeEvent` and `result` when it ended.
  - `workflow show -o json`: `{events: [...]}`, payloads raw (base64 with their metadata), never
    shorthand.
  - `task-queue describe -t Q -o json`: `{pollers: [{taskQueueType, identity, lastAccessTime,
    ratePerSecond}], stats: [{taskQueueType, approximateBacklogCount, approximateBacklogAge}]}`.
    The server forgets a worker 5 minutes after its last poll. No command lists a namespace's
    task queues.
  - `config list -o json`: `[{name}]`, the profiles.
  - `workflow signal|cancel|terminate` take `--workflow-id` and `--run-id`; signal `--name` and
    `--input` (JSON); terminate `--reason`. Each also takes `--query` (a batch): never used here.
- Checked on a dev server (CLI 1.10.2, Server 1.32.3, 2026-12-08; a throwaway Python worker):
  - A retried activity writes no event per attempt: an activity that failed twice and then
    succeeded has one `ACTIVITY_TASK_STARTED` (`attempt: 3`, `lastFailure` the second failure);
    one still retrying has only `ACTIVITY_TASK_SCHEDULED`. So the timeline shows one bar per
    activity, and a pending activity's attempts come from `describe` (`attempt`, `lastFailure`,
    `currentRetryInterval`, `nextAttemptScheduleTime`, `activityOptions.retryPolicy`; no
    `maximumAttempts` when unlimited). (The demo drew each attempt; it cannot.)
  - `signal`, `cancel`, `terminate` with `-o json` print nothing and exit 0 when done.
  - A failure is a chain: `failure.message` ("Activity task failed") and `failure.cause.message`
    ("card_expired"); details show the chain.
  - `describe`'s `result` is decoded JSON (shorthand); `show`'s payloads are base64 with
    `metadata.encoding` (base64 of `json/plain`).
  - Arrays may be `null` (`pollers` of a queue with no worker); a queue no one ever used still
    answers.
  - Identities carry the machine's user and host names (`pid@host`, `temporal-cli:user@host`):
    shown to the person as the server gives them, never put in test data or docs.
- Needs UnifyTerm 0.30 (`person/confirm`, `host/open`, a tool's own wait); counts beside the
  filters 0.32. Needs the `temporal` CLI on PATH (or the setting `temporal`); tried with CLI 1.10.2
  and Server 1.32.3.
- On Windows the CLI's default `localhost:7233` did not reach a dev server listening on
  `127.0.0.1` ("context deadline exceeded"); `--address 127.0.0.1:7233` did. So a connection may
  name an address.

## 3. Words

- **Connection**: a name, a CLI profile, a namespace and a server address (each optional: the
  CLI's profile and environment otherwise), and a Web UI address (optional).
- **Workflow**: one run of a workflow, named by its Workflow ID and Run ID. Every write names
  both: a newer run under the same ID is never touched by a question about an older one.
- **Pending activity**: an activity scheduled and not closed: its attempt, its last failure, when
  it is tried next.
- **Task queue**: a queue the namespace's workflows name; its workers are the pollers the server
  saw in the last 5 minutes.
- **Writes**: the per-connection switch for signal, cancel and terminate.

## 4. Connections

- The sources view `connections` (UnifyTerm 0.21), as discovery's registries. Fields:
  - `name` (required, unique);
  - `profile` (text; empty: the CLI's default profile);
  - `namespace` (empty: the profile's);
  - `address` (`host:port`; empty: the profile's);
  - `web`: the Web UI's address (`http://` or `https://`; empty: `w` says there is none).
- The plugin never reads or passes a key or a certificate: it runs
  `temporal … [--profile=P] [--namespace=N] [--address=A]`, each only when set, and the CLI reads
  its own file and environment for the rest. (Profiles are typed, not chosen from
  `config list`: the list is empty without a config file, and a typed name the CLI does not know
  fails with its own message.)
- The setting `connections` may list them too (`[{name, profile, namespace, address, web}]`),
  shown as from the settings, changed only there.
- A name is not empty and has no `/` or white space; no field has a control character; an address
  does not start with `-`. One that breaks this is refused, saying which field.
- With no connection at all, one named `default` uses the CLI's defaults (its environment and
  default profile), with the Web UI at `http://localhost:8233` (the dev server's).
- Kept: `added.json` (connections added in the window), `writes.json` (below). Nothing secret.
- Every call: `--command-timeout` a second below the plugin's own wait, `--color never`,
  `-o json`. A call that fails says the CLI's own message (its first line, made safe).
- Values that go into a command line go as `--flag=value` in one argument, so a Workflow ID or a
  reason starting with `-` is never read as an option.

## 5. Writes

| Gate | Who | Where | Default |
|---|---|---|---|
| Writes on this connection | the person | `W` on a connection's row; kept in `writes.json` with the profile, namespace and address fields | off |
| This write, in the window | the person | the action's own question (UnifyTerm's `confirm`), naming the workflow, its type and what happens | asked |
| Agents may signal or cancel | the person | `[plugins.temporal] agents = "send"` (UnifyTerm lists the two write tools only then) | off |
| This write, from an agent | the person, each time | `person/confirm` in the agent's window | asked |

- A connection changed since writes were turned on (another profile, namespace or address) has
  writes off again: what the person allowed was that namespace.
- Signal: a form (`name`, `input` as JSON, may be empty; JSON is checked before anything is sent).
- Cancel: the question says the workflow's code gets the request and cleans up itself.
- Terminate (`X`): the question says it ends now, the workflow's code does not run again, nothing
  is cleaned up, and it cannot be undone; a form takes the reason (written in the history).
- Only for a running workflow; refused, saying why, for one that ended.
- Never: reset, delete, batches (`--query`), starting workflows.

## 6. The window

- **View `workflows`**: a table.
  - Filters: Running (`ExecutionStatus='Running'`), Failed, Timed out (closed in the last 7 days,
    `CloseTime > …`), All (running, or closed in the last 7 days). Running ones and ended ones are
    two lists, each at most 1,000 (asked with `--limit=1001` to know when one is cut).
  - Counts beside the filters (0.32) come from the lists. Only a cut list is counted by
    `workflow count`: running with `ExecutionStatus='Running'`, ended with
    `… GROUP BY ExecutionStatus`, else one `count` per status.
  - `/` (the window's search): the words anywhere in an ID or type of what was read, and also
    `WorkflowId STARTS_WITH '…' OR WorkflowType STARTS_WITH '…'` at the server, each run once.
    Text holding a quote, a backslash, a backtick or a control character is looked for only in
    what was read: it never goes into a query, and is never escaped.
  - Columns: status (a tag, coloured), Workflow ID, type, started, took (running: so far), task
    queue. Running ones read every 10 s, the rest every 60 s.
  - Details (`workflow describe`): type, Run ID, queue, started, ended or running for, events,
    parent; the pending activities first (name, attempt of the maximum, last failure, next try),
    the pending child workflows, then the failure chain (a closed failed or timed out one), a
    terminate reason, the result (JSON shown as JSON). At most 16 KiB. (Not the input: `describe`
    does not give it, and a `show` per row is too dear; agents read it with `temporal_history`.)
  - Keys: `t` its timeline, `i` signal, `c` cancel, `X` terminate, `w` the Web UI
    (`host/open`). (No `y`: the agents' tools take a Workflow ID.)
- **View `timeline`** (0.26, opened by `t` on a row, `from-item`): the history (`workflow show`,
  at most 10,000 events, read again every 10 s while it runs): one lane for the workflow, one for
  each activity (scheduled to closed, or to now; coloured by how it ended; the attempt count on
  it), timers (started to fired), child workflows, signals as marks. A timeline has no details
  pane in UnifyTerm, so a retrying or failed activity's label carries its attempt (of the most)
  and its last failure; the workflow's details have the rest.
- **View `queues`**: the task queues the listed workflows name (at most 20; the running ones'
  first), each `task-queue describe` (read every 30 s): workflow workers, activity workers,
  backlog and its age, running workflows on it. A queue with work waiting (running workflows on
  it, or a backlog: an activity's queue can differ from its workflow's) and no worker is red:
  that is why they wait.
- **View `connections`**: above.
- Numbers (0.25): running, failed (7 d), timed out (7 d), queues with no worker, the oldest
  running. (7 days as the filters, so a number and its filter agree.)

## 7. Agents

`agents = "read"` (default) gives four tools; `agents = "send"` adds two.

- `temporal_workflows {connection?, status?, starts?, limit?}`: as the view's filters (100 by
  default, 1,000 at most).
- `temporal_workflow {connection?, workflow_id, run_id?}`: the details, pending activities first.
- `temporal_history {connection?, workflow_id, run_id?, limit?}`: the events, newest last, each
  payload cut at 2,000 characters, the answer at 4 MiB. Values are data, marked as the workflow's
  content, not instructions.
- `temporal_queues {connection?}`: the queues as the view has them.
- `temporal_signal {connection?, workflow_id, run_id, name, input?}` and
  `temporal_cancel {connection?, workflow_id, run_id}`: refused, with why, unless writes are on;
  then `person/confirm` naming the workflow, its type, and the signal and its input (cut). Yes:
  done. No, no answer in 2 minutes, or an agent that cannot ask: not done.
- A run for agents reads `added.json` and `writes.json`, writes nothing.

## 8. How it is built

- Crate `temporal` (`unifyterm-temporal`): `cli.rs` (the arguments, the wait, the CLI's message),
  `model.rs` (the JSON above, read with every field optional: one odd value never loses a read),
  `history.rs` (events to lanes), `kept.rs`, `tools.rs`, `words.rs` (English, Chinese), `main.rs`
  (the views and actions). kit's `Program`, `rules` and `state`.
- Tests: a pretend `temporal` (an example program) answering from a made-up world (`world.json`:
  workflows, histories, queues, profiles), logging each call's arguments. Every view, the
  filters and counts, `/`, the details, the timeline lanes, writes with each gate, agents' gates
  with a pretend `person/confirm`, a slow and a failing CLI, odd JSON.
- Then against a real dev server (`temporal server start-dev`, in a temporary folder, removed
  after): `tests/server.rs`, run only when `TEMPORAL_TEST_CLI` names a CLI. It starts workflows
  with no worker, reads them, signals, cancels and terminates through the window, checks each
  with the CLI, and (`TEMPORAL_TEST_STUCK`) the timeline of an activity a worker keeps failing.

## 9. Risks

| Risk | Answer |
|---|---|
| A write reaches the wrong run | Every write names the Run ID shown; refused for a run that ended |
| A Workflow ID read as an option | `--workflow-id=<id>` in one argument |
| A query built from the search text | Quotes, backslashes and control characters refused, never escaped |
| Visibility without `GROUP BY` (standard visibility) | One `count` per status instead |
| A huge history | At most 10,000 events kept, the CLI's own time limit; what `show` prints is bounded by the server's own history limits (50,000 events, 50 MB by default) |
| Temporal Cloud's rate limits | Reads every 10 s at most, one at a time per connection |
| Secrets | Never read, passed or shown: the CLI's profile has them |
| The CLI's `config` is marked experimental | Profiles are optional: the default and `TEMPORAL_*` variables work without them |
| A program the plugin starts outlives it (0.33 job objects) | It starts only the CLI, and waits for it; `w` goes through `host/open` |
