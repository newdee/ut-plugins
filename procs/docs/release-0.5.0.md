The processes plugin for [UnifyTerm](https://github.com/newdee/unifyterm): the machine's TCP connections and listening ports, each with the process holding it.

## New

- **Connections**, a table of the TCP connections: process, PID, local and remote address, state, user. The open ones come first (ESTABLISHED in green; SYN_SENT, SYN_RCVD and CLOSE_WAIT in yellow), the closing ones faint. Filters: All, Established, Mine, Outside (to another machine). `/` finds a process name, a PID, a part of an address or a port.
- **Listening**, a table of the TCP ports listened on and the UDP ports bound: process, PID, protocol, address, port, user. A port other machines can reach (any address but loopback) is tagged "open" in yellow. Filters: All, TCP, UDP, Mine, Open.
- **A socket's details**: protocol, both ends, state, who can reach it, its processes, user, and the first process's path. A socket's command line is never shown.
- **`x` and `X` on a socket** end the processes holding the sockets marked, each process once, after you confirm. The rules are as on a process: UnifyTerm and the processes above it are never ended.
- With UnifyTerm 0.23 or later, a chart below Connections shows the CPU of the process holding the connection at the cursor.
- With UnifyTerm 0.22 or later, agents may read Connections and Listening (UnifyTerm's `procs_read`). They may not read Processes, because its details hold command lines.
- A process's details count its sockets, for example `3 (2 listening)`.
- The status line ends with the number of TCP connections, for example `· 87 connections`.

## What it reads, and what it does not

The sockets come from the system's own tables, read with each sample: Windows's TCP and UDP tables, Linux's `sock_diag` and `/proc`, macOS's `libproc` (the library netstat2). No packet is read, and nothing needs the administrator. So there are no rates of a connection or a process, no protocol seen inside a connection (TLS, DNS, HTTP), and no capture: those need packet capture and the administrator.

Without the administrator:

- Windows gives every socket and its process.
- Linux gives every socket. Another user's socket has no process, but its user is shown.
- macOS gives only the sockets of your own processes.

A connection closing (TIME_WAIT) is held by no process any more: it has no process, nor user. The library gives UDP sockets no remote end, so they are listed in Listening.

## Fixed

- The system's refusal to end a process ("refused by the system"), and the error when the system cannot be read, were in English only. They are in Chinese too now, when UnifyTerm is.

## Not changed

The Processes table, its chart below, the CPU, Memory, Network and Disks charts, and `procs_top` are as in 0.4.1.

## Needs

UnifyTerm 0.15.0 or later; 0.16.0 or later for the charts; 0.23.0 for the charts below the tables; 0.22.0 for agents to read the sockets.

## Install

With UnifyTerm 0.15.0 or later: `ut plugin update procs`, or `ut plugin install procs`.

By hand: download the program for your system and check it against `SHA256SUMS.txt`. On macOS and Linux, make it runnable (`chmod +x`); on macOS, remove the quarantine mark first: `xattr -d com.apple.quarantine <the program>`. Then:

```
ut plugin check -- /path/to/unifyterm-procs-0.5.0-<target>
ut plugin add procs -- /path/to/unifyterm-procs-0.5.0-<target>
```

Tested: the tests pass on Windows 11 x64 and macOS on Apple silicon here, and on Windows, macOS and Linux on GitHub Actions. They use UnifyTerm 0.24's own client against the machine's own processes and sockets: one of the tests' processes holds TCP and UDP sockets and a connection to the test, and is found in both tables and ended from them.

Acceptance record: [`docs/acceptance-connections-0.5.md`](https://github.com/newdee/ut-plugins/blob/procs-v0.5.0/docs/acceptance-connections-0.5.md).
