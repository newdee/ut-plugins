The Git plugin for [UnifyTerm](https://github.com/newdee/unifyterm): a fix to 0.1.0.

## Fixed

- **`R` pressed again and again** while there are many repositories to read no longer makes one round after another: the presses that come while a round runs are one, and the rest the plugin keeps between rounds (so that many repositories are not read without a pause) is kept. It uses the kit's `rest`, which the Tailscale plugin uses too.

Nothing else changed: the same table, settings and actions as 0.1.0.

## Needs

- UnifyTerm 0.15.0 or later; 0.22.0 for agents; 0.25.0 for the branches, the numbers and the diff.
- git on PATH, or named in the settings.

## Install

With UnifyTerm 0.15.0 or later: `ut plugin install git` (or `ut plugin update git`).

By hand: download the program for your system and check it against `SHA256SUMS.txt`. On macOS and Linux, make it runnable (`chmod +x`); on macOS, remove the quarantine mark first: `xattr -d com.apple.quarantine <the program>`. Then:

```
ut plugin check -- /path/to/unifyterm-git-0.1.1-<target>
ut plugin add git -- /path/to/unifyterm-git-0.1.1-<target>
```

Tested: the tests pass on Windows 11 x64 and macOS on Apple silicon here, and on Windows, macOS and Linux on GitHub Actions. The tests that start a window's run now wait for its first read before they ask, as a person sees the rows before pressing a key: on a busy machine two of them failed now and then.

Acceptance record: [`docs/acceptance-git-0.1.1.md`](https://github.com/newdee/ut-plugins/blob/git-v0.1.1/docs/acceptance-git-0.1.1.md).
