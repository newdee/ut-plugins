# procs: the socket test's searches, of its own sockets only

No release: the tests only. procs' code is unchanged.

## The failure

CI on main, 8b59bb6 (a docs commit), `test (windows-latest)`: `the_connections_and_the_listening_name_their_processes_and_end_them` failed at `procs/tests/plugin.rs:1153`, "the machine speaking to itself is not outside", left 1, right 0. The same test passed on windows-latest on 6cbd603 before it and on 37c3134 after it.

## The root

- A socket search finds a process's name, a pid (whole), or **a part of an address** (`socket_matches`, documented: "a port too: `:443`, or `443` alone").
- The test searched by the spin's pid and by its port, and compared the exact list found. On a machine with other programs' sockets, one of them may hold the same digits in its address (the runner has many connections to the outside; a port `14321` holds `4321`).
- So the test's assumption, "a search by pid or port finds only that process's sockets", is wrong. The code does what it says. That is an inference from the code and the failure; the runner's sockets at that moment cannot be read now.

## Classification

- Common or one-off: common inside this test, 6 assertions (the listening searched by port with All, TCP, UDP, Mine, Open; the connections by pid with Established and Outside). One-off in the repo: the processes view's searches check with `any` or `contains` (lines 658, 1416), and no other plugin's test reads the real machine's sockets.
- Structural or edge case: structural, in the test. It compared exact lists from a table the whole machine shares.
- The fix: the listening's results are kept to the test's two sockets, the connections' to the spin's pid, before they are compared. Each filter is still checked to leave the test's other socket out (TCP leaves the UDP one out, Open leaves both out), so no check is lost.
- New bugs: none in the product (no code changed). The risk is a weaker test; the mutations below check that.

## Round 1 (clean 1): the mechanism

- Mutations in `procs/src/main.rs`, each run against the socket test alone: P1 the loopback counted as outside, P2 TCP lets UDP in, P3 Open lets the loopback in, P4 none established, P5 no search by pid, P6 the listening's Mine none. 6 caught, each at its own assertion (lines 1162, 1119, 1131, 1157, 1157, 1127). The tree clean after.
- Tests: the workspace 249 passed, 0 failed, 7 ignored.

## Round 2 (clean 2): reproducibility

- Windows: the socket test 20 runs, 20 passed; procs' tests 24 + 10 passed.
- The Mac (211f4be, Rust 1.100.1): clippy of the workspace 0; the socket test 10 runs, 10 passed; procs' tests 25 + 10 passed.
- Not the code's: a first 10 runs on the Mac all failed at `procs/tests/plugin.rs:995` "spin started" in 0.00 s. That clone had run clippy only, and `cargo test --test plugin` builds no examples, so the `spin` program was not there. Built (`cargo build --examples`), the same 10 runs passed, the code unchanged.

## Round 3 (clean 3): static consistency

- The diff read against this record and its comments: the two filters as said (the listening's to the test's two sockets, the connections' to the spin's pid); the comments' example (`:14321` holds 4321) true of `socket_matches`; the processes view's searches at lines 658 and 1416 check with `any` and `contains`, as said.
- In this record (not the code): "on the same runner image" was not checked; taken out.
- The private scan of the commit's content: 0 hits (the one hit was its `Author:` line, the public author address). `cargo fmt --check` 0; clippy of the workspace 0.
- CI on 37c3134 (before this commit): windows-latest passed, as on 6cbd603.

Accepted: three clean rounds in a row (the mechanism, reproducibility, static consistency).
