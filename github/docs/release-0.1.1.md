The GitHub plugin for [UnifyTerm](https://github.com/newdee/unifyterm): the comment key works.

## Fixed

- **Comment is on `C`** (it was `c`). UnifyTerm's inbox takes `c` itself, in every part of the view, to write something new; so in 0.1.0 `c` never commented, and UnifyTerm said "nothing new is written in this view". `C` reaches the plugin in every UnifyTerm from 0.11. Writing in the conversation's writing part (`4`, then `i`) comments as before.

## Not changed

- The lists, the other actions (`a` approves, `r` reruns, `o` opens, `R` reads GitHub now), the news and the tools are as in 0.1.0.

## Needs

- UnifyTerm 0.11.0 or later; 0.13.0 for `ut plugin install`; 0.14.0 for the key Ctrl-Alt-G.
- gh, signed in (`gh auth login`).

## Install

With UnifyTerm 0.13.0 or later: `ut plugin update github`, or `ut plugin install github`.

By hand: download the program for your system and check it against `SHA256SUMS.txt`. On macOS and Linux, make it runnable (`chmod +x`); on macOS, remove the quarantine mark first: `xattr -d com.apple.quarantine <the program>`. Then:

```
ut plugin check -- /path/to/unifyterm-github-0.1.1-<target>
ut plugin add github -- /path/to/unifyterm-github-0.1.1-<target>
```

Tested: the tests pass on Windows 11 x64 here and on Windows, macOS and Linux on GitHub Actions, with UnifyTerm 0.19's own reading of the protocol and a pretend gh. They now ask UnifyTerm's own list of the keys it takes first (`unifyterm_plugin::keys`), which found this.

Acceptance record: [`docs/acceptance-keys-0.19.md`](https://github.com/newdee/ut-plugins/blob/github-v0.1.1/docs/acceptance-keys-0.19.md).
