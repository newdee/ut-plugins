# docker 0.2.0, procs 0.2.0: acceptance record

Charts on UnifyTerm 0.16's chart view, what they added to `kit/`, and a key the process table never
reached.

- **docker**: CPU (a line a running container, of the whole engine; in the side column) and memory
  (stacked, a layer a container) over 15 minutes, 1 hour or 6 hours; a mark where a container was
  seen to start, restart or stop; `c` and `m` on a row open that container's chart. A point every
  2 s at most from the `docker stats` already running.
- **procs**: the machine's CPU (in the side column) and memory used; `c` and `m` on a row open that
  process's chart beside the machine's. A point at each sample. The machine's kept 6 hours, each
  process's 15 minutes. End and force end move from `k`/`K` to `x`/`X` (see below).
- **kit**: `series` (a series' points over a span, what each chart was told, a steady color);
  `rpc::Hello::host_at_least`; `rpc::keys_taken` (an action's key UnifyTerm takes first).
- UnifyTerm 0.15 is offered no chart and no chart key; its table and logs are as before.

Decided by the person before (the demo page, "按推荐来吧"): the Docker CPU chart and the procs CPU
chart in the side column, not the memory charts; the Docker memory chart stacked; marks for start,
restart and stop; history from the plugin's start, at most 6 hours, in memory only; each process's
last 15 minutes, the machine's 6 hours.

Rule: each round is one review plus the full tests. A round that finds a problem does not count.
Acceptance needs three clean rounds in a row, each from a different side. A failure that is not the
code's (the check's own) does not stop the count, with the evidence written down.

Environment: Windows 11 x64, Rust 1.100.1, UnifyTerm's protocol crate at v0.16.0 (docker, procs)
and as before for the others (v0.14.0).

## Found before the rounds

While writing, the tests and a read of UnifyTerm 0.16's own code found these; each is fixed.

1. **procs: `k` (end) never reached the plugin.** UnifyTerm's table takes `j k g G s S Space` before
   a plugin's keys (`plugin_view.rs`, `key_taken`); its list of keys says "not in Processes:
   UnifyTerm's key there", nothing else does. procs 0.1.0 has had this since its release. Common or
   one case: a search of every plugin's action keys against UnifyTerm 0.16's rules (taken
   everywhere: `q / ? f F h 1-4`; in a table, a log, a chart: their own) found only this one. The
   cause is structural: nothing checks a key against UnifyTerm's. Now: end is `x`, force end `X`
   (Docker's stop is `x`), both only on the processes table (they had no `views`, so they would
   have stood on the charts too); `kit::rpc::keys_taken` holds UnifyTerm 0.16's rules, and the
   tests of all six plugins assert it finds none in their manifest. Root fix left to UnifyTerm: its
   manifest check could say so (then every plugin's "nothing left out" test would catch it).
2. **Each point told once.** UnifyTerm adds what `chart/points` tells to what it has: a point told
   twice is drawn twice. A chart's first read gives every point; the points told after it began
   from the plugin's start. Now `kit::series::Told` keeps what each chart has.
3. **Told by series, not by chart.** The first `Told` kept one time a chart: `docker stats` gives
   several containers' points in the same millisecond, and the first told stood for the others,
   which were never told (the 0.16 test saw only one container's points). Now one time a series.
4. **Only series a chart has read are told, and a new one makes the chart read again.** UnifyTerm
   drops points of a series its chart does not have, and adds no series by itself. A container
   started after a chart was read never showed. Now `Told` tells only a chart's series, and docker
   says the charts changed when a container's first point comes (UnifyTerm reads a chart again on
   `view/changed`).
5. **docker marks.** A container made and started (`docker compose up`) and one removed while
   running were not marked; and "the first read marks nothing" was told by an empty list before,
   so an engine with no container at the start never marked its first. Now both are marked, and
   the first read is a flag.
6. **docker names.** A series' name came from the containers read at each chart read: a container
   gone showed its short id; one `docker stats` saw before the next read (every 3 s) kept its short
   id until the chart was read again. Now the charts keep each name from the reads and say the
   charts changed when one is new.
7. Dead: `kit::series::range_millis`, written for nothing that reads it; removed.

The check's own: the first 0.16 docker test restarted a container "30 s ago", but the world's start
time (06:00 UTC) was later than the time of the run (05:10 UTC), so no restart was later than it;
the test's container now starts 10 minutes before the run.

| Round | Side | Found | Counts |
|---|---|---|---|
| 1 | Code: threads, locks, error paths, what is kept | 1. docker's marks were let go only after 6 hours: a container restarting again and again leaves one each read (every 3 s), 7200 in 6 hours each, and every chart read gives them all. Now at most the newest 1000 (`MARKS_MOST`), with a unit test. The rest held: locks taken state then charts, never the other way (docker `read_now` holds state and takes charts; the `docker stats` thread lets state go first; `series/list` and the rounds take charts alone; procs takes charts alone); each point recorded and told under one lock, so a read never comes between; `chart/points` never sent with no series (UnifyTerm's own test reads `series[0]`); points bounded (docker 10 800 a container, procs 450 a process, the machine 10 800); a series no longer given let go from `Told`; a chart asked for that is not one refused. Full tests pass: kit 17, docker 10 + 14, procs 5 + 6, feishu 31 + 33, github 12 + 14, ics 10 + 9, rss 6 + 12, xtask 9 | No |
| 2 | Mechanisms alive | 2 gaps in the tests, and 2 of the tests' own. Of 17 mutations, 15 were caught at first. Not caught: (a) docker: the names given at each read (`name` in `read_now`): the test's read always came before `docker stats` saw the new container, so the name came the other way; the pretend docker now lists a container marked `Unlisted` in `stats` only, and the test asserts its series first by its id, then by its name after the list. (b) procs: end and force end on every view, charts too; the test now asserts each action's views. Run again: both caught. Caught at first: charts never offered, no 2 s between points, points never told (docker, procs), no change said for a new series, a running container removed unmarked, marks without bound, an empty first read as the sentinel, the item filter ignored, a point told twice, a read again resetting what a chart has, end on `k` again (by `keys_taken`), an opened process not followed, processes kept for ever, an opened process not read. The tests' own, found by running the docker tests 15 times (3 failed) and procs's 10 times (1 failed): (c) a point told before a read's answer is kept by UnifyTerm's client and given after it, and the chart tests took it for one told after; they now drop what came before the answer (docker then 20 of 20, procs 10 of 10). (d) procs 0.1.0's test of a run for tools looked for the later process in the first answer by a substring (pid 1234 is in 41234) and in the second by the line's start; both by the line's start now. Full tests pass: kit 17, docker 10 + 14, procs 5 + 6, feishu 31 + 33, github 12 + 14, ics 10 + 9, rss 6 + 12, xtask 9 | No |
| 3 | Static consistency | 1. procs's README and `charts.rs` said every process kept 6 hours "would take tens of megabytes"; it is 32 bytes a sample a process (two series of [time, value]), 10 800 samples in 6 hours at 2 s: about 140 MB for 400 processes, and about 6 MB for 15 minutes. Both now give the figures. The rest held: the words used, docker 54 of 54 and procs 32 of 32; every public item of `kit` used; the READMEs' and the release notes' figures are the code's (a point every 2 s at most, 6 hours, 15 minutes, ranges 15m 1h 6h, the marks' colors, the side column for the CPU charts only, `x`/`X`, `c`/`m`); no word left of `k` ending a process or of charts "planned for 0.16" | No |
| 4 | Edge and broken inputs | 2. (a) docker: Rust reads `"NaN"` and `"inf"` as numbers, so a `docker stats` CPU of `NaN%` made a series whose CPU point was refused and whose memory point was kept; let go each round for having no CPU point and made again by the next line, it would have said the charts changed every 3 s (and the table's cell was `null`). The one float read from docker's text: `bytes` reads only digits and dots first. Now a CPU that is no finite number is no reading (`usage_line`), with a test of `NaN%`, `inf%`, `-inf%`, `--`. (b) procs: a process's life was read from its CPU series, so a process whose CPU was no number was let go in the sample that took it, its memory point with it, and its points were not told; now each series keeps the last sample it was in (`seen`). New tests, kept: a chart read before any point, a first point (`read again`, not told), `from` after `to`, an empty item, an item shorter than an id, a point back in time, everything let go at the end of time; procs: a read before any sample, a CPU that is no number (machine and process), an item no process has, a sample with no process. Full tests pass: kit 17, docker 11 + 14, procs 6 + 6, and the others as before | No |
| 5 | Logic and invariants | None. Each point is recorded in one place a plugin (docker's `docker stats` thread, procs's rounds), and told under the same lock (`record` then `take_pending`), so a read never comes between; `Told::read` only in `series/list`, so nothing is told a chart before its read and only the series it read; `chart/points` never with no series; `charted` (UnifyTerm 0.16 or later) gates each way in, in both plugins: the manifest's views and keys, the recording, the actions, `series/list`; the locks taken state then charts, never the other way (docker's state let go before the round's `forget_old` and before the record). Kept as tests: a run for UnifyTerm 0.15 refuses `series/list` (docker, procs). The check's own: clippy's limit of 100 lines on the test that test lengthened; allowed, as on the other long tests | Yes (1) |
| 6 | The same again | None. The full tests three times: the same counts each time, no failure (kit 17, docker 12 + 14, procs 6 + 6, feishu 31 + 33, github 12 + 14, ics 10 + 9, rss 6 + 12, xtask 9). New test, kept: docker's two charts read and their next points told, built 6 times from the same 20 containers, byte for byte the same (the series by name, the told by id) | Yes (2) |
| 7 | A real engine and other systems | None. Against Kiri 0.2.1 (Docker API 27.5.1, the `kiri` context, read only) as UnifyTerm 0.16: status in 0.73 s, both charts answered (0 series: no container runs there, and none was started on that engine), details and a log as before, the command back in 7 s, `docker` processes 1 before and 1 after. CI on ddf5ae4 (Rust 1.100.1): fmt, clippy with `-D warnings` and the full tests pass on Windows (194 s), macOS (176 s) and Ubuntu (104 s) at the first try; procs's chart test against each system's real processes | Yes (3) |

Rounds 5, 6 and 7 found nothing, one after another: accepted.

## Left as they are

- docker's charts were not seen with a running container on a real engine: the one here runs none. The points come from `docker stats`, read as in 0.1.x, held by a pretend docker.
- docker: a chart read again (not the first time) while points are told may be told a point it read; each point is recorded and told under one lock, so none here, but UnifyTerm's own drawing tolerates it.
- docker: a 6-hour read of many containers is large (about 30 bytes a point, 10 800 points a container); within the protocol's limit of 100 000 points a series.
- procs: a process's chart follows at most the 8 processes opened last; an older one opened again is read again.
- The keys UnifyTerm takes are copied into `kit::rpc::keys_taken` from UnifyTerm 0.16; UnifyTerm's manifest check could say so itself.

## docker 0.2.1

UnifyTerm 0.17.0 added a view's `opened`: `"from-item"` views are opened only from a row (an action's `open`), not listed, with no keys and not at the side (the unifyterm pane's message, 2026-12-01). docker's Logs view is one container's: it is now `from-item`. Its fallback (a log opened with no container is the newest started running one) stays: UnifyTerm 0.15 and 0.16 do not know the field, list the view, and open it with no container; the pane suggested removing the fallback, which would break those. Common or one: of the 13 views of the six plugins, only this one means one item; docker's and procs's charts are overviews that also show one item. UnifyTerm's own keys were compared too: `host_takes` and `key_taken` are the same in 0.16.0 and 0.17.0, so `kit::rpc::keys_taken` holds.

| Round | Side | Found | Counts |
|---|---|---|---|
| 1 | Code and documents | None. The change is the field, its comments and the README's Logs row; the log's title (the container's name) is what 0.17 shows as "Logs · <name>"; the test of a log opened with no container stays, for 0.15 and 0.16. Full tests pass: kit 17, docker 12 + 14, procs 6 + 6, feishu 31 + 33, github 12 + 14, ics 10 + 9, rss 6 + 12, xtask 9 | Yes (1) |
| 2 | Mechanisms alive | None. 2 mutations, 2 caught: the field left out (the test asserts Logs is `from-item` and not listed), and a way 0.17 does not know (its manifest check says so, and every test asserts it says nothing) | Yes (2) |
| 3 | Other systems | None. CI on 60a152e (Rust 1.100.1): fmt, clippy with `-D warnings` and the full tests pass on Windows (195 s), macOS (150 s) and Ubuntu (102 s) at the first try | Yes (3) |

Rounds 1, 2 and 3 found nothing, one after another: docker 0.2.1 accepted. The unifyterm pane agreed the fallback stays (its message #48).
