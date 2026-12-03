The RSS plugin for [UnifyTerm](https://github.com/newdee/unifyterm): an article shows as its feed wrote it.

## New (UnifyTerm 0.24 or later)

- **An article shows its headings, lists, tables, links and pictures.** The plugin gives UnifyTerm the article's HTML as the feed gave it (`format: "html"`), with the article's address to complete its relative links and pictures. UnifyTerm keeps only what is safe (no scripts, no styles; links only http, https and mailto) and fetches pictures over https. The article's address is still its last line.
- An article longer than 128 KiB of HTML shows as its text, as before: the plugin keeps the feeds whole in one file, written each round.

## Not changed

- Agents read an article as text, as before (UnifyTerm gives `rss_read` its text and full links, never the tags).
- With UnifyTerm 0.23 or older, an article shows as its text, as before.
- Articles kept before this version have no HTML yet: they show as their text until the feed is read again whole.

## Needs

- UnifyTerm 0.11.0 or later (forms); 0.13.0 for `ut plugin install`; 0.14.0 for the key Ctrl-Alt-R; 0.20.0 for the filters changed at once; 0.21.0 for the Sources view and no writing box; 0.22.0 for agents' reading and proposals; 0.24.0 for articles as their feeds wrote them.

## Install

With UnifyTerm 0.13.0 or later: `ut plugin update rss`, or `ut plugin install rss`.

By hand: download the program for your system and check it against `SHA256SUMS.txt`. On macOS and Linux, make it runnable (`chmod +x`); on macOS, remove the quarantine mark first: `xattr -d com.apple.quarantine <the program>`. Then:

```
ut plugin check -- /path/to/unifyterm-rss-0.5.0-<target>
ut plugin add rss -- /path/to/unifyterm-rss-0.5.0-<target>
```

Tested: the tests pass on Windows 11 x64 here and on Windows, macOS and Linux on GitHub Actions, with UnifyTerm 0.24's own client and feeds served by the tests' own web server; as UnifyTerm 0.24, 0.23, 0.22, 0.21, 0.20 and 0.14 start it.

Acceptance record: [`docs/acceptance-formats-0.24.md`](https://github.com/newdee/ut-plugins/blob/rss-v0.5.0/docs/acceptance-formats-0.24.md).
