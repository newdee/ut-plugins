# feishu 0.3.1: acceptance record

0.3.1 moves the plugin onto `kit/`, the code this repository's plugins share: the protocol's loop
(on a reader thread), running lark-cli with a time limit, writing a file whole, `one_line`,
`shortened`, the hello's settings and the wait an action may take. lark-cli's finding (npm's
`.cmd` on Windows, `run.js` elsewhere) and the reading of its answers stay the plugin's own. The
plugin's code is 279 lines shorter (`feishu/src`: 92 added, 371 removed, `git diff --numstat`
against 4f6ed83). In `kit`: `one_line` also takes a form feed, `state` gains
`write_whole`, and a purpose of start it does not know starts nothing.

Rule: each round is one review plus the full tests. A round that finds a problem does not count.
Acceptance needs three clean rounds in a row, each from a different side. A failure that is not the
code's (the check's own) does not stop the count, with the evidence written down.

Environment: Windows 11 x64, Rust 1.100.1, UnifyTerm's protocol crate at v0.14.0.

| Round | Side | Found | Counts |
|---|---|---|---|
| 1 | Code: what the move changes | 1, in `kit`: the hello read a purpose of start it does not know (not `window`, `tools` or `check`) as the window, so a later UnifyTerm's new purpose would start the news rounds there. feishu before started them only for `window` (or none given). Now such a purpose starts nothing, as `check`; none given is still the window. A test in `kit`. This changes nothing for feishu (it was so), and github, rss and ics (0.1.0) take it at their next release. Compared, each the same as before: the settings' defaults and bounds, the language, the folder, the wait a send may take (0.11 and later: 50 s), the refusals (no JSON, no method, before the hello, a second hello, an unknown method), the notices' JSON, `state.json` read back (now written without indents; read either way), the drafts' files written whole, lark-cli run with no window and no change to its environment. Two differences kept and written in the notes: `shutdown` before the hello is answered (it was refused); lark-cli taking too long is said with the program's name (`lark-cli …` for the real one). Full tests pass: kit 8, feishu 31 + 33 (two unit tests went with the code they tested, to `kit`'s tests), github 12 + 14, rss 6 + 11, ics 10 + 8, xtask 9 | No |
| 2 | Mechanisms alive | 1 in the notes, found by a mutation not caught. Of 10 mutations, 9 were caught: a form feed kept, a purpose not known taken as the window, a poll of 0, a send waiting only as a question, this week not read before, no "synced" line, a late week not told, lark-cli given no input, the state not kept. Not caught: `read_chat` taking `\r\n` as two breaks. The reason: lark-cli's text is made plain when it is read (`lark::tidy`), and that already makes `\r\n` one `\n`; `read_chat` never sees one. So the fix the notes and the commit gave ("a message with Windows line breaks no longer has an empty line") fixed nothing that happened. The notes no longer say it. The assertion added (a `\r\n` message read by an agent as one break) stays: it holds the whole way, from lark-cli to the agent | No |
| 3 | Static consistency | 1 in this record: its opening said the plugin's code is 263 lines shorter; `git diff --numstat` against 4f6ed83 gives 92 added and 371 removed in `feishu/src`, 279. Now the measured figure, with how it was measured. The rest held: the feishu README and the repository's README say nothing the move made untrue (the README's tests section still names UnifyTerm's own client); the notes' three changes are each in the code (`shutdown` answered before the hello, the program's name in a time-out, a vertical tab and a form feed made spaces); every `pub fn` and `pub const` left in `feishu/src` is used outside its line | No |
| 4 | Edge inputs, the same again | None. The release-less program fed a byte that is no UTF-8, a line that is no JSON, a request before the hello, a hello with a purpose not known (`preview`) and an empty `lark_cli`, a second hello, an unknown method, an id with no method, a path for a chat, a time backwards, `shutdown`: each answered with JSON-RPC's code and why (`lark_cli is empty`, `the time asked for ends before it starts`), no news looked for under `preview` (no status line), ended 0. The full tests three times: the same counts each time, all passing (feishu's byte-for-byte test among them) | Yes (1) |
| 5 | Real systems | None. The live tests against the real Feishu (lark-cli 1.0.100, read only): a chat read in 3.4 s (1061 characters), this week's calendar in 232 µs and again in 126 µs (read before it was asked), a round of the chats (badge, status "已同步 10:16"). `ut plugin check` (0.13.0) on the release build: hello 35 ms, both views, both actions (the reply asks first), five tools each given as before (three read only, one drafts, one sends only where allowed), nothing left out | Yes (2) |
| 6 | Other systems | None. CI on f7d5302 (Rust 1.100.1): fmt, clippy with `-D warnings`, and the full tests pass on Windows, macOS and Ubuntu, at the first try | Yes (3) |

Rounds 4, 5 and 6 found nothing, one after another: accepted.

## Left as they are

- github, rss and ics run the `kit` of their 0.1.0: they take the round-1 change (a purpose of start
  not known starts nothing) and the form feed in `one_line` at their next release.
- Two unit tests went to `kit` with the code they tested (the wait a send may take, the refusal
  before the hello); feishu's own use of the wait is held by its integration test of a slow send.
