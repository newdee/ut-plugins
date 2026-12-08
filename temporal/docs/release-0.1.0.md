The temporal plugin for [UnifyTerm](https://github.com/newdee/unifyterm), its first release: your Temporal workflows in a table, why one is stuck without opening the Web UI, its history as a timeline, the task queues no worker polls, and signal, cancel and terminate when you say so, for you and for agents.

## New

- **Workflows**: running ones, then those that ended in the last 7 days. Columns: status, Workflow ID, type, started, how long, task queue (and the connection when there are two or more). Failed and timed out rows are red. Running ones are read every 10 s, ended ones every minute and on **`R`**.
- **Filters** with counts: *Running*, *Failed*, *Timed out*, *All*. At most 1,000 of each are listed; the counts stay whole past that.
- **Search**: by Workflow ID or type, in what was read and at the server (by its start).
- **Details**: why a workflow waits: its pending activities with attempt of most, last failure, next try and how often; pending child workflows; a failed workflow's failure chain; a terminate reason; the result.
- **`t` Timeline**: the history as lanes: the workflow, each activity (one lane however many retries, its attempt and last failure in the label), timers, child workflows, signals.
- **Queues**: the task queues of your workflows with workers polling, backlog and age; a queue with work waiting (running workflows, or a backlog) and no worker in 5 minutes is red. Details list the pollers.
- **Connections**: profile, namespace, server address and Web UI for each; from the settings or added in the window. With none: the CLI's own defaults.
- **`i` Signal** (a name and JSON input), **`c` Cancel**, **`X` Terminate** (a reason), each confirmed; **`w`** opens the workflow in the Web UI.
- **Numbers** above the table: running, failed (7 d), timed out (7 d), queues with no worker, the oldest running.
- **Agents**: `ut mcp` gives `temporal_workflows`, `temporal_workflow`, `temporal_history` (payloads decoded) and `temporal_queues`; with `agents = "send"`, `temporal_signal` and `temporal_cancel`.

## Safe by default

- Writes are off for every connection until you turn them on (`W` in Connections); the switch is tied to the connection's profile, namespace and address, so a changed connection has writes off again.
- Every write names the run (Workflow ID and Run ID), is sent only to a workflow that still runs (described again just before), and only after your confirmation. An agent's signal or cancel waits for your yes in UnifyTerm; no, or a UnifyTerm that cannot ask, sends nothing. Agents cannot terminate.
- The plugin keeps no secret: addresses, TLS, API keys and codec servers stay in the CLI's profiles and environment.
- Values go to the CLI as one argument each, never through a shell; a search with a quote never goes into a query.
- Every CLI call has a time limit; an unreachable server is said in the status line.
- Stack traces are never shown; payloads and failure messages reach agents marked as the workflows' data.

## Needs

- UnifyTerm 0.30.0 or later; 0.32.0 for the counts beside the filters.
- The Temporal CLI (`temporal`) on PATH or in the settings; tried with CLI 1.10 and Server 1.32.
- Windows with `temporal server start-dev`: give the connection `address = "127.0.0.1:7233"` (the CLI's default `localhost:7233` may not reach it).

## Install

With UnifyTerm 0.30.0 or later: `ut plugin install temporal`.

By hand: download the program for your system and check it against `SHA256SUMS.txt`. On macOS and Linux, make it runnable (`chmod +x`); on macOS, remove the quarantine mark first: `xattr -d com.apple.quarantine <the program>`. Then:

```
ut plugin check -- /path/to/unifyterm-temporal-0.1.0-<target>
ut plugin add temporal -- /path/to/unifyterm-temporal-0.1.0-<target>
```
