# Acceptance: the batch of 2026-12-09

One acceptance for ten releases made from one commit: docker 0.7.0, git 0.2.0, github 0.6.0,
procs 0.8.0, tailscale 0.2.0, mcp 0.3.0, db 0.1.1, discovery 0.1.1, ssh 0.1.1, files 0.1.3.
feishu changed in its tests only and is not released.

What changed:

- Counts beside the filters (`rows/list` answers `counts`, UnifyTerm 0.32): docker, git, github
  (Actions), procs (three tables), tailscale, mcp. Each counts the items it lists (containers,
  repositories, processes, …), not the structural rows (a project's row, the branches under a
  repository, the processes shown above a found one).
- A name from outside after `--`: tailscale `ssh -- <name>` and `ping … -- <address>`; git
  `remote get-url -- <name>`.
- One is one in English: kit `text::by_count`; db, discovery, mcp, ssh, files.
- The tests that count time take turns (`TURNS`): feishu, git, github, mcp. The git pretend slow
  git pauses 4 s.
- Demo kits: github, tailscale, temporal, mcp, ssh, ics, discovery (`<plugin>/demo/`), no plugin
  code.

The rule: three rounds in a row with no finding, each from another angle. A finding in the code
or the docs starts the count again; a fault of a test or of the machine does not, with the
evidence written here.

## Before the rounds

- `cargo test` of the six changed suites: docker and procs each failed one new count assertion.
  Both were the tests' expectations, not the code (evidence: the docker run starts before the
  Compose project is a filter, so its counts have three keys, as its manifest; procs: one
  spinning thread is under 10% of this machine's 32 logical cores, so Busy is rightly 0). Fixed
  the tests to take the filters from the manifest and Busy from the Busy filter's own rows; both
  pass.

## Round 1: static consistency (notes and docs against code)

- Filter names in the notes, against `words.rs`: procs `All, Established, Mine, Outside` and
  `All, TCP, UDP, Mine, Open`; github `All, Failed, Running`: all 7 names match.
- github "a repository that could not be read is in All and Failed": `Filter::shows_unread` is
  true for All and Failed only. Matches.
- mcp `kept_by[filter]`: `filter` is a `position` in the 4 filters, `unwrap_or(0)`: never out of
  range.
- `cargo xtask check --tag` for all 10 tags: exit 0 each.
- **Finding:** `cargo fmt --all --check` failed in 12 files (all changed in this batch); CI runs
  it. Formatted; 3 test files also lacked a blank line before the first `#[test]`. Fixed.
  The count starts again.

## Round 2: mechanism alive (is each new text reached by a test, in both forms?)

- Searched the tests for each count text in its one and many forms: db "1 row changed" and
  "3 rows changed" (and 2, at the servers); discovery "1 service"/"4 services", "1 instance"/
  "3 instances"; files "1 entry"/"4 entries"; ssh "1 host" only; mcp "4 servers" only; db
  `rows_n`, `counted` and `done_note` in neither.
- **Finding:** new texts without a test of one of their forms. Added: ssh `ssh_hosts` with no
  filter reads "5 hosts from"; unit tests in db, discovery and mcp `words.rs` fill each pair for
  1 and for 2 (and Chinese, one form). The count starts again.

## Round 3: errors and edge input; whole workspace on Windows

- Review: tailscale `ssh` set to nothing falls back to the default command (`main.rs:127`), so
  the command is never `["--", name]`; every plugin's counts and rows use the same `found`
  closure or function, so an empty or odd query gives the same set to both; docker: a project
  named like a fixed filter gives one key, counted as the rows that filter shows; the notes'
  `demo/` links name folders that exist, and each README names its demo.
- Windows 11, `cargo test --workspace --locked --no-fail-fast`: 33 suites, 676 passed, 0 failed,
  379 s (the 3 new unit tests ran and passed); clippy `-D warnings` clean.
- **Finding:** `cargo fmt --all --check` failed on the new db unit test (one long line). The
  round's script printed "fmt 0" because it read the exit code after a pipe; now it reads the
  exit code of `cargo fmt` itself. Formatted. The count starts again.

## Round 4: boundaries and degenerate input; whole workspace on Linux — clean (1)

