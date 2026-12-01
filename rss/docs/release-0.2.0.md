The RSS plugin for [UnifyTerm](https://github.com/newdee/unifyterm): add and remove feeds in the window.

## New

- **`a` Add a feed.** A form: the address and a name (may be left empty: the feed's own title is its name). The plugin reads the address first, within 8 seconds, and adds it only if it is a feed. Its articles show in Unread and All at once.
- **A site's page will do.** Give a site's address, not its feed's: the plugin finds the feed the page names (`<link rel="alternate" type="application/rss+xml">`, Atom, JSON Feed) and adds that, and says which address it added.
- **Refused, with why.** Nothing is kept when an address is no web address, is a feed already there (it says whether in the settings or added here), when the name is taken, when a page names no feed, or when it cannot be read. The form stays, with what you wrote.
- **`x` Remove a feed.** A choice of the feeds added with `a`, after you confirm. Its articles, and what was read and starred of them, go too.
- Feeds added in the window are kept in the plugin's folder (`added.json`), apart from your settings: the plugin never writes your settings. A feed in the settings is removed there.
- Agents' tools (`ut mcp`) read the feeds added and removed in the window too, without starting again.

## Changed

- With no feed at all, the status line says to press `a`.
- A filter for a feed no longer there (removed while the plugin runs) shows nothing, not every article.
- A feed named, or titled, like a fixed filter (Unread, All, Starred) is named with a number after it (`All (2)`): its filter was the fixed one before, so its own could not be chosen. Such a name given in the form is refused.

## Good to know

UnifyTerm reads a plugin's filters and actions once, when it starts the plugin. So a feed added shows its own filter once the plugin starts again, and `x` is offered from the next start after the first feed is added. A notice that tells UnifyTerm to read them again is asked of UnifyTerm; this plugin will send it once UnifyTerm takes it.

## Not changed

Reading the feeds, the list, opening, `o`, `m`, `s`, `A`, `R`, the count, the news and the agents' tools are as in 0.1.1.

## Needs

- UnifyTerm 0.11.0 or later (forms); 0.13.0 for `ut plugin install`; 0.14.0 for the key Ctrl-Alt-R.

## Install

With UnifyTerm 0.13.0 or later: `ut plugin update rss`, or `ut plugin install rss`.

By hand: download the program for your system and check it against `SHA256SUMS.txt`. On macOS and Linux, make it runnable (`chmod +x`); on macOS, remove the quarantine mark first: `xattr -d com.apple.quarantine <the program>`. Then:

```
ut plugin check -- /path/to/unifyterm-rss-0.2.0-<target>
ut plugin add rss -- /path/to/unifyterm-rss-0.2.0-<target>
```

Tested: the tests pass on Windows 11 x64 here and on Windows, macOS and Linux on GitHub Actions, with UnifyTerm 0.19's own reading of the protocol and feeds served by the tests' own web server. Against a real blog: its feed added in 3.9 s (20 articles); its home page alone added in 3.4 s, the feed found in the page.

Acceptance record: [`docs/acceptance-rss-0.2.0.md`](https://github.com/newdee/ut-plugins/blob/rss-v0.2.0/docs/acceptance-rss-0.2.0.md).
