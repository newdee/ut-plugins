# rss 0.5.0, feishu 0.4.0, github 0.2.0: messages as Markdown and HTML (UnifyTerm 0.24)

UnifyTerm 0.24.0 (`docs/plan-plugins.md` section 18; keepane #90, #91) reads a message's `format` (`text`, `markdown`, `html`) and `base`, and keeps only a safe part of what it is given. Plugins send `markdown`/`html` only to UnifyTerm 0.24.0 or later.

What changed:

- rss: an article keeps its HTML as the feed gave it (`Article.html`, from the same body as its text: the content, else the summary; only when that body is HTML, and at most 128 KiB: the feeds' file is written whole each round). To UnifyTerm 0.24 or later, `thread/get` gives it with `format: "html"`, `base` = the article's address (a web address only), and that address as a last paragraph (escaped). The text stays for agents and older UnifyTerm.
- github: to UnifyTerm 0.24 or later, the description, comments and reviews are given as the Markdown GitHub keeps (`format: "markdown"`); the line above the description (state, branches, size) escaped, the address written `<…>`, a review's verdict in bold. The checks stay plain text (Markdown would join their lines). The agents' text is as before.
- feishu: lark-cli gives a rich-text message (`post`) as Markdown already (seen on two messages sent for it: bold, italic, strikethrough, a link, a code block with its language). To UnifyTerm 0.24 or later, such a message is given with `format: "markdown"`, a mention (`@Name(ou_…)`) as `**@Name**`, a Feishu image (`![…](img_…)`, which only a signed-in client fetches) as `[图片]`/`[image]`. A recalled post, and every other message type, stay text.
- The test client is at tag `v0.24.0` in all 6 plugins.

## Before the rounds

- What lark-cli makes of a rich-text message is not in its docs ("the rendered text, not the raw post JSON"). Two messages were sent to the person's own chat with the bot (labelled as a format test) and read back: `**bold**`, `*italic* ~~strike~~ [link](https://example.org/x)` and a ```` ```rust ```` block came back as written. The network to Feishu failed often meanwhile (TLS handshake timeouts, EOF): each call was retried.
- The 128 KiB most of an article's HTML had no test: added (a longer page keeps its text only; a body given as text has no HTML).

## Round 1 (clean 1): the mechanism alive

- Mutations 13 made, 13 caught: F1 rss's HTML never kept, F2 given to any UnifyTerm, F3 no base, F4 no format, F5 no most; F6 github's line above not escaped, F7 the checks as Markdown, F8 never rich; F9 feishu's post never seen, F10 a recalled post as Markdown, F11 mentions not bold, F12 Markdown to any UnifyTerm, F13 images left as keys. No program of the tests left running.
- fmt 0; clippy 0; the workspace 225 passed, 0 failed, 7 ignored.

## Round 2 (clean 2): static consistency

- `cargo xtask check` passed for `rss-v0.5.0`, `feishu-v0.4.0`, `github-v0.2.0`.
- Private scan: 17066 lines; 1 found, `ou_1234abcd` in a feishu test written long before (a made-up id; in the scan only because the file changed). Not private.
- Every field of `words.rs` read: feishu 23, rss 58.
- Each line of the notes and READMEs held against a test or UnifyTerm's spec (what UnifyTerm keeps, fetches and gives agents is its spec's).

## Round 3 (clean 3): edges and the same output again

- An article whose link is no web address (`javascript:…`): HTML, no `base`, no last line made of it. In the test, the run after it read Blog's article before the feeds were read again (the odd run kept only its own feed): the test's order, corrected by waiting for the sync.
- rss, feishu and github tests 3 times: exit 0 each; the same 132 lines, hash `04-B0-36-77-72-C0`; no program of the tests left running.

Accepted: rounds 1, 2 and 3 clean in a row. CI on the commit before the tags.

## CI on `60dfa45`, procs 0.4.1, and rounds 4 to 6

- Linux passed. Windows: **found**: procs's `the_marked_processes_are_ended_but_never_unifyterm` failed: forcing the end of the test's own process was refused, "that is UnifyTerm itself or one above it". procs finds UnifyTerm and the processes above it up the line of parent pids, and looked at no start: on Windows a process keeps its parent's pid after the parent ends, and that pid can be given to a newer process (here the test's), which was then taken for an ancestor. One place, a pid given again not handled; procs's own code since it began, not this change's (procs had only its test client's tag changed). It refused more than it should, never less. Fixed: a parent has to have started no later than its child (`sample::ancestors`, a function of its own, tested with a table: a pid given again, the same second, a loop, one not seen). procs 0.4.1.

### Round 4 (clean 1): the mechanism alive

- Mutations 14 made (F1 to F13, and A1: a newer parent still an ancestor), 14 caught. No program of the tests left running.
- fmt 0; clippy 0; the workspace 226 passed, 0 failed, 7 ignored.

### Round 5 (clean 2): static consistency

- `cargo xtask check` passed for `rss-v0.5.0`, `feishu-v0.4.0`, `github-v0.2.0`, `procs-v0.4.1`. Private scan of the commit and the change: 1947 lines; 1 found, this record quoting the made-up id above.
- procs's notes: the start rule (the unit test); UnifyTerm and those above it still never ended (the integration test).

### Round 6 (clean 3): the same output again

- procs, rss, feishu and github tests 3 times: exit 0 each, 154 lines, hash `F0-71-A8-45-5C-FB`; no program of the tests left running.

Accepted again: rounds 4, 5 and 6 clean in a row.

## Release

- CI on `60fffc3`: Windows, macOS, Linux passed. Tags `rss-v0.5.0`, `feishu-v0.4.0`, `github-v0.2.0`, `procs-v0.4.1`, each pushed alone.
- rss and github: a macOS job never had a runner; rerun once each. All four released: not drafts, 5 assets each, 4 of 4 hashes as `SHA256SUMS.txt` says, the notes in place; `plugins.json` names them.
- rss's first check gave 0 of 4: each download was cut short by the network (4102080 bytes of 6758096, and so on), while GitHub's own digest of each file equals `SHA256SUMS.txt`. The check's fault: it now downloads each file until it has the size GitHub lists, and says so when it cannot. Checked again: 4 of 4.
