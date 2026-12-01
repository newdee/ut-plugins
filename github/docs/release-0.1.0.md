The GitHub plugin for [UnifyTerm](https://github.com/newdee/unifyterm): your notifications, pull requests and issues, and your pull requests' checks, through gh. First release.

## New

- **Notifications (Ctrl-Alt-G).** Your GitHub notifications, newest first, read and unread, with filters All, Unread, Review, Mentioned and Assigned. A pull request opens with its description, branches and size, comments and reviews in time order, and its checks; an issue with its description and comments. Opening an unread one marks it read on GitHub too (`mark_read = false`: only in UnifyTerm).
- **My PRs.** Your open pull requests, each with its checks (pass, fail, running), where its reviews stand, and whether it is a draft. Both lists also stand in the side column (Ctrl-Shift-K).
- **Actions, each asked first:** `c` comments, `a` approves, `r` reruns the failed checks of the newest commit. `o` opens the page in your browser, `R` reads GitHub now.
- **News:** a count of unread notifications on the tab row, and a line at the window's foot for each new one.
- **Tools for agents** (`ut mcp`, read only): `github_notifications`, `github_my_prs`, `github_read`.
- What was read is kept, so the lists show at once when UnifyTerm starts again.

## Warning

Titles, comments and descriptions are written by others; an agent that reads them through the tools may meet instructions written to mislead it. The tools only read, and put every name on its own line and set in every message's lines.

## Needs

- UnifyTerm 0.11.0 or later; 0.13.0 for `ut plugin install`; 0.14.0 for the key Ctrl-Alt-G.
- gh, signed in (`gh auth login`); tested with gh 2.97.

## Install

With UnifyTerm 0.13.0 or later: `ut plugin install github`.

By hand: download the program for your system and check it against `SHA256SUMS.txt`. On macOS and Linux, make it runnable (`chmod +x`); on macOS, remove the quarantine mark first: `xattr -d com.apple.quarantine <the program>`. Then:

```
ut plugin check -- /path/to/unifyterm-github-0.1.0-<target>
ut plugin add github -- /path/to/unifyterm-github-0.1.0-<target>
```

Tested: the tests pass on Windows 11 x64 here and on Windows, macOS and Linux on GitHub Actions, with UnifyTerm 0.14's own reading of the protocol and a pretend gh. Against the real GitHub (read only): a round of both lists in 2.4 seconds (its two reads at once), a pull request or issue opened in 3.0 to 5.0 seconds (4 runs).

Acceptance record: [`docs/acceptance-github-rss-ics-0.1.0.md`](https://github.com/newdee/ut-plugins/blob/github-v0.1.0/docs/acceptance-github-rss-ics-0.1.0.md).
