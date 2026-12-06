The Git plugin for [UnifyTerm](https://github.com/newdee/unifyterm), its first release: the Git repositories under your folders, those with work left in them first.

## New

- **Repositories**: a table of the Git repositories under your folders (your home folder, or the settings' `roots`, 3 folders down): branch, state, files changed, commits ahead and behind, stashes, last commit. The first filter, Unfinished, shows those with files changed, commits not pushed (on any branch), a stash, or a merge or rebase half done; then All, Not pushed, Behind. It also stands in the side column.
- **States** by what presses most: conflicts and an operation half done red, changes yellow, not pushed blue, stashed magenta, behind cyan, clean green.
- **Details** beside a row: upstream with ahead and behind, last commit, files staged, not staged, untracked, then `git status --short` and the last commits.
- **`d` opens the changes**: what changed, then the staged and the unstaged diff. A diff is read up to 512 KiB and cut at a file's start.
- **`w` opens the web page** of the repository (on GitHub and GitLab at the branch); **`u` fetches** the repositories marked; **`R` reads again**.
- **With UnifyTerm 0.25**: each repository's other branches are rows under it (not pushed, behind, upstream gone, local only), a line of numbers stands above the table, and the changes are drawn as a diff.
- **Agents** (`ut mcp`, UnifyTerm 0.22) may read the table; not the changes.

It changes nothing in a repository: git is run so that it takes no lock an editor's or an agent's git may want, and never asks for a password; a fetch asks nothing on the terminal.

**Many repositories**: they are read 8 at once in the background, every 30 seconds, with a longer rest after a long round (git runs a fifth of the time at most). A round the time runs out on keeps the repositories it did not reach as read before, and the next reads them first; until every one is read once, the table says how many are ("Reading the repositories… (138/305)"). Here: 53 repositories in 3.2 seconds; 305 small ones in 17 seconds on Windows, 2.7 on a Mac.

## Needs

- UnifyTerm 0.15.0 or later; 0.25.0 for the branches, the numbers and the colored diff.
- git.

## Install

With UnifyTerm 0.15.0 or later: `ut plugin install git`.

By hand: download the program for your system and check it against `SHA256SUMS.txt`. On macOS and Linux, make it runnable (`chmod +x`); on macOS, remove the quarantine mark first: `xattr -d com.apple.quarantine <the program>`. Then:

```
ut plugin check -- /path/to/unifyterm-git-0.1.0-<target>
ut plugin add git -- /path/to/unifyterm-git-0.1.0-<target>
```

Tested: the tests pass on Windows 11 x64 and macOS on Apple silicon here, and on Windows, macOS and Linux on GitHub Actions, over real repositories made with git, with UnifyTerm 0.26.2's own client; as UnifyTerm 0.26, 0.24, 0.21 and `ut mcp` start it, and with a git made slow. Read here over 53 real repositories.

Acceptance record: [`docs/acceptance-git-0.1.0.md`](https://github.com/newdee/ut-plugins/blob/git-v0.1.0/docs/acceptance-git-0.1.0.md).
