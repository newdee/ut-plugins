# unifyterm-procs

The machine's processes in [UnifyTerm](https://github.com/newdee/unifyterm): a table of them (CPU,
memory, user, when they started), the busiest first, each one's details beside it, and ending the
processes you mark, after you confirm. The table can stand in the side column, where the busiest
show while you work. With UnifyTerm 0.16, the machine's CPU, memory, network and disks over time are
charts too, and a process's CPU and memory beside the machine's. Two tables more list the TCP
connections and the ports listened on, each with the process holding it. With UnifyTerm 0.25, the
processes are a tree too (each under the process that started it), under a line of the machine's
numbers. With UnifyTerm 0.26, CPU and memory take colors by their value, and each process has its
last minute of CPU beside it as a small line.

It needs nothing else: it reads Windows, macOS and Linux itself (the Rust library sysinfo).

## Needs

- UnifyTerm 0.15.0 or later (tables); 0.16.0 or later for the charts; 0.23.0 for the chart below the table; 0.25.0 for the tree and the numbers over it; 0.26.0 for the colors and the lines. `ut plugin install` needs
  0.13.0.

## Install

With UnifyTerm 0.15.0 or later: `ut plugin install procs`.

By hand: download the program for your system from the
[releases](https://github.com/newdee/ut-plugins/releases) and check it against `SHA256SUMS.txt`,
or build it (`cargo build --release -p unifyterm-procs`); on macOS and Linux `chmod +x` it, and on
macOS remove the quarantine mark. Then:

```
ut plugin check -- /path/to/unifyterm-procs
ut plugin add procs -- /path/to/unifyterm-procs
```

The settings, all optional:

```toml
[plugins.procs.settings]
refresh_seconds = 2          # how often the processes are sampled (2 to 600, default 2)
locale = "zh-CN"             # over UnifyTerm's language
```

## What it does

| In UnifyTerm | What the plugin does |
|---|---|
| Processes (Ctrl-Alt-P) | A table: name, PID, CPU, memory, user, started, load. Most CPU first, then most memory. Filters: All (first), Mine (your user's), Busy (10% of the machine's CPU or more, or 1 GiB of memory or more). A process at 10% or more is red and tagged "high CPU"; one at 1 GiB or more is tagged "big memory". UnifyTerm sorts (`s`), searches (`/`, also by PID) and marks (`Space`). With UnifyTerm 0.32, the number of processes beside each filter too (with a search, those found, not the ones above them). |
| As a tree (UnifyTerm 0.25) | The table opens flat, the busiest first; `t` shows each process under the process that started it, and back. `o` folds or opens a row, `O` every row. A search (`/`) shows the processes found and the processes above them. A process whose parent has ended (or whose parent's PID was given to a newer process), or whose parent the filter leaves out, is at the top. |
| Over the table (UnifyTerm 0.25) | The machine's numbers: CPU, memory (a share and the bytes used), how many processes, how many TCP connections. |
| Colors and lines (UnifyTerm 0.26) | A process's CPU is red from 10% of the machine, as its row and its "high CPU" tag. A column "Last minute" beside it draws its CPU of the last 60 seconds (a point each sample: 30 or 31 at 2 seconds). Over the table, the machine's CPU is yellow from 60% and red from 85%, its memory share yellow from 80% and red from 90%; CPU, memory and memory used each have a small line of their last 30 readings (UnifyTerm keeps them). The CPU chart draws the 60% and 85% lines; the charts below the processes and the connections draw the process alone, red from 10% as its row, their height by the line (the machine's CPU: over the processes and in the CPU view). Bytes take no color: the same gigabytes mean another thing on another machine. |
| The side column | The first column and the load tag of the busiest processes (the rows only: no chart there). |
| Below the table (UnifyTerm 0.23) | A chart of the machine's CPU and, as a second line, the process at the cursor's share of it; it follows the cursor. With UnifyTerm 0.26, the process alone (the machine's CPU is over the table, with its line). `Tab` goes rows, chart, list of views; `z` lets the part you are in fill the view. The chart's own keys work there (`1`-`9` hide or show a line). |
| Details | Path, parent, status, CPU of one core, read and written, started, its sockets (`3 (2 listening)`), and the command line. |
| `x` End | Asks every process marked (or the one at the cursor) to end, after you confirm: SIGTERM on macOS and Linux. Windows has no such request: there it ends them at once. |
| `X` Force end | Ends them at once (SIGKILL), after you confirm. |
| `c` CPU chart, `m` Memory chart | Opens that process's chart beside the machine's (UnifyTerm 0.16). |
| CPU (chart) | The machine's CPU over 15 minutes, 1 hour or 6 hours; opened from a process, that process's share too. It also stands in the side column. |
| Memory (chart) | The machine's memory used; opened from a process, that process's memory too. |
| Network (chart) | The machine's network, a second: down and up, each interface but loopback added. |
| Disks (chart) | The machine's disks, a second: read and written, each drive once. |
| Connections | A table of the TCP connections: process, PID, local and remote address, state, user. The open ones first (ESTABLISHED green; SYN_SENT, SYN_RCVD and CLOSE_WAIT yellow), the closing ones faint. Filters: All, Established, Mine, Outside (to another machine, not the machine speaking to itself). Search (`/`) by process name, PID, a part of an address, or a port. With UnifyTerm 0.23, the CPU of the process at the cursor below the table, as in Processes. With UnifyTerm 0.32, the number of connections beside each filter too. |
| Listening | A table of the TCP ports listened on and the UDP ports bound: process, PID, protocol, address, port, user, and "open" (yellow) when other machines can reach it (any address but loopback). By port. Filters: All, TCP, UDP, Mine, Open. With UnifyTerm 0.32, the number of sockets beside each filter too. |
| Details of a socket | Protocol, both ends, state, reach, its processes, user, the first process's path. Never its command line. |
| `x`, `X` on a socket | Ends the processes holding the sockets marked (each once), after you confirm, with the same rules as on a process. |
| The status line | `CPU 31% · memory 18.4 / 32.0 GiB · ↓ 1.2 MiB/s ↑ 80.0 KiB/s · disks read 4.0 MiB/s written 12.5 MiB/s · 412 processes · 87 connections` (with UnifyTerm 0.15 too). |

UnifyTerm itself and every process above it (its shell, …) are never ended. A row is named by its
PID and the moment the process started, so a PID the system has since given to another process is
not ended in its place.

The CPU column is a share of the whole machine (as Windows's Task Manager shows it); the details
give it of one core too (as `top` does).

Another user's process (root's, the system's services) is read with less: on macOS and Windows its
user is not given, and on Windows often not its start either. On macOS, sysinfo gives it
no parent nor start (macOS refuses sysinfo's call for it to one not the administrator); the plugin
reads those two from the kernel's table of processes instead (`sysctl(KERN_PROC)`, as `ps` does), so
every process but `launchd` is under its parent (here 571 of 572).

## Charts

A point at each sample (every `refresh_seconds`): the charts read the system no more. The history
begins when the plugin starts (the system keeps none) and is kept in memory only: the machine's
for 6 hours, each process's for the last 15 minutes: about 6 MB for 400 processes sampled every 2
seconds, where 6 hours each would take about 140 MB. The network and the disks are kept as long
as the machine's CPU. With UnifyTerm 0.15 the charts and their keys are not offered.

The network and the disks are what moved between two samples, over the time between them: the
system's own counts (Windows: its interfaces and `IOCTL_DISK_PERFORMANCE`; macOS: its interfaces and
IOKit; Linux: `/sys/class/net` and `/proc/diskstats`). Here they matched the system's tools within
1%: PerfMon and `Get-NetAdapterStatistics` on Windows, `iostat` and `netstat` on macOS.

- An interface whose every address is a loopback one (`lo`) is not counted. A virtual one is: a VPN
  tunnel, WSL's or Docker's adapter. What goes through it goes through the real one too, so it is
  counted twice. (Windows lists no VPN tunnel here; macOS lists them.)
- A drive is counted once. macOS gives each APFS volume its whole drive's counts, so the volumes
  of a drive (`/` and `/System/Volumes/Data`) are one; Linux the same for a partition mounted
  twice. On Windows each volume is its own. A disk plugged in or mounted counts from the sample
  after it is first seen: sysinfo gives its first reading all its device moved before.
- UnifyTerm writes the values as bytes (KiB, MiB); the axis says "a second".

## Connections and listening

They come from the system's own tables of sockets (the library netstat2: Windows's TCP and UDP
tables, Linux's `sock_diag` and `/proc/<pid>/fd`, macOS's `libproc`), read with each sample. No
packet is read, and nothing needs the administrator: so no rates of a connection or a process, no
protocol seen inside (TLS, DNS, HTTP), no capture. Those need packet capture and the administrator.

What a person who is not the administrator is given differs:

- Windows: every socket and its process (here 215 of 227); a connection closing (TIME_WAIT) is
  held by no process any more.
- Linux: every socket; another user's has no process, but its user; a connection closing has
  neither.
- macOS: the sockets of the person's own processes only (only the administrator may look into
  another user's).

A socket a process shares with others (a server's workers) is one row, its processes together
(`nginx +3`). netstat2 gives a UDP socket no other end: they are with the listening ones.
Reading the table took 0.5 ms here on Windows (319 sockets) and 2.5 ms on macOS (155).

## Tools for agents

`ut mcp` offers `procs_top {by?, limit?}`: the busiest processes by CPU or memory (10 by default,
at most 50) with PID, name, CPU, memory and user. It only reads, and gives no command lines: they
may hold passwords and keys.

With UnifyTerm 0.22 or later, agents may read the Connections and the Listening tables too
(UnifyTerm's `procs_read`): their rows and a socket's details. Not the Processes table: its
details hold command lines.

## Not yet

- Ending a process together with the processes it started.

## Tests

`cargo test -p unifyterm-procs` runs the plugin as UnifyTerm 0.15, 0.16, 0.21, 0.22, 0.23, 0.24, 0.25 and 0.26 run it (UnifyTerm's
own client, `unifyterm-plugin` at the tag `v0.26.0`), against this machine's
real processes: the tests start processes of their own, find them, and end them; one holds TCP and
UDP sockets and a connection to the test, found in both tables and ended from them; one is found under the test, the process that started it; a busy one's last minute of CPU is above an idle one's, and with UnifyTerm 0.26 the chart below the table is the process alone.
