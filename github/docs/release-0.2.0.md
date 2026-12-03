The GitHub plugin for [UnifyTerm](https://github.com/newdee/unifyterm): descriptions, comments and reviews show their Markdown.

## New (UnifyTerm 0.24 or later)

- **A pull request's or issue's description, comments and reviews show as Markdown** (`format: "markdown"`), as GitHub keeps them: headings, lists, code blocks, links, tables. The line above the description (state, branches, size) is written so nothing in it is read as a mark, and the pull request's address is a link. A review's verdict shows in bold (**approved**).
- The checks stay a list, one line each.

## Not changed

- Agents read pull requests and issues as text, as before.
- With UnifyTerm 0.23 or older, everything shows as text, as before.

## Needs

- UnifyTerm 0.11.0 or later; 0.13.0 for `ut plugin install`; 0.14.0 for the key Ctrl-Alt-G; 0.24.0 for Markdown.
- gh, signed in (`gh auth login`).

## Install

With UnifyTerm 0.13.0 or later: `ut plugin update github`, or `ut plugin install github`.

By hand: download the program for your system and check it against `SHA256SUMS.txt`. On macOS and Linux, make it runnable (`chmod +x`); on macOS, remove the quarantine mark first: `xattr -d com.apple.quarantine <the program>`. Then:

```
ut plugin check -- /path/to/unifyterm-github-0.2.0-<target>
ut plugin add github -- /path/to/unifyterm-github-0.2.0-<target>
```

Tested: the tests pass on Windows 11 x64 here and on Windows, macOS and Linux on GitHub Actions, with UnifyTerm 0.24's own client and a pretend gh; as UnifyTerm 0.24 and 0.14 start it.

Acceptance record: [`docs/acceptance-formats-0.24.md`](https://github.com/newdee/ut-plugins/blob/github-v0.2.0/docs/acceptance-formats-0.24.md).
