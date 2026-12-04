The GitHub plugin for [UnifyTerm](https://github.com/newdee/unifyterm): a pull request's changes, drawn as a diff.

## New (UnifyTerm 0.25 or later)

- **A pull request's thread ends with its changes** (`format: "diff"`), as `gh pr diff` gives them: added lines green, removed lines red, each file's head in bold, the line numbers beside them.
- **The thread does not wait for them.** `gh pr diff` took 3.8 to 9.0 seconds in 5 reads here, longer than the rest of the thread. The thread opens as fast as before with "Reading the changes…", and fills in by itself when they are in, your place in it kept.
- **Read once a commit.** The changes are kept for the pull request's newest commit (the 16 pull requests opened last): opening it again, from Notifications or My PRs, reads them no more until a new commit comes.
- **Long changes are cut where a file starts**, at 512 KiB: no file is shown in part. A line after them says how many files are shown and links to all of them on GitHub.
- **Changes GitHub will not give** (more than 300 files or 20,000 lines): the thread says why, and the next time it is opened they are asked again.

## Not changed

- Issues have no changes.
- Agents read pull requests as before (the `read` tool gives no diff).
- With UnifyTerm 0.24 or older: no changes, nothing more read; the thread is as in 0.2.0.

## Needs

- UnifyTerm 0.11.0 or later; 0.13.0 for `ut plugin install`; 0.14.0 for the key Ctrl-Alt-G; 0.24.0 for Markdown; 0.25.0 for a pull request's changes.
- gh, signed in (`gh auth login`).

## Install

With UnifyTerm 0.13.0 or later: `ut plugin update github`, or `ut plugin install github`.

By hand: download the program for your system and check it against `SHA256SUMS.txt`. On macOS and Linux, make it runnable (`chmod +x`); on macOS, remove the quarantine mark first: `xattr -d com.apple.quarantine <the program>`. Then:

```
ut plugin check -- /path/to/unifyterm-github-0.3.0-<target>
ut plugin add github -- /path/to/unifyterm-github-0.3.0-<target>
```

Tested: the tests pass on Windows 11 x64 here and on Windows, macOS and Linux on GitHub Actions, with UnifyTerm 0.25's own client and a pretend gh; as UnifyTerm 0.25, 0.24 and 0.14 start it. Read live with gh 2.97 from a public pull request of 39 files.

Acceptance record: [`docs/acceptance-github-diff-0.25.md`](https://github.com/newdee/ut-plugins/blob/github-v0.3.0/docs/acceptance-github-diff-0.25.md).
