The RSS plugin for [UnifyTerm](https://github.com/newdee/unifyterm): agents read your articles and propose feeds; you take a proposal or decline it.

## New (UnifyTerm 0.22 or later)

- **Agents read the articles.** `ut mcp` gives agents `rss_read`, which UnifyTerm makes from the articles view. It lists the articles as the window does (filter Unread, All, Starred, or a feed's name; search words in a title or a feed's name), or reads one. An agent reading an article does not mark it read for you.
- **Agents never see your feeds' addresses.** The Sources view is not readable by agents, so a private feed's address (which may hold a key) stays with you.
- **Agents propose feeds.** `ut mcp` gives agents `rss_propose`. The plugin checks a proposal as it checks an add (a web address, not a feed already, the name free, not proposed already) but does not read it. It waits in the Sources view as "proposed by <agent>", and the window tells you. There, `y` opens the add form filled in (the address is read when you add it), and `n` declines. At most 50 wait.

## Changed

- With UnifyTerm 0.22 or later, the plugin's own tools (`rss_articles`, `rss_read {id}`) are not offered: UnifyTerm's `rss_read` does what both did.
- With an older UnifyTerm, the plugin's own `articles` tool still works, but its `feed` matches a feed's name only, no longer its address.

## Fixed

- A feed with no name and no title yet is named by its address's host. That name kept a user name and key written before an `@` in the address (`https://me:key@host/feed`). It is now the host and port only.

## Not changed

With UnifyTerm 0.21 or older, the plugin is as in 0.3.1. The articles, the Sources view and the kept files are as before.

## Needs

- UnifyTerm 0.11.0 or later (forms); 0.13.0 for `ut plugin install`; 0.14.0 for the key Ctrl-Alt-R; 0.20.0 for the filters changed at once; 0.21.0 for the Sources view and no writing box; 0.22.0 for agents' reading and proposals.

## Install

With UnifyTerm 0.13.0 or later: `ut plugin update rss`, or `ut plugin install rss`.

By hand: download the program for your system and check it against `SHA256SUMS.txt`. On macOS and Linux, make it runnable (`chmod +x`); on macOS, remove the quarantine mark first: `xattr -d com.apple.quarantine <the program>`. Then:

```
ut plugin check -- /path/to/unifyterm-rss-0.4.0-<target>
ut plugin add rss -- /path/to/unifyterm-rss-0.4.0-<target>
```

Tested: the tests pass on Windows 11 x64 here and on Windows, macOS and Linux on GitHub Actions, with UnifyTerm 0.22's own client (a window's run and an agents' run on the same folder) and feeds served by the tests' own web server; as UnifyTerm 0.22, 0.21, 0.20 and 0.14 start it.

Acceptance record: [`docs/acceptance-agents-0.22.md`](https://github.com/newdee/ut-plugins/blob/rss-v0.4.0/docs/acceptance-agents-0.22.md).
