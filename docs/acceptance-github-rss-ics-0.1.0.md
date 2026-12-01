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