- Review: a query that finds nothing gives every filter's key with 0 (asserted in docker, git,
  github, mcp, procs, tailscale tests: "found by nothing"); `by_count` at 0 and 21 is the many
  form (kit test); db `counted` parses the count cell, and a cell that is not a number (NULL, an
  error) reads as many, never panics; `counted_words` takes a `u64` above `usize` as many; mcp
  `kept_by[filter]` index is a `position` in 4, never above 3; a filter name that is not known
  (an old UnifyTerm's) still shows the rows it did (`_ => true` paths unchanged).
- Linux (WSL Ubuntu 26.04, cargo 1.100.1), commit 2ce98a9: `cargo fmt --all --check` exit 0;
  clippy `-D warnings` exit 0; `cargo test --workspace --locked --no-fail-fast`: 33 suites, 679
  passed, 0 failed, 227 s.
- No finding.

## Round 5: reproducibility, and is each count reached over the wire; macOS

- macOS on Apple silicon (aarch64) (cargo 1.100.1), commit 2ce98a9: fmt exit 0, clippy exit 0,
  `cargo test --workspace --locked --no-fail-fast`: 33 suites, 678 passed, 0 failed, 295 s.
- Review: github's "same bytes for the same world" test reads `rows/list` through the old
  client, which drops `counts`: the counts were not in its dump. And github's and tailscale's
  counts were tested in the unit tests only: nothing asked `rows/list` and read `counts`.
- **Finding:** github and tailscale counts not reached over the wire. Added `RowsAsSent` to
  both tests: tailscale asserts `{"All": 6, "Online": 4, "Offline": 2}` and, for 3 queries,
  each count against the rows that filter shows; github the same for 4 queries, and the
  same-bytes dump now holds the counts (3 runs, equal). The count starts again.
- Mutants (each source put back after, `git diff` 0 lines): tailscale `"counts": {}` fails
  `unifyterm_0_26_shows_the_machines_this_one_first`; github `"counts": {}` fails
  `unifyterm_0_26_shows_the_runs_of_the_person_s_repositories_the_failed_first`; git without
  `--` before the remote's name fails `unifyterm_0_26_shows_the_repositories_with_work_left_first`
  (the remote named `--push`).

## Round 6: logic and invariants; Windows — clean (1)

- Review: every count is made without the asked filter (docker `keeps(c, Some(name))`, procs
  `keeps`/`socket_kept` with `Some(name)`, git `Wanted::of(Some(name))`, mcp `kept_by`, github and
  tailscale `Filter::ALL`), so the counts are the same whichever filter is open; none of the six
  pages `rows/list` (no cursor), so every answer is a first page and carries its counts; docker's
  count keys and its manifest's filters come from the same `self.projects`, fixed at start.
- Windows 11, commit cdbc62c: clippy 0, fmt 0; workspace 33 suites, 675 passed, 1 failed, 375 s:
  github `when_every_read_fails_the_runs_read_before_still_act_and_stay`, "the plugin refused
  rows/list: Reading the workflow runs… (1)" at its first `board_rows`.
- Not the code (evidence): that text is the plugin's designed answer while its first read is
  still going (`board::Seen::Reading`, `words.board_reading`), which UnifyTerm asks again after;
  the test asked once, and the read had not ended within one answer's wait while 33 suites ran.
  The test is on the list of tests that failed only under load since 2026-12-08. Inferred: the
  first read was slow because of the load; not measured.
- Hardened (tests only, plugin code unchanged): github's `board_rows` asks again while the
  answer is "Reading the workflow runs" (as UnifyTerm does, up to `WAIT`). Searched the same
  shape everywhere: git (`first_read`) and temporal (`rows`) already ask again; tailscale's
  `rows` asked once: now `rows` asks again through "Reading Tailscale" and `rows_once` keeps the
  one test that wants that answer. github suite 3 of 3 passed, tailscale 3 of 3.
- macOS, commit cdbc62c: fmt 0, clippy 0, 33 suites, 678 passed, 0 failed, 237 s.

## Round 7: resources and concurrency; Linux — clean (2)

- Review: each count reads the snapshot its `rows` call already holds (docker state, git
  `known()`, github `Read`, mcp probes and calls cloned, procs `Sample`, tailscale `Status`): no
  new lock, thread or process; `TURNS` is taken once per test, a poisoned lock is taken over, so
  no test waits on itself; the new "ask again" loops in the github and tailscale tests end at
  `WAIT` (15 s) and then give the answer back.
- Linux (WSL), commit f6c20f2, clippy run after touching the kit (not cached): fmt 0, clippy 0,
  33 suites, 679 passed, 0 failed, 198 s.
- No finding.

## Round 8: the notes' every claim against the code; Windows and macOS

- Windows 11, commit f6c20f2: clippy 0, fmt 0, 33 suites, 676 passed, 0 failed, 355 s.
- macOS, commit f6c20f2: fmt 0, clippy 0, 33 suites, 678 passed, 0 failed, 241 s.
- Read each Changed line of the 10 notes against code and READMEs: filter names (`words.rs`),
  mcp `P` (README "Probe all"), git `w` (README "Web page"), tailscale `c` and `p`, files' two
  places (`entry_details` of a folder, `place_details`), the kit's `one_line` (`U+FFFD` for
  control characters and bidi overrides) and `write_whole` (temporary name with the process id
  and the write's number): all hold but one.
- **Finding:** db 0.1.1's note said a table's count is `n`; the key is `c` (README "`c` Count
  rows"). Fixed. The count starts again.

## Round 9: declared but unread; Windows — clean (1)

- Review: each new word is read outside `words.rs`: db `rows_one`, `counted_one`,
  `done_note_one`, `affected_one` (1 each), discovery `read_ok_one`, `probing_one` (1 each), mcp
  `probing_many_one` (1), files `entry` (2); each new function has callers: kit `by_count` 14, db
  `counted_words` 6, github `shows_unread` 2, `run_found` 2, mcp `unread_rows` 2; `Filter::ALL`
  used in github and tailscale (12 lines).
- Windows 11, commit 9982fa7: clippy 0, fmt 0, 33 suites, 676 passed, 0 failed, 386 s.
- No finding.
- macOS, commit 9982fa7 (run beside, as the next round's data): 677 passed, 1 failed: procs
  `the_connections_and_the_listening_name_their_processes_and_end_them`, "the spin ended before
  it connected: exit status: 101"; the spin's own message in the output: `UDP bound: Os { code:
  48, kind: AddrInUse }`. Not the code (evidence): the test found a free port, let it go, and the
  spin bound it later; another process took it between. The plugin is not in that step. The test
  alone passed 5 of 5 there. The test and the spin are older than this batch.
- Hardened at the root (tests only): the spin finds the port free for TCP and UDP itself, holds
  it, and says `port N` first on its output; the test reads it. `free_port` is gone from procs.
  procs suite 3 of 3 on Windows. The same shape searched in all tests: ssh's `free_port` wants a
  port nobody listens on (a refused probe), not one to hold, so it is not this race; the others
  bind port 0 and keep the listener.

## Round 10: reproducibility; Linux and macOS — clean (2)

- Review: each count is made from one snapshot by pure filters, into a JSON object with sorted
  keys; github's "same bytes" test now holds the counts in its dump.
- Linux (WSL), commit 4aa74a4: fmt 0, clippy 0 (kit touched first), 33 suites, 679 passed, 0
  failed, 203 s. github's same-bytes test then 3 runs more: 3 of 3 (each compares 3 worlds: 9
  dumps, counts in, equal).
- macOS, commit 4aa74a4: fmt 0, clippy 0, 33 suites, 678 passed, 0 failed, 229 s (the procs
  socket test with the spin's own port passed).
- No finding.

## Round 11: privacy and public content; Windows — clean (3)

- Review: the privacy scan against origin/main: hits only on "keep" ("keep what ran") and
  keepane (a public project), as before; 25 more private names and addresses (domains, server
  and project names, the machine's names and addresses, local folder names, identities) in every
  changed file: 0 hits; the 28 demo files hold only `example.com` addresses and reserved
  addresses (127.0.0.1, 100.64.0.0/10, documentation ranges): no other IP.
- Windows 11, commit 4aa74a4: clippy 0, fmt 0, 33 suites, 676 passed, 0 failed, 389 s.
- No finding.

## Result

Accepted at round 11: rounds 9, 10 and 11 found nothing, each from another angle (declared but
unread; reproducibility; privacy), on Windows, Linux and macOS. Findings fixed on the way: fmt
(rounds 1, 3), untested texts (round 2), counts not read over the wire (round 5), a wrong key in
the db notes (round 8). Test hardening on the way (not the code): github and tailscale ask the
rows again while the first read goes; the procs spin holds its own port.
