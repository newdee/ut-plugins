# docker 0.1.0, procs 0.1.0 (and rss 0.1.1, ics 0.1.1): acceptance record

Two new plugins on UnifyTerm 0.15's views (tables, logs, tabs), what they added to `kit/`, and a
fix their review found in rss and ics too.

- **docker**: the containers as a table (state, CPU, memory, ports, started; Compose projects as
  filters; details with the environment's names only), a container's log (levels, output and
  errors apart, from where it was), a shell in a tab, restart/stop/start of the marked ones
  (asked first); read-only tools.
- **procs**: the machine's processes as a table, the busiest first, in the side column; details
  with the command line; end and force end of the marked ones (asked first), never UnifyTerm or
  those above it, never a pid given since to another; a read-only tool.
- **kit**: `Program::follow` (a program's lines as they come, its end; a `Stopper` from any
  thread).
- **rss 0.1.1, ics 0.1.1**: a run for agents' tools reads again once a round has passed.

Decided by the person before (the demo page): the environment's names only; no removing in the
first version; all processes, the busiest first; Docker read every 5 s in the table, processes
every 2 s.

Rule: each round is one review plus the full tests. A round that finds a problem does not count.
Acceptance needs three clean rounds in a row, each from a different side. A failure that is not the
code's (the check's own) does not stop the count, with the evidence written down.

Environment: Windows 11 x64, Rust 1.100.1, UnifyTerm's protocol crate at v0.15.0 (docker, procs)
and v0.14.0 (the others). No Docker engine runs here (the docker command 29.9.2 is installed; its
contexts `default` and `kiri` reach none): docker is tested with a pretend docker.

Found before the rounds, by the full tests run together: docker gave a log's lines out of order
now and then (an error line before the line printed before it). Output and errors come on two
pipes, each read on its own thread; docker stamps each line, so each batch (100 ms) is now put back
in the order of its stamps. The test then passed 5 times of 5.

