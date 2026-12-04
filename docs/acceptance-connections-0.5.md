# procs 0.5.0: the connections and the listening ports, with their processes

Asked 2026-12-04: could the processes plugin show the network as rustnet does? Answered: the half that the system's socket tables give without the administrator (connections, listening ports, their processes, filters, details, agents reading them) is possible; the half that needs packet capture (rates of a connection or a process, protocols seen inside, handshake health, PCAP) is not, without breaking procs's "needs nothing, runs as the person" rule. The person said: as recommended.

What changed:

- `procs/src/net.rs`: the sockets from netstat2 (Windows's TCP and UDP tables, Linux's sock_diag and `/proc/<pid>/fd`, macOS's libproc), read with each sample. A socket a library call fails to describe is left out, not the whole table (macOS: one closed between two calls). A socket read twice (macOS gives a shared socket once a process) is one, by its protocol and ends, its processes together, each once, by pid; pid 0 (Windows's idle process, which holds the closing connections) is none.
- Two table views: Connections (TCP, not listening) and Listening (TCP listening, and UDP: netstat2 gives UDP no remote end). Filters, search, details (never a command line), `x` and `X` end a socket's processes (each once, the same rules), the CPU of a connection's process below the table (UnifyTerm 0.23), `agents: "read"` on both (0.22), not on Processes. A process's details count its sockets; the status line ends with the number of connections.
- Different from what was recommended: the connections' filters were to be All, TCP, UDP, Established, Mine. netstat2 gives UDP no remote end, so UDP is in Listening and the filters are All, Established, Mine, Outside.

## Before the rounds

