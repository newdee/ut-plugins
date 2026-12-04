# github 0.3.0: a pull request's changes as a diff (UnifyTerm 0.25)

UnifyTerm 0.25.0 (its `docs/plan-plugins.md`, 19.3 and 19.5): "github: in a pull request's thread, send the changes as one message of `format: "diff"` (whether and how much to read is github's to decide)"; only to a host of 0.25.0 or later. The person chose to do it before 0.26's part (2026-12-04).

What changed:

- `github/src/gh.rs`: `diff` runs `gh pr diff N -R repo --color never` (gh sets off terminal codes in it by default); `view` asks `headRefOid` too.
- `github/src/changes.rs` (new): the changes read in the background (30 s at most), kept by the pull request and its head commit (the 16 last), each thread waiting told changed when they are in (`view/changed` with its item: UnifyTerm reads the thread again, its cursor kept, plan line 228). A failure is said once, then asked again.
- `github/src/show.rs`: a message's format is one of plain, Markdown, diff (was a bool). The changes come after the checks, author "Changes" (not a person: not in `people`), at the latest time before them: the diff, cut at 512 KiB where a file starts (`cut_diff`), and a plain line after it with how many files are shown and the link to all; "Reading the changes…"; "no changes"; or why they could not be read, on one line.
- `github/src/main.rs`: `diffs` for UnifyTerm 0.25; the thread asks `changes.of` for a pull request only.
- `github/examples/fake_gh.rs`: `pr diff` (from `diffs`; none: GitHub's "HTTP 406 ... 20000 lines"); `pr|issue view` gives the fields asked only, as gh.

## Before the rounds

- **Changed after a live read: the thread waited for the changes.** First written to read `gh pr view` and `gh pr diff` at once and answer with both. Live, a public pull request (cli/cli#15223, 39 files, 52,737 bytes): the thread took 6.5 s. Alone, `gh pr view` took 2.7 and 4.1 s, `gh pr diff` 7.4 and 5.4 s: every pull request opened slower, and changes over 8 s would fail. The root: the thread's answer bound to its slowest part. The protocol has the way (`view/changed` with the thread's item, 0.12): the changes are read in the background and the thread told. Live after: the first answer in 2.6 s with "Reading the changes…", the diff on the next read (39 files, 52,737 bytes, as gh printed it).
- **Found, the test's: a wait on `view/changed` for the inbox's item was also met by its mark as read** (sent at once when an unread notification opens, `marked_read`): the test read the thread before the changes were in (1 of 10 full runs). In the inbox the test reads again until they are in; in My PRs (no mark as read) it waits for the notice. 15 of 15 full runs passed after.
- **Found, the test's: a count of `pr diff` calls taken while a read was still going** (the next open after a failure asks again): the test waits for that read's notice first.
- **A gap closed: the fake gh gave every field, whatever was asked**, so leaving `headRefOid` out of `view` (a new commit never read again) passed every test. It gives the fields asked only, as gh; the tests passed as before.
- Unit-test expectation corrected (the test's): after 2 + 16 reads kept, the first left is #10, not #12.
- Mutations before the rounds (not counted), 13: G1 diffs for 0.24, G2 an issue's changes read, G3 the head commit ignored, G4 a failure kept, G5 no thread told, G6 a thread waiting twice, G7 the cut short of the byte, G8 a file's start anywhere on a line, G9 reads kept for ever, G10 no `diff` format, G11 blank changes as a diff, G12 no head asked, G13 no line after a cut. 12 caught. G6 not: a thread asking twice while the changes are read was told twice (an extra `gh pr view`, 3 to 4 s). The decision (read, waiting, begin) is its own function now (`asked`), with a unit test: each thread told once, a failure said once, a diff kept. G3, G4, G6 again: caught.

## Round 1 (clean 1): the mechanism

- Mutations 13, G1 to G13 as before the rounds: 13 caught, each by a test failing by name; the tree clean after. The workspace: 249 passed, 0 failed, 7 ignored.

## Round 2 (found; not counted): edges and odd input

- Live (scratch test, not kept), as UnifyTerm 0.25 in Chinese: nodejs/node#67664, which GitHub will not give (`gh pr diff` alone 9.0 s): the first answer in 5.9 s with "正在读取改动…", told at 10.8 s (past the 8 s a thread may take: the background read's 30 s held), then one line: "读不到改动: gh pr diff failed: ... HTTP 406: Sorry, the diff exceeded the maximum number of files (300) ...". nodejs/node#67828: told at 7.2 s, then the diff, 10,183 bytes.
- **Found, the docs': GitHub's limit is 300 files or 20,000 lines**, the README and the release notes said 20,000 lines only. And `gh pr diff`'s time: 5 reads here took 3.8 to 9.0 s, they said 5.4 to 7.4. Both corrected.
- Added: the cut's unit test with lines ended by CR LF (a file's start after `\r\n` is found as after `\n`): passed.

## Second count

### Round 1 (clean 1): reproducibility

- Windows: github's tests 5 runs, 16 + 16 passed each (8.20 to 8.45 s); the workspace 249 passed, 0 failed, 7 ignored.
- The Mac (cdcd194, Rust 1.100.1): clippy of the workspace, 0 errors or warnings; github's tests 5 runs, no failure (4 on the screen: 16 + 16 each, 8.9 to 9.4 s; the first scrolled off).

### Round 2 (found; not counted): static consistency

- **Found, the code's (against its claim): "the 16 pull requests opened last" were the 16 reads last made.** A pull request read at two commits took two places, the older never asked again (its head moved on). A read now lets its pull request's older ones go: 16 pull requests, as said. The unit test checks it.
- Read against the code, the rest held: the thread at once and filled in (`of`, `view/changed` with the item), a failure asked again, the cut where a file starts, issues none, agents' `read` without a diff, 0.24 nothing read.

## Third count

### Round 1 (clean 1): the mechanism

- Mutations 14: G1 to G13, and G14 (a pull request's older commits kept): 14 caught, each by a test failing by name; the tree clean after. The workspace: 249 passed, 0 failed, 7 ignored.

### Round 2 (clean 2): reproducibility

- Windows: github's tests 5 runs, 16 + 16 passed each (8.15 to 8.52 s).
- The Mac (888ad81, Rust 1.100.1): clippy 0 errors or warnings; github's tests 5 runs, 16 + 16 passed each (8.91 to 9.13 s), written to a file and read whole.

### Round 3 (found; not counted): the code's correctness

- **Found: `changes.rs`'s first comment gave the old times** (5 to 7 s against 3 to 4); it gives the five reads' now (3.8 to 9.0 s, `gh pr view` 2.7 to 4.1).
- Read and left as they are, with why:
  - Two reads of one pull request at two commits at once, the older ending last: it takes the newer's place; the newer commit's next open reads again (one more `gh pr diff`, the answer right). Needs a push while its changes are being read.
  - A read's thread that panicked would leave its pull request "being read" for good: `gh.diff` gives a `Result` and nothing in it panics.
  - Moving the cursor down many pull requests starts a read for each (none stopped): as many as `gh pr view`s, which each move already runs.
- Tests: the workspace 249 passed, 0 failed.

## Fourth count

### Round 1 (clean 1): static consistency

- The README's and the release notes' claims read against the code again (the thread at once, read once a commit for the 16 pull requests opened last, the cut, the failure asked again, GitHub's limits, the times as read, 0.24 and issues none, agents' `read` without a diff). The private scan of the diff from main: 0 hits; `cargo fmt --check` 0; `cargo xtask check --tag github-v0.3.0` ok; clippy of the workspace 0.
- Tests: the workspace 249 passed, 0 failed, 7 ignored.

### Round 2 (clean 2): the mechanism

- Mutations 14, G1 to G14: 14 caught, each by a test failing by name; the tree clean after.

### Round 3 (clean 3): reproducibility

- Windows: github's tests 5 runs, 16 + 16 passed each (8.19 to 8.49 s).
- The Mac (aaacd81, Rust 1.100.1): clippy 0 errors or warnings; github's tests 5 runs, 16 + 16 passed each (8.91 to 9.01 s).

Accepted: three clean rounds in a row (static consistency, the mechanism, reproducibility).
Released: `github-v0.3.0` (37c3134, 2026-12-04), after CI passed on main (run 47346663860). Release run 47348190584 passed; the release: not a draft, 5 files, the 4 programs' hashes as `SHA256SUMS.txt` says, the notes in place (36 lines); `plugins.json` at 0.3.0 (7a92e2f, by the release run).