| Round | Side | Found | Counts |
|---|---|---|---|
| 1 | Code: error paths, threads, what a run keeps | 3. (a) docker: the tool `containers` names each container by its short id, and `logs` took only the whole id or the name, so an agent following the list was told "no such container"; a short id (12 characters or more of the id's start) is now taken. (b) docker: the CPU and memory of containers no longer there were kept for ever (a machine that makes containers all day would keep them all); let go at each read. (c) One assumption in four plugins: that a window's run keeps what is read fresh. A run only for agents' tools (`ut mcp`, which may run all day) read once and answered the same for as long as it ran: docker, procs, and the released rss and ics. github and feishu read anew for each call and were not so. Now, where no rounds run, what is older than the plugin's own round is read again (docker 3 s, procs `refresh_seconds`, rss and ics `poll_seconds`; rss and ics use what the window's run wrote while it is that fresh, and a calendar unchanged costs a 304). rss and ics are released, so they go out as 0.1.1. A test for each (a short id read; a container added later seen; a process started later seen; a feed and a calendar changed seen after a round, not fetched again within one). The check's own: the procs test first looked for its busy process among the 50 using the most memory; it uses little memory: now by CPU. Full tests pass: kit 10, docker 4 + 10, feishu 31 + 33, github 12 + 14, ics 10 + 9, procs 3 + 4, rss 6 + 12, xtask 9 | No |
| 2 | Mechanisms alive | 4 gaps in the tests, and one in the check. Of 18 mutations, 12 were caught at first. Not caught: (a) docker: a closed log's `docker logs` left running; the test now adds a line after the close and asserts none is told. (b) docker: the usage of containers gone kept; that is inside, so it is now a function (`keep_usage_of`) with a unit test. (c) procs: the Busy filter taking every process; the test now asserts the idle process is not in it. (d) kit: the end told before a program's last lines; the window is too short to meet by timing, so the wait is a function (`wait_for_readers`) with a unit test (a reader 150 ms slow is waited for; one stuck is waited for no longer than told). The check's own: P3 (UnifyTerm ended) made the plugin end the test's own process (it stands for UnifyTerm), which ended the test abnormally; P4 (a later pid ended), run alone, failed at its assertion, and in the run of all it ended the tests abnormally too (why is not known; inferred, not seen). Either is a failure, but the mutation script looked only for `test result: FAILED`; it now takes any failing exit (but not a build that fails). Run again: the 6 caught (D8 and D10 and P2 by their tests, P3 and P4 by the tests' abnormal end, K1 by the new unit test). Caught at first: an unhealthy row not red, a run for tools keeping for ever (docker, procs, rss, ics), CPU of one core, a short id not taken, a shell in a stopped container, the Errors filter giving both, a batch not in stamped order, the line shown given again, rss fetching at each call. Full tests pass: kit 12, docker 5 + 10, procs 3 + 4, rss 6 + 12, ics 10 + 9, github 12 + 14, feishu 31 + 33, xtask 9 | No |
| 3 | Static consistency | 2 dead in docker: a container's creation time was read (`Container.created`) and the word `created_at` defined, and neither was shown or used; removed (the README's details never named it). The rest held: a script's count of the words used (docker 49 of 49 after, procs 28 of 28); each setting read is in the README (docker `docker`, `refresh_seconds`; procs `refresh_seconds`; `locale` by kit) and each in the README is read; the READMEs' figures are the code's (a read every 3 s, the last 1000 lines, 100 and 500 lines for the tool, 10% and 1 GiB for busy, the status lines' forms) | No |
| 4 | Edge and broken inputs | None in the code. New tests, kept: docker with `docker inspect` answering a web page (said: "printed no JSON", then right again when it is), an action with no container named ("no item"), details of an empty id, an engine with no container (status `0 containers · 0 running`, no rows, a log opened with none named refused: "No container is running"), a log line of 200 000 characters (told whole), 3000 lines at once (every one, in order, at most 1000 a notice); procs with ids empty, not a pid, three parts, a pid no process has (each refused, for details and to end), an action with none named, and every process listed (369 in 6.2 ms). The check's own: the first form of the 3000 lines gave them times that went back (seconds wrapped at 60 while the minute stayed); now a millisecond apart, on one stream (two pipes' order across batches is not kept, see below) | Yes (1) |
| 5 | The same again | None. The full tests three times: the same counts each time, every test passing (docker's byte-for-byte test of rows and details among them): kit 12, docker 5 + 11, procs 3 + 5, rss 6 + 12, ics 10 + 9, github 12 + 14, feishu 31 + 33, xtask 9 | Yes (2) |
| 6 | Other systems | None. CI on 4550066 (Rust 1.100.1): fmt, clippy with `-D warnings`, and the full tests pass on Windows, macOS and Ubuntu at the first try; procs's tests ran there against each system's real processes (SIGTERM and SIGKILL on macOS and Linux, the users' names) | Yes (3) |

Rounds 4, 5 and 6 found nothing, one after another: accepted. UnifyTerm 0.15.0, which docker and procs need, was released before them (2026-12-01).

## Left as they are

- docker was not run against a real engine: none runs where it was built (the docker command 29.9.2
  is installed; its contexts reach no engine). Its reading of `docker inspect`, `docker stats`,
  `docker logs --timestamps` and `docker info` follows their documented forms, held by a pretend
  docker.
- docker: a log's lines come on two pipes (output and errors); each batch of 100 ms is put in the
  order docker stamped, but two lines on either side of a batch's edge may stay out of order.
- docker: a shell runs `sh` (or bash): a container with neither (Windows containers) opens no shell.
- procs: ending a process does not end the processes it started.
- CPU and memory over time wait for UnifyTerm 0.16's chart view.

## docker 0.1.1

The first run against a real engine (Kiri 0.2.1, Docker API 27.5.1, through the `kiri` docker
context, read only) passed, and then the command running it never returned: the plugin had ended,
and the `docker stats` it keeps running had not. With a container running, `docker stats` writes
each second, meets the closed pipe and ends; with none running (here: two stopped) it writes
nothing and stays, one more each time the plugin is started. The cause: the protocol's loop ended
the process (`process::exit`), and a process's end does not end its children. Now `kit`'s plugin
has a `stop` the loop calls before the end (`shutdown`, or standard input closed), and docker's
ends `docker stats` and every log it follows. No other plugin starts a program that runs on
(github and feishu run `gh` and `lark-cli` with a time limit). The pretend docker now writes
nothing when no container runs, as docker does.

| Round | Side | Found | Counts |
|---|---|---|---|
| 1 | Code | None. `stop` ends the `docker stats` kept (the newest, when it was started again) and drains every log followed; the loop calls it on `shutdown` and when standard input closes, not before the hello (nothing to stop). A search: `follow` is called by docker only | Yes (1) |
| 2 | Mechanisms alive | None. Two tests: a log followed while its container runs and `docker stats` with no container running, each ended with the plugin (their processes looked up by the pids the pretend docker writes down). 3 mutations, 3 caught: `stop` leaving `docker stats`, `stop` leaving the logs, the loop not calling `stop`. (Each mutation left pretend dockers running, as the fault does; 21 were ended by hand so the runs could end.) | Yes (2) |
| 3 | Real and other systems | None. The live check against Kiri again: status in 0.82 s, a log opened in 41 ms and told as ended, the tools answered, and the command returned at once (6 s in all), no `docker` process left. The full tests pass: kit 12, docker 5 + 13, procs 3 + 5, rss 6 + 12, ics 10 + 9, github 12 + 14, feishu 31 + 33, xtask 9; fmt and clippy clean. CI on af00696: fmt, clippy and the full tests pass on Windows, macOS and Ubuntu at the first try | Yes (3) |
Rounds 1, 2 and 3 found nothing, one after another: docker 0.1.1 accepted.
