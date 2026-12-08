The GitHub plugin for [UnifyTerm](https://github.com/newdee/unifyterm), 0.6.0: the number of runs beside each filter of the Actions table, and a demo world.

## Changed

- **Counts beside the filters** of Workflow runs (UnifyTerm 0.32): All, Failed and Running show how many rows they keep, of those a search finds (a repository that could not be read is in All and Failed).
- **A demo** in the repository: [`github/demo/`](https://github.com/newdee/ut-plugins/tree/main/github/demo) shows the plugin with made-up notifications, pull requests and runs, through the pretend `gh` of the tests. Nothing is sent to GitHub.
- Text from outside (names, titles, messages) shown on one line now shows a control character or a direction override as `�` instead of keeping it (from the shared plugin kit): such a character could move the terminal's cursor or turn the text around.
- A file the plugin keeps is written through a temporary file named for the process and the write, so two runs at once (the window's and `ut mcp`'s) never write over each other's half-written file (from the shared plugin kit).
- Tests only: the tests that count the plugin's time take turns with the other tests of their file instead of running beside them, so a busy machine no longer fails them now and then.

## Needs

- UnifyTerm 0.11.0 or later; 0.13.0 for `ut plugin install`; 0.14.0 for the key Ctrl-Alt-G; 0.15.0 for the table of runs (0.25.0 for its numbers); 0.24.0 for Markdown; 0.25.0 for a pull request's changes; 0.26.0 for the Actions timeline; 0.32.0 for the counts beside the filters.
- gh, signed in (`gh auth login`).

## Install

With UnifyTerm 0.13.0 or later: `ut plugin update github`, or `ut plugin install github`.

By hand: download the program for your system and check it against `SHA256SUMS.txt`. On macOS and Linux, make it runnable (`chmod +x`); on macOS, remove the quarantine mark first: `xattr -d com.apple.quarantine <the program>`. Then:

```
ut plugin check -- /path/to/unifyterm-github-0.6.0-<target>
ut plugin add github -- /path/to/unifyterm-github-0.6.0-<target>
```

Acceptance record: [`docs/acceptance-batch-2026-12-09.md`](https://github.com/newdee/ut-plugins/blob/github-v0.6.0/docs/acceptance-batch-2026-12-09.md).
