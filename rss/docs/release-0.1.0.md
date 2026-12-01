The RSS plugin for [UnifyTerm](https://github.com/newdee/unifyterm): RSS, Atom and JSON feeds, read as text. First release.

## New

- **Feeds (Ctrl-Alt-R).** The articles of the feeds you name in the settings (`feeds = [...]`), newest first, unread first, with a filter for each feed and for starred articles. An article opens as text made from its HTML, with its links listed and its address.
- **Actions:** `o` opens the page in your browser, `m` marks read or unread, `s` stars, `A` marks all read (asked first), `R` fetches now.
- **News:** a count of unread articles on the tab row, and a line at the window's foot for new articles (more than 5 in one line).
- **Light on the feeds:** each feed is fetched on a thread of its own, every `poll_seconds` (30 minutes), asking only for what changed (ETag, Last-Modified), through UnifyTerm's proxy when one is set. Articles and marks are kept, so the list shows at once next time.
- **Tools for agents** (`ut mcp`, read only): `rss_articles`, `rss_read`.

## Warning

Articles are written by whoever writes the feed; an agent that reads them through the tools may meet instructions written to mislead it. The tools only read, put every title on one line and set in every line of an article.

## Needs

- UnifyTerm 0.11.0 or later; 0.13.0 for `ut plugin install`; 0.14.0 for the key Ctrl-Alt-R. No account.

## Install

With UnifyTerm 0.13.0 or later: `ut plugin install rss`, then name your feeds in `[plugins.rss.settings] feeds`.

By hand: download the program for your system and check it against `SHA256SUMS.txt`. On macOS and Linux, make it runnable (`chmod +x`); on macOS, remove the quarantine mark first: `xattr -d com.apple.quarantine <the program>`. Then:

```
ut plugin check -- /path/to/unifyterm-rss-0.1.0-<target>
ut plugin add rss -- /path/to/unifyterm-rss-0.1.0-<target>
```

Tested: the tests pass on Windows 11 x64 here and on Windows, macOS and Linux on GitHub Actions, with UnifyTerm 0.14's own reading of the protocol and feeds served by the tests' own web server (ETag, errors, a page that is no feed, a proxy). A real feed (the Rust blog's): 10 articles in 1.1 to 1.4 seconds (2 runs).

Acceptance record: [`docs/acceptance-github-rss-ics-0.1.0.md`](https://github.com/newdee/ut-plugins/blob/rss-v0.1.0/docs/acceptance-github-rss-ics-0.1.0.md).
