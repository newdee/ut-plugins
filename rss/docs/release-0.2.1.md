The RSS plugin for [UnifyTerm](https://github.com/newdee/unifyterm): a feed added or removed shows in the filters at once.

## Changed

- **With UnifyTerm 0.20 or later, `a` and `x` change the filters at once.** A feed added with `a` gets its own filter at once, and `x` (remove) is offered at once. A feed removed with `x` loses its filter at once, and `x` goes when none is left to remove. The plugin tells UnifyTerm with its new notice `manifest/changed`. The note after adding or removing no longer says "once the plugin starts again".
- With an older UnifyTerm, nothing changes: it passes over the notice, and the note still says the filter changes when the plugin starts again.

## Not changed

Adding (the address read first, a page's feed found), removing, the list, the count, the news and the agents' tools are as in 0.2.0.

## Needs

- UnifyTerm 0.11.0 or later (forms); 0.13.0 for `ut plugin install`; 0.14.0 for the key Ctrl-Alt-R; 0.20.0 for the filters changed at once.

## Install

With UnifyTerm 0.13.0 or later: `ut plugin update rss`, or `ut plugin install rss`.

By hand: download the program for your system and check it against `SHA256SUMS.txt`. On macOS and Linux, make it runnable (`chmod +x`); on macOS, remove the quarantine mark first: `xattr -d com.apple.quarantine <the program>`. Then:

```
ut plugin check -- /path/to/unifyterm-rss-0.2.1-<target>
ut plugin add rss -- /path/to/unifyterm-rss-0.2.1-<target>
```

Tested: the tests pass on Windows 11 x64 here and on Windows, macOS and Linux on GitHub Actions, with UnifyTerm 0.20's own client (which takes the notice) and feeds served by the tests' own web server; as UnifyTerm 0.20 starts it, and as 0.14 does.

Acceptance record: [`docs/acceptance-manifest-changed.md`](https://github.com/newdee/ut-plugins/blob/rss-v0.2.1/docs/acceptance-manifest-changed.md).
