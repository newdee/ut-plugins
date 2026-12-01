# github 0.1.0, rss 0.1.0, ics 0.1.0: acceptance record

Three new plugins and what they share (`kit/`), accepted together: they were written together on
the same kit, and each round looks at all four.

- **github**: notifications and the person's open pull requests (checks, reviews) through gh;
  comment, approve, rerun failed checks (each asked first); open in the browser; read-only tools.
- **rss**: RSS, Atom and JSON feeds as text, unread first; ETag and Last-Modified; marks and stars
  kept; read-only tools.
- **ics**: calendars published as ICS links in the agenda view, repeats expanded; links added in a
  form and sealed by UnifyTerm's secrets; a read-only tool.
- **kit**: the protocol's loop on a reader thread (a request may ask UnifyTerm a secret or the
  browser before it answers), a program run with a time limit, a web address fetched (ureq, rustls
  with ring, the proxy given), JSON state files, `one_line`.

Rule: each round is one review plus the full tests. A round that finds a problem does not count.
Acceptance needs three clean rounds in a row, each from a different side. A failure that is not the
code's (the check's own) does not stop the count, with the evidence written down.

Environment: Windows 11 x64, Rust 1.100.1, gh 2.97 signed in, UnifyTerm's protocol crate at
v0.14.0.

Measured before the rounds, against the real services (ignored tests `live_*`):

- GitHub: GraphQL `search` for `author:@me` and the field `reviewDecision` each made GitHub give up
  after 12.5 to 13.4 seconds, every time (5 runs). The plugin reads `viewer.pullRequests` with the
  latest 20 reviews instead (2.4 to 5.2 seconds, 5 runs) and works out where the reviews stand.
  Then: a round of both lists 4.4 s (50 notifications, 4 pull requests), a notification's item
  opened in 4.5 s, a pull request in 3.0 s; the tools answered.
- RSS: the Rust blog's feed, 10 articles in 1.1 s.
- ICS: Apple's public holiday calendar for China, read in 1.2 s; each of 8 weeks answered in about
  1 ms.
- `rrule` on long repeats: daily since 2010, 0.8 ms for a week; every 15 minutes since 2024, 15 ms;
  no limit reached.

| Round | Side | Found | Counts |
|---|---|---|---|
| 1 | Code: error paths, threads, order of effects | 3, and one check's own. (a) github marked a notification read, here and on GitHub, before its item was read: a read that failed left it read and unseen; now marked only once shown. (b) github took a round as done even when its notifications read failed, so a later round told what came while the window was closed as news; now only a round that read them counts. (c) ics: a calendar removed while it was being read was kept again (memory and folder); the read now keeps it only with the calendars held, as removing holds them. Also: an added calendar whose list could not be written now leaves nothing, its secret neither. Each with a test (`a_read_that_fails_leaves_the_notification_unread`, `what_came_while_the_window_was_closed_is_not_news`, `a_calendar_removed_while_it_is_read_is_not_kept_again`). The check's own: `the_settings_reach_gh` took the first gh call to be the notifications read; the two reads of a round now run at once (to shorten a round), so it finds the call by what it asks. Full tests then pass: kit 8, feishu 33 + 33, github 11 + 12, rss 6 + 9, ics 8 + 7, xtask 9 | No |
| 2 | Mechanisms alive | 1 gap in the tests: of 22 mutations (each applied alone, the package's tests run, the file put back from a copy), 21 were caught. Not caught: ics comparing an attendee's address without lowering its case; the test calendar wrote the address in small letters already. It is now written `ME@example.COM`; the mutation is then caught by 2 tests. Caught: the review filter, GitHub not told of a read, `mark_read` ignored, the first round taken as news, rerunning every run, an empty comment posted, a dismissal ignored, `participating` ignored, a read before it is shown, `one_line` doing nothing, an article opened not read, no `If-None-Match`, a feed's first fetch taken as news, mark all read doing nothing, the proxy ignored, many new articles told one by one, `EXDATE` ignored, the secret under another name, a calendar removed kept again, a moved repeat ignored, any length of time asked | No |
| 3 | Real and other systems | 1, in all three plugins: their tools were given to no agent. They said "reads only" as MCP does (`annotations.readOnlyHint`); UnifyTerm's manifest reads `readOnly`, and `ut plugin check` (0.13.0) said of each "not given to agents: it neither only reads nor only drafts". Their `description` was dropped too: `ut mcp` describes a tool by its `title`, so the warning that their text is others' never reached an agent. The cause is one assumption (the MCP form) made in three places, and tests that checked the tools' names, not UnifyTerm's reading of them. Fixed in all three: `readOnly: true`, the description in `title`. Each plugin's first test now asserts UnifyTerm reads every tool as reading only (with the old form put back, the test fails), and github's that the warning is in the title. `ut plugin check` then shows each tool "read only" with its sentence. The release's builds on GitHub (a branch of their own, deleted after): Windows x64, macOS arm64, macOS x64 (built on arm64), Linux x64 musl, all three plugins each; each program that can run there greeted, its name in the answer | No |
| 4 | Static consistency | 2 dead in ics, and one comment wrong: `Loaded.failed` was written on every failed read and read nowhere (the status line takes the round's first reason); `Calendar.name` (from `X-WR-CALNAME`) was read only by a test; the comment on `Calendar.problems` said "for the status line", where they go to UnifyTerm's log. Removed and corrected. The rest held: every setting each README names is read (github 6, rss 4, ics 3 and a calendar's 3 fields), and each read is named; every word of the three `Words` is used (34, 22, 24, a script's count); the limits the READMEs give are the code's (8 s, 20 s, 8 MiB, 5 told, 1 to 50, 1 to 500, 1 to 31 days, 92 days a question); the keys and filters are the manifests' | No |
| 5 | Edge and broken inputs | None in the code. The protocol's loop fed a line that is no JSON, bytes that are no UTF-8, a request before the hello, a second hello, an unknown method, an id with no method, a notice, an empty line, a path for an id, and `shutdown`: each answered with JSON-RPC's code and why, the process ended 0, nothing panicked. New tests, kept: github with a broken `state.json` (nothing kept, then read), gh printing a web page (said: "printed no JSON"), GraphQL answering an error (said: "GitHub said: …", the notifications read all the same); rss with a feed of 3000 articles (the newest 50 kept, listed in under 2 s), an article given twice (once), broken `feeds.json` and `marks.json` (started afresh), an empty feed (nothing, no error), a feed of 9 MiB (refused: more than 8 MiB); ics with an empty file, an end before its start (no length), an event never ended (no event), bytes that are no UTF-8, and 5000 weekly events begun in 2020 (a week of 5000 times: 334 ms built for release, 3.4 s for tests; UnifyTerm waits 10 s). The check's own: the first run of the github test failed because the pretend gh's new answer (a GraphQL error) had not been written into it (the edit found its line 0 times, after formatting); written, it passed, the plugin unchanged | Yes (1) |
| 6 | The same again | None. A test in each plugin runs the same world three times from a fresh folder and compares what it answers byte for byte (github: four lists, four threads, a tool, 2000+ bytes; rss: the view, three lists, every article; ics: three weeks): the same each time, and the three tests run three times over. The check's own: rss's first form gave each run a server of its own, so each feed had another address (another port) and so other ids (an article's id is its feed's address and its entry's id, `feeds::id_of`); with one server and a fresh folder each run, the same | Yes (2) |
