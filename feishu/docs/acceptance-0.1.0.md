# feishu 0.1.0: acceptance record

Rule: each round is one review plus the full tests. A round that finds a problem does not count.
Acceptance needs three clean rounds in a row. Each round looks from a different side.

Environment: Windows 11, Rust 1.100.1, lark-cli 1.0.100, UnifyTerm 0.10.0 (`ut` built from tag
v0.10.0). The tests drive the plugin with UnifyTerm's own client (`unifyterm-plugin`, v0.10.0).

| Round | Side | Found | Counts |
|---|---|---|---|
| 1 | Logic and invariants | 3: a failed search lost the news found before it; the first-round check sent a badge every round when there were no chats; the first round showed an empty list for up to 40 s | No |
| 2 | Mechanisms alive (8 mutations, 8 caught) | 2 mechanisms with no test: the refresh action, the `chats` setting | No |
| 3 | Code correctness (independent reviewer) | 1 bug: two threads could send badges out of order and leave a wrong count. 6 risks: time limit did not cover start and input; on Unix a time limit ended node and not lark-cli; a reply that failed without a refusal did not say it may have gone; search capped at 150 with no check; errors on input or wait left the child; malformed requests got no answer. Also checked on real lark-cli: `--text -` reads standard input (dry run), `--chat-id=ID` works, a reply needs the scope `im:message.send_as_user` | No |
| 4 | Edge inputs, docs against code | 3: an empty `lark_cli` gave a wrong message; a system message had no author; a module doc claimed every call takes `--format json` | No |
| 5 | Reproducibility | None. 3 full runs, 36 tests each, all pass. 3 separate starts against one world: 5 answers each, byte for byte the same | Yes (1) |
| 6 | Static consistency, host flow | 1: test fixtures held a real person's name and part of an id (copied from a real message) | No |
| 7 | Code correctness after fixes | 1: an error type built and never read | No |
| 8 | Invariants at every entry | None. Send call sites: 1. Message text on the command line: 0 (test asserts). Waits: 8 s and 8 s, under UnifyTerm's 10 s. Badge sent from 1 place, called 2 times, both with the inbox held. Protocol output outside `Out`: 0. lark-cli run with the inbox held: 0 | Yes (1) |
| 9 | Mechanisms alive (12 mutations) | None in the code. 12 of 12 caught. One mutation (no answer to a bad line) hung the test, because that test read with no time limit: a fault of the test, fixed, and that mutation run again and caught | Yes (2) |
| 10 | Reproducibility, real host, real Feishu | None. Release build; `ut plugin check` twice: same output, nothing left out. 3 full runs, all pass (9.1 to 10.2 s). Live read-only run: first round done, a chat of 30 messages read in 2.4 s | Yes (3) |

## Left as they are

- On Windows, a lark-cli child may inherit the plugin's handles (inference, not checked).
- After a time limit, the plugin does not wait for a lark-cli read that a grandchild keeps open.
- Files and images are not fetched (`file/get` says so).