- netstat2 0.11.2 read: its Linux part walks `/proc/*/fd` (pids in a hash set: sorted by the plugin); its macOS part pushes an error into the list for a descriptor it cannot describe, and `get_sockets_info` stops at the first: the plugin iterates and leaves those out. It builds libproc's bindings with bindgen on macOS (the Command Line Tools' SDK), not on Linux or Windows.
- The Mac (macOS, Apple silicon, Rust 1.96), in a folder under `/tmp`, removed after: the procs tests, 17 unit and 9 of the plugin, passed. The socket table: 155 sockets, each with its pid, 2.5 ms a read (20 reads); `lsof -i`, the person's own processes, listed 150. Windows here: 319 sockets, 0.5 ms a read.
- Three gaps in the tests closed before round 1: the filters (Mine needs another user's socket, which a test cannot make) became a function of their own with a unit test; a closing connection's faint row and the status line's count had none.

## Round 1 (found; not counted): the mechanism alive

- Mutations 28 made: N1 to N12 in `net.rs` (UDP not listening, pid 0 kept, pids not merged or not made one each, loopback taken for outside, a mapped IPv4 not made plain, every port open, the listening first, ESTABLISHED last, no user from the uid, a listening socket given a remote end, `+N` not written), M1 to M16 in `main.rs` (the two views not apart, each filter always true, the reach turned round, a closing row not faint, the status line counting the listening, a process of two sockets ended twice, no agents, agents at 0.21, no chart below, another socket's chart, a process's sockets all listening). 26 caught.
- **Found**: M10 not caught. The status line's test had 2 connections and 2 listening: counting the wrong ones gave the same number. The code was right; the test is part of what is accepted, and whether that is the code's fault was not clear: taken as found. The test has 3 connections now: caught. M11 did not compile (the mutation left a variable unused): written again, caught.
- fmt 0; clippy 0; the workspace 235 passed, 0 failed, 7 ignored. No program of the tests left running.

## Round 2 (found; not counted): the mechanism again

- The 28 mutations again: 28 caught; every original text back once after (28 of 28). No program left.
- **Found**, reading the README meanwhile: "the system lets no one else look into another user's" (macOS): the administrator may. Corrected.

## Round 3 (found; not counted): static consistency

- `cargo xtask check --tag procs-v0.5.0` passed. `words.rs`: 62 fields, each read by the code.
- Private scan of the change: 12 files, 6906 lines, nothing found.
- Each claim of the notes and the README held against the code, a test or a measurement. **Found**:
  - "Windows gives every socket and its process": here 215 of 227 had one; the 12 others were all TIME_WAIT (a connection closing, held by no process: Windows gives it pid 0).
  - From that, in the code: on Linux, sock_diag gives a socket no one holds (TIME_WAIT: inode 0) uid 0, and the plugin would have written its user as root. One place (`Read::from`), an edge left out: the uid is now taken only with an inode. A unit test, compiled on Linux only (CI).
  - "UDP sockets have no remote end in these tables": Linux's has one for a connected UDP socket; netstat2 does not give it. Said so.

## Round 4 (clean 1): static consistency again

- `cargo xtask check --tag procs-v0.5.0` passed. `words.rs` 62 fields, each read. Private scan: 12 files, 6934 lines, nothing found.
- The README's and the notes' every line held again against the code, the tests and the numbers measured (215 of 227; 0.5 ms for 319; 2.5 ms for 155).
- fmt 0; clippy 0; the workspace 235 passed, 0 failed, 7 ignored. No program left.

## Round 5 (found; not counted): edges and error paths

- 20 000 sockets read (a fifth UDP, two pids each, pids not all known) made one each in 32 ms (release), each id once; none given: none.
- Odd socket ids (`""`, `tcp:`, `udp:999.1.1.1:5`, `nonsense`) ended in both views: "that socket is gone" each; kept as a test.
- **Found**: texts the person reads, in English only: the socket table's error ("reading the sockets"), and, from before, "refused by the system" and "reading the system" / "reading the users". Common to procs (3 places), the same rule rss and ics were brought to: each is now in `words.rs` (`cannot_read_system`, `cannot_read_sockets`, `refused`), the system's own error after it. The refusal has a test on Windows (pid 4, the System process, which no one may end; on Unix a test run as root could end what it asks, so none there).

## Round 6 (clean 1, reset by round 7): static consistency

- `cargo xtask check --tag procs-v0.5.0` passed. `words.rs`: 65 fields, each read (the check's own list called `cannot_read_system` unread: it is read through `Words::of`, a false hit of the check, not of the code).
- Private scan: 12 files, 6986 lines, nothing found.
- fmt 0; clippy 0; the workspace 235 passed, 0 failed, 7 ignored. No program left.

## Round 7 (found; not counted): the mechanism

- The 28 mutations of rounds 1 and 2 and R1 (the refusal written in English again): 29 "caught", every original text back once after.
- **Found**: M15 was not caught by a failing test: the plugin's tests hung for 2 h 15 min and were ended by hand. The test process had 2 threads, 0.2 s of CPU, no spin under it, and a listening socket with no connection: it waited in `accept` for a spin that had ended. M15 changes only which socket's chart is drawn and cannot stop a spin; the cause is in the test:
  - `free_port` asked the system for a free TCP port, but spin binds TCP and UDP on it: a port whose UDP side another program holds makes spin fail to bind and end. (That this is what happened is inferred: spin's error was not kept. A TCP port taken in between would end it the same way; the fix covers both.)
  - The test waited for spin's connection with no limit, so a spin that ended made the test wait for ever instead of failing.
- Common to the tests that wait on a program of their own: searched every plugin's tests for a wait with no limit (`accept`, `wait`, `recv`, `join`, reading a pipe). One more: feishu's test of a line that is no request waited without limit for the plugin to end after its input closed.
- Fixed: `free_port` gives a port free for TCP and for UDP; the connection is awaited within the tests' wait, and a spin that ends first fails the test with how it ended; feishu's test waits within the wait, then kills the plugin and fails.
- Checked: spin given a port it cannot use (T1) fails the test in 14 s, compilation included, instead of hanging; M15 alone: caught by `the_connections_and_the_listening_name_their_processes_and_end_them`. procs and feishu: fmt 0, clippy 0, 32 + 34 + 20 + 9 passed, 0 failed, 3 ignored.

## Round 8 (clean 1): the mechanism

- The 29 mutations of round 7 and T1 (spin given a port it cannot use): 30 caught, each by a test that failed by name (none by a test ended by hand or by its exit alone); every original text back once after. No program left.

## Round 9 (clean 2): reproducibility

- `cargo test -p unifyterm-procs` three times: each exit 0, 31 lines of tests and results (their times taken out), the same hash (`D562B71ABAF415A9`), 14, 14 and 13 s. No spin left after.

## Round 10 (clean 3): static consistency

- `cargo xtask check --tag procs-v0.5.0` passed. `words.rs`: 65 fields, each read (`machine`, `network`, `per_second` by `charts.rs`).
- Private scan of the change (against `main`, new files included): 13 files, 9650 lines, nothing found.
- The notes' and the README's claims read again after the tests' fix: none speaks of how a test waits; "Tested" still holds (a test's process holds TCP and UDP sockets and a connection to the test).
- fmt 0; clippy 0 (workspace, every target); the workspace 235 passed, 0 failed, 7 ignored. No program left.

Accepted: rounds 8, 9 and 10 clean in a row.

## Released

- `aed28d5` on `main`; CI passed on Windows, macOS and Linux (Linux compiles the uid test of a socket no one holds).
- Tag `procs-v0.5.0` pushed alone (the first push failed at TLS, the network's, before reaching GitHub; pushed again). The Release run passed at its first try, the macOS x86_64 build (libproc's bindings made by bindgen for that target) included.
- The Release: not a draft, 5 files, the 4 programs' hashes as `SHA256SUMS.txt` says, its notes from `procs/docs/release-0.5.0.md` (52 lines). `plugins.json` (`abbc6b4`, by the Release run): procs 0.5.0, its 4 hashes those of the programs downloaded.