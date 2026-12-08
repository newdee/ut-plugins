The Git plugin for [UnifyTerm](https://github.com/newdee/unifyterm), 0.2.0: the number of repositories beside each filter, and a steadier test.

## Changed

- **Counts beside the filters** (UnifyTerm 0.32): Unfinished, All, Not pushed and Behind show how many repositories they keep, of those a search finds (the branches under a repository are not counted).
- A remote whose name looks like an option (a repository's config is anyone's) is read as a name: `git remote get-url -- <name>`. Before, `w` on such a repository found no web page.
- Text from outside (names, titles, messages) shown on one line now shows a control character or a direction override as `�` instead of keeping it (from the shared plugin kit): such a character could move the terminal's cursor or turn the text around.
- Tests only: the two tests that count a round's time take turns with the others, and the pretend slow git pauses 4 s (was 5 s), the most room in an answer of 8 s. They failed now and then on a busy machine; now 8 of 8 alone and 3 of 3 in the whole suite.

## Needs

- UnifyTerm 0.15.0 or later; 0.22.0 for agents; 0.25.0 for the branches, the numbers and the diff; 0.32.0 for the counts beside the filters.
- git on PATH, or named in the settings.

## Install

With UnifyTerm 0.15.0 or later: `ut plugin install git` (or `ut plugin update git`).

By hand: download the program for your system and check it against `SHA256SUMS.txt`. On macOS and Linux, make it runnable (`chmod +x`); on macOS, remove the quarantine mark first: `xattr -d com.apple.quarantine <the program>`. Then:

```
ut plugin check -- /path/to/unifyterm-git-0.2.0-<target>
ut plugin add git -- /path/to/unifyterm-git-0.2.0-<target>
```

Acceptance record: [`docs/acceptance-batch-2026-12-09.md`](https://github.com/newdee/ut-plugins/blob/git-v0.2.0/docs/acceptance-batch-2026-12-09.md).
