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
