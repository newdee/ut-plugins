The GitHub plugin for [UnifyTerm](https://github.com/newdee/unifyterm): a file it cannot read is kept, not written over.

## Fixed

- **A file of the plugin's that cannot be read is kept, not written over.** The plugin keeps what it knows in its folder (`state.json`). When one of these cannot be read as it should (damaged by a hand or by the disk; the plugin itself always writes a file whole), the plugin used to start without it and write over it at its next save, so what it held was lost. Now it is first renamed to `<name>.unreadable-<time>-<process>` beside it, and a line in UnifyTerm's log says so and where. The plugin starts without it as before. A file that cannot be opened at all for a moment (held by another program) is left where it is.
- A save that cannot be put in place (the file held by another program) no longer leaves a `.new` file beside it.

## Not changed

Everything else is as in 0.1.1.

## Needs

- UnifyTerm 0.11.0 or later; 0.13.0 for `ut plugin install`; 0.14.0 for the key Ctrl-Alt-G.
- gh, signed in (`gh auth login`).

## Install

With UnifyTerm 0.13.0 or later: `ut plugin update github`, or `ut plugin install github`.

By hand: download the program for your system and check it against `SHA256SUMS.txt`. On macOS and Linux, make it runnable (`chmod +x`); on macOS, remove the quarantine mark first: `xattr -d com.apple.quarantine <the program>`. Then:

```
ut plugin check -- /path/to/unifyterm-github-0.1.2-<target>
ut plugin add github -- /path/to/unifyterm-github-0.1.2-<target>
```

Tested: the tests pass on Windows 11 x64 here and on Windows, macOS and Linux on GitHub Actions, with UnifyTerm 0.21's own client.

Acceptance record: [`docs/acceptance-state-unreadable.md`](https://github.com/newdee/ut-plugins/blob/github-v0.1.2/docs/acceptance-state-unreadable.md).