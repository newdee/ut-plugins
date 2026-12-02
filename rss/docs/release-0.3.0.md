The RSS plugin for [UnifyTerm](https://github.com/newdee/unifyterm): the feeds get a view of their own, and the articles view has no writing box.

## New

- **A Sources view (UnifyTerm 0.21 or later).** It lists every feed: its address, its name, where it comes from (the settings, or added here), how its last read went (with the reason when it failed), when it was last read, and how many articles are kept. In it, UnifyTerm's own keys work: `a` adds a feed (the address is read first, and a site's page is searched for its feed, as before), `e` renames a feed added here, and `x` removes one. A feed from the settings is shown but not changed there: change the settings.
- **Renaming a feed.** A new name changes its filter at once. An empty name gives the feed's own title back. A name that another feed or a fixed filter (Unread, All, Starred) has is refused.

## Changed

- With UnifyTerm 0.21 or later, the articles view says what it is made of: a list and the article chosen. UnifyTerm then draws no writing box for it.
- With UnifyTerm 0.21 or later, the `x` remove action of the articles view is gone: removing is done in the Sources view. `a` stays in the articles view, so a feed can be added while reading.
- A refusal says why in the plugin's own words, in Chinese or English. UnifyTerm 0.21 shows it on the form as written.
- A feed whose address gives no feed is said so in the plugin's words, then the reader's reason, and the status line names its address once (before, twice).

## Not changed

With UnifyTerm 0.20 or older, the plugin is as in 0.2.1: `a` adds, `x` removes, and there is no Sources view. Feeds added in 0.2.x are kept and listed. The list, the count, the news and the agents' tools are as before.

## Needs

- UnifyTerm 0.11.0 or later (forms); 0.13.0 for `ut plugin install`; 0.14.0 for the key Ctrl-Alt-R; 0.20.0 for the filters changed at once; 0.21.0 for the Sources view and no writing box.

## Install

With UnifyTerm 0.13.0 or later: `ut plugin update rss`, or `ut plugin install rss`.

By hand: download the program for your system and check it against `SHA256SUMS.txt`. On macOS and Linux, make it runnable (`chmod +x`); on macOS, remove the quarantine mark first: `xattr -d com.apple.quarantine <the program>`. Then:

```
ut plugin check -- /path/to/unifyterm-rss-0.3.0-<target>
ut plugin add rss -- /path/to/unifyterm-rss-0.3.0-<target>
```

Tested: the tests pass on Windows 11 x64 here and on Windows, macOS and Linux on GitHub Actions, with UnifyTerm 0.21's own client and feeds served by the tests' own web server; as UnifyTerm 0.21 starts it, as 0.20 does, and as 0.14 does.

Acceptance record: [`docs/acceptance-sources-0.21.md`](https://github.com/newdee/ut-plugins/blob/rss-v0.3.0/docs/acceptance-sources-0.21.md).
