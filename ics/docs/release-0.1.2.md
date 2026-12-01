The ICS calendar plugin for [UnifyTerm](https://github.com/newdee/unifyterm): a calendar added or removed shows in the filters at once.

## Changed

- **With UnifyTerm 0.20 or later, `a` and `x` change the filters at once.** A calendar added with `a` gets its filter at once, and `x` (remove) is offered at once. A calendar removed with `x` loses its filter at once, and `x` goes when none is left to remove. The plugin tells UnifyTerm with its new notice `manifest/changed`. Before, these showed only after UnifyTerm started the plugin again.
- With an older UnifyTerm, nothing changes: it passes over the notice, and the filters change when it starts the plugin again.

## Not changed

Reading the calendars, the agenda, the links kept sealed, the answers to invitations and the agents' tool are as in 0.1.1.

## Needs

- UnifyTerm 0.11.0 or later; 0.13.0 for `ut plugin install`; 0.14.0 for the key Ctrl-Alt-C; 0.20.0 for the filters changed at once.

## Install

With UnifyTerm 0.13.0 or later: `ut plugin update ics`, or `ut plugin install ics`.

By hand: download the program for your system and check it against `SHA256SUMS.txt`. On macOS and Linux, make it runnable (`chmod +x`); on macOS, remove the quarantine mark first: `xattr -d com.apple.quarantine <the program>`. Then:

```
ut plugin check -- /path/to/unifyterm-ics-0.1.2-<target>
ut plugin add ics -- /path/to/unifyterm-ics-0.1.2-<target>
```

Tested: the tests pass on Windows 11 x64 here and on Windows, macOS and Linux on GitHub Actions, with UnifyTerm 0.20's own client (which takes the notice) and its own sealed secrets, and calendars served by the tests' own web server.

Acceptance record: [`docs/acceptance-manifest-changed.md`](https://github.com/newdee/ut-plugins/blob/ics-v0.1.2/docs/acceptance-manifest-changed.md).
