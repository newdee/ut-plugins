# Demo: the plugin with made-up workflows

Use this to show or record the plugin without a Temporal server. The plugin runs as usual, but
its `temporal` setting names `fake_temporal` (the pretend temporal CLI of the tests) in place of
the CLI. Nothing is asked of a server.

- [`world.json`](world.json) is one made-up namespace (`default`) of a shop: 10 workflows on the
  task queues `orders`, `payments`, `emails` and `reports`. All names are made up.
- Why a workflow is stuck: `order-10482` runs for 2 hours, waiting on `ChargeCard`, attempt 7 of
  10, last failure "card_declined: insufficient funds" (its details, and `t` for its history as a
  timeline: ValidateOrder and ReserveStock done, ChargeCard retrying, a signal).
- `order-10479` waits on a one-hour timer after its payment (a second timeline); 3 more run.
- Ended: `pay-77` failed (cause "card_expired"), `report-9` timed out, `refund-31` was cancelled,
  `order-10001` and `order-10002` completed (with a result).
- Task queues: `emails` has 2 running workflows and no worker (red); `orders` and `payments` have
  workers polling.
- The times are around 2026-12-09 10:00 UTC (the ended ones on 2026-12-07 and 12-08). The plugin
  lists the last 7 days, and "runs for" counts from the start: on a later day, move the dates in
  `world.json` (2026-12-07, 12-08, 12-09) to the day of the demo and the two days before it.
- Signal, cancel and terminate (after you turn writes on with `W` in Connections and confirm) are
  written to the folder's `writes.jsonl`; terminate also ends the workflow in the copy.

Warning: while the setting names `fake_temporal`, the plugin shows no real workflows. Remove the
setting to go back. Do not press `w` (Web UI) in a recording: the demo has no Web UI.

1. Build the pretend CLI: `cargo build --example fake_temporal -p unifyterm-temporal`.
   It is `target/debug/examples/fake_temporal` (`fake_temporal.exe` on Windows).
2. Copy `temporal/demo/world.json` to a new, empty folder, for example `~/temporal-demo/`.
3. Set the plugin's settings in UnifyTerm's settings:

   ```toml
   [plugins.temporal.settings]
   temporal = ["/path/to/target/debug/examples/fake_temporal", "--fake-dir", "/home/you/temporal-demo"]
   ```

4. Restart the plugin (or UnifyTerm). Workflows first: the running ones, then the ended; the
   filters count them. On `order-10482`: its details say why it is stuck; `t` opens its history.
   The Task queues view reads its queues when first shown (a second or two).
5. To start again, copy `world.json` over the folder's copy and delete `calls.jsonl` and
   `writes.jsonl`.
