# docker 0.6.0: a timeline of each container's last hour; CPU charts as high as their lines

## Why

The person's order of 2026-12-04 (UnifyTerm 0.26, plan 20.8): after the rules and lines (docker 0.5.0), the containers' timeline of the last hour from `docker events`, its own release, with `max: 1` dropped from docker's two CPU charts (unifyterm #179, decided 2026-12-05). Only for UnifyTerm 0.26 or later (agreed with unifyterm, #167).

## The design, and what it rests on

- **Source:** one `docker events --since 0 --format "{{json .}}"` left running while a window's run runs (started after the first read, ended by `stop`, started again from the newest event taken when it ends). `--since 0`: every event the engine still keeps, then each as it comes, in one stream; no `--until` and no second command.
- **How far back is known (checked, not assumed):** Docker's documents say the engine keeps the last 256 events. On the real Docker 27.5.1 here (context `kiri`), 300 events made by pausing and unpausing a scratch container, then a replay from 0, gave all 312 kept (8 older plus 4 plus 300). So no fixed number is used. Before a container's first event its state is the one that event left (a `die` was running before it), back to the first event the engine gave, of any kind: never further than what the engine still kept.
- **States** (the rule `container_state`, least pressing first, for a project row's summary): created, exited (faint), running (green), paused (blue), unhealthy, failed (red). Words are the table's own state words, plus "failed"/"异常退出".
- **Failed or exited (checked on the real engine):** `docker rm -f` of a running container gave `die` with exit code 137 and no `kill` event before it (Docker 27.5.1). So `kill` events are not used; codes 0, 130, 137, 143 (on purpose: Ctrl-C, SIGKILL, SIGTERM) are exited, any other code or an `oom` before the `die` is failed.
- **A container with no event** (running for days, stopped long ago): drawn from `docker inspect`: running since `StartedAt`; ended in the window, its last run and its end (`FinishedAt`, new in the read); else as it is the whole hour (stopped whatever its code: nothing happened to it in the hour).
- **Missed events** (the events' program restarted, the daemon restarted): the reads every 3 s put a container right when two reads in a row disagree with the events (alive or not, and the exact state when alive), from the read's own time (its last start or end) when that is newer than the last change. Two reads, so an event a moment late is not overruled.
- **Each event once:** events older than the newest taken are passed over; at the newest time, the same (container, action) is passed over (the restart from `--since <newest>` gives it again).
- **Keys:** UnifyTerm takes `l` on a timeline (time cursor). The table's `logs` action keeps `l`; the timeline has its own action `timeline_logs` on `v`. `e r x u R c m` also work on the timeline's rows (same ids as the table's rows).
- **Filters:** All first (an ended container is what a timeline is looked at for), Running, Stopped, each project. "Running" is the table's meaning (`state == running`, a paused one is not).
- **CPU charts:** `max` dropped from `y` of the containers view's chart and the CPU view, for 0.26 only.
- **Older hosts:** `spans/list` answers only for 0.26 (else "no method", as 0.5.0), the timeline view and its actions are only in 0.26's manifest, `docker events` is never run.

Shannon's methods used: simplify (one stream, not a replay plus a live command); inversion (from "what makes a wrong bar" to the two checks: how far the engine's memory goes, and how `rm -f` ends); similar problem (the `docker stats` feed's start/restart/stop pattern reused).

- **New risk looked at:** a second long-running child (must end with the plugin: test `docker_events_ends_with_it`); lock order (state, then timeline, everywhere both are held; the events thread holds the timeline only); a refusal text changed for older hosts (found, see "Before the rounds"); memory (segments kept 500 a container, tracks gone an hour after their end).

## Before the rounds

- Unit tests written with the module (24 in docker, 9 of the timeline). Three of my test expectations were wrong when first run (a helper named every container "web"; a container's first event is the origin, so nothing before it; a test's index into the fake's arguments): the tests' faults, fixed.
- Found by my own review before the rounds: the timeline's "Running" filter counted a paused container as running; the table's does not. Same word, same meaning: fixed (`State::running`), unit test `a_paused_container_is_not_running_as_the_table_s_filters_say`.
- Found by the comparison with the released 0.5.0 program (Windows build from the release, hash as `SHA256SUMS.txt` says): as UnifyTerm 0.15 to 0.25, a `spans/list` (which they never send) was refused in other words (`no timeline` against `no method`). Fixed: answered only for 0.26.
- Mutations 19 (not counted): caught 19. One, T3 (no dedupe at the newest time), was first "caught" only by the plugin test's live step, whose events have no duplicates: the step read the timeline after any `view/changed`, and one told for the earlier events could come first (a race in the test). Fixed: the step reads again on each `view/changed` until the change shows; the unit test now gives two events at one time again (pause, unpause) and counts the segments. T3 run again: caught by the unit test.
- Against the released 0.5.0 program, with a pretend docker, run for tools, the plugin's version field set alike: as UnifyTerm 0.15, 0.16, 0.17, 0.21, 0.22, 0.23, 0.24, 0.25, in English and Chinese: manifest, rows/list, row/get, stats/get, spans/list all byte for byte alike (80 of 80). As 0.26: rows, details, numbers alike; the manifest differs only as meant (structural diff: `timeline` added to the 7 actions' views, the action `timeline_logs` on `v`, the rule `container_state`, the view `timeline`, `y.max` gone from the containers' and the CPU chart).
- `ut plugin check` with UnifyTerm 0.26.0 (3b0afd4): the view `timeline`, its rule `container_state (6 states)`, the action `timeline_logs v`; nothing left out, no clash.
- The real engine (Docker 27.5.1, context `kiri`), a scratch test not kept: a container that ran 3 s and exited 3: created, running 2,996 ms, failed; one paused, unpaused, `docker stop -t 1`: created, running, paused, running, exited. `view/changed` told for the timeline. Both removed after; the engine's containers as before (2).
- The workspace tests on Windows, 3 runs: each 271 passed, 0 failed, 7 ignored.

## Round 1 (found; not counted): static consistency

- **Found, mine: "the engine keeps a few hundred events"** (README, the module's comment): not what was checked. Written as checked: the engine keeps only its latest events; Docker's documents say 256; Docker 27.5.1 kept all of 312.
- **Found, mine:** the README's Logs row said a log opens only by `l` from a row; `v` on the timeline too.
- **Found, mine:** `Event::container`'s comment ("only counted") said nothing clear; now: another kind's event only marks where the events begin.
- **Found, older:** the test file's header named the client v0.25.0 and "UnifyTerm 0.15 and 0.16" (Cargo pins v0.26.0; the tests start it as 0.15 to 0.26). Corrected.
- Read against the code, the rest held: the README's timeline row (states, colors, failed/exited codes, filters, keys, not at the side), "How it reads Docker", the release notes' New/Changed/Not changed, the crate's description, the fake's header.

## Second count

### Round 1 (clean 1): the mechanism

- Mutations T1 to T19 on this code: 19 caught, each by a test failing by name (T3 by the unit test now); the tree clean after each group.
- Against the released 0.5.0 program, as UnifyTerm 0.15, 0.16, 0.17, 0.21, 0.22, 0.23, 0.24, 0.25, in English and Chinese: manifest (1,987 to 2,871 characters), rows/list, row/get, stats/get, spans/list: 80 of 80 alike (the version field aside). As 0.26: rows, details, numbers alike (6 of 6); the manifest and spans/list differ as meant.

### Round 2 (clean 2): reproducibility

- Windows: docker's tests 5 runs: each 24 + 21 passed, 0 failed.
- The Mac (d99f11c, Rust 1.100.1): clippy of the workspace 0; the examples built first; docker's tests 5 runs: 3 passed, 2 failed in `docker_events_ended_is_followed_again_from_its_newest_each_event_once`. **Not the code's fault, by the data:** run alone 6 times, it failed 5 times, each with the first read of the timeline taken in the middle of the engine's first events (old-job with only its `create`, the worker with only its `start`, the api with none), against the full timeline after. The plugin answers what it has taken so far and tells the view again when the events pause (the design); the test's wait ("old-job is listed") was too early. The wait now is for the world's last event (the api's healthy: three segments). Run again on the Mac (0b214d5): clippy 0; docker's tests 5 runs, each 24 + 21 passed; that test alone 10 runs, 10 passed. Windows 5 runs, each 24 + 21 passed.

### Round 3 (clean 3): edges

- The real engine (Docker 27.5.1), a scratch test not kept, as UnifyTerm 0.26 in Chinese: a container with `--restart on-failure:2` that exits 1 after a second: 已创建, then three times 运行中 about 1,001 ms and 异常退出 (103 ms and 203 ms between: the engine's back-off), the last open; one made and never started: 已创建 open; one whose health check always fails, renamed, then `docker kill`: 运行中 1,002 ms, 不健康 5,152 ms, 已停止 (137 by a kill: exited, not failed), its row under the new name. Filters: 运行中 none of them; 已停止 all three. All removed after; the engine's containers as before (2).
- The daemon down when the plugin starts, as UnifyTerm 0.26 (a scratch test, not kept): `spans/list` refused with the reason; no `docker events` started while down (0 calls); back: answered again after 2.2 s (the next read), the timeline whole, `docker events` started once.
- The workspace on Windows: 271 passed, 0 failed, 7 ignored. The private scan of the branch's diff from main: 0 hits.

Accepted: three clean rounds in a row (the mechanism, reproducibility, edges).

## Released

- Tag `docker-v0.6.0` (annotated) on 167e154 after CI on main succeeded (run 47471667492, conclusion success). The release run 47472069399: success.
- The release: 5 assets (4 programs and `SHA256SUMS.txt`), each program's hash as `SHA256SUMS.txt` says (0 mismatches); its notes are `docker/docs/release-0.6.0.md`. The bot's `plugins.json` commit (a7b85c6): docker 0.6.0, its 4 hashes as `SHA256SUMS.txt` says.
- The released Windows program: `ut plugin check` (UnifyTerm 0.26.0) docker 0.6.0, hello 28 ms. The released macOS arm64 program on the Mac: hash as `SHA256SUMS.txt`, answers the initialize as 0.26 (the timeline in its actions' views). The Mac's temporary folder removed, its pane closed.
