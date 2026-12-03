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
