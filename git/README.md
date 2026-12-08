# unifyterm-git

Git in [UnifyTerm](https://github.com/newdee/unifyterm): the Git repositories under your folders as
a table, those with work left in them first: files changed and not committed, commits not pushed,
a stash, a merge or rebase half done. Each repository's details stand beside it, and its changes
open as a diff. With UnifyTerm 0.25, each repository's other branches are rows under it, a line of
numbers stands above the table, and the changes are drawn as a diff (green and red lines).

The plugin does all its work through the `git` command. It changes nothing in a repository: it
reads, and fetches only when you press `u`.

## Needs

- UnifyTerm 0.15.0 or later (tables); 0.22.0 for agents to read the table; 0.25.0 for the branches' rows, the numbers and the colored diff. `ut plugin install` needs 0.13.0.
- The `git` command.

With UnifyTerm 0.26.0 and 0.26.1, the red "Reading the repositories…" said while the first read is
not in stays after the rows come, until you leave the view; 0.26.2 takes it back.

## Install

With UnifyTerm 0.15.0 or later: `ut plugin install git`.

By hand: download the program for your system from the
[releases](https://github.com/newdee/ut-plugins/releases) and check it against `SHA256SUMS.txt`,
or build it (`cargo build --release -p unifyterm-git`); on macOS and Linux `chmod +x` it, and on
macOS remove the quarantine mark (`xattr -d com.apple.quarantine unifyterm-git-*`). Then:

```
ut plugin check -- /path/to/unifyterm-git
ut plugin add git -- /path/to/unifyterm-git
```

The settings, all optional:

```toml
[plugins.git]
command = ["/path/to/unifyterm-git"]

[plugins.git.settings]
roots = ["~/work", "D:/src"]   # the folders looked through (default: your home folder)
depth = 3                      # how many folders down a repository is looked for (0 to 8, default 3)
refresh_seconds = 30           # how often the repositories are read (10 to 3600, default 30)
locale = "zh-CN"               # over UnifyTerm's language
# git = "/usr/local/bin/git"   # the git command, else git on PATH
```

A folder holding `.git` (a folder, or a file as in a worktree) is a repository; the folders under it
are not looked into. Hidden folders and `node_modules`, `target`, `vendor`, `__pycache__`,
`AppData`, `Library` and `Applications` are never looked into, and links are not followed. At most
500 repositories are found, and 20,000 folders looked into.

## What it does

| In UnifyTerm | What the plugin does |
|---|---|
| Repositories | A table: repository (its folder under the root), branch, state (a colored tag), files changed, commits ahead of and behind the upstream, stashes, last commit. A count of nothing is left empty; ahead and behind are empty when the branch has no upstream. Filters: Unfinished (first: files changed, commits not pushed on any branch, a stash, or an operation half done), All, Not pushed, Behind. By name. It also stands in the side column. With UnifyTerm 0.32, the number of repositories beside each filter too (not the branches under them). |
| States | The most pressing names the repository: unreadable, rebasing, merging, cherry-picking, reverting, bisecting, conflicts (red, the name red too), changes (yellow, the name yellow), not pushed (blue: this branch or another), stashed (magenta), behind (cyan), clean (green; the row faint). A detached HEAD shows as `detached 1a2b3c4`, a branch with no commit as `main (no commits yet)`. |
| Branches (UnifyTerm 0.25) | Under a repository, its other local branches: in All every one (50 at most, the lately changed first); in Unfinished and Not pushed those ahead of their upstream; in Behind those behind. A branch's state: not pushed, behind, upstream gone (deleted on the remote, and pruned here), local only (no upstream), in step. `o` folds a repository, `O` all, `t` shows the rows flat. A search finds a branch by its name, under its repository. |
| Numbers (UnifyTerm 0.25) | Above the table: repositories, with changes, not pushed, behind, stashes; of every repository, whatever the filter. |
| Details | Path, branch, upstream (`origin/main (↑2 ↓0)`), last commit, staged, not staged, untracked, conflicts, stashes, the operation in progress; then `git status --short --branch` (200 lines at most) and the last 5 commits. A branch's: its upstream, its last commit, and its commits not pushed (20 at most), else its last 5. |
| `d` Changes | Opens the repository in Changes. A repository with nothing changed: said. |
| Changes | A list of the repositories with files changed. Each: what changed (`git status --short`), then the staged changes and the changes not staged, each a diff (drawn as one with UnifyTerm 0.25). A diff is read up to 512 KiB, then git is stopped and the diff is cut at the start of a file, and that is said: a commit of tens of thousands of files does not hold the view up. Untracked files are listed, not shown. |
| `w` Web page | Opens the repository's page (its `origin`, else its first remote): `git@github.com:o/r.git`, `ssh://…` and `https://…` become `https://host/o/r`; on github.com and gitlab.com at the branch. A remote that is a folder has no page: said. |
| `u` Fetch | `git fetch --all --prune` in every repository marked (or the one at the cursor), four at once, then reads them again. One that fails is named with why; the others go on. Nothing is asked: git asks no password (a remote that needs one typed fails), and ssh asks nothing on the terminal (a key with a passphrase works from ssh-agent). |
| `R` Read again | Looks through the folders again and reads every repository now. |
| Agents (UnifyTerm 0.22) | `ut mcp` gives agents a tool to read the table (names, branches, states, counts), made by UnifyTerm. They do not get the changes: a diff can hold a password. |

## How it reads Git

The folders are looked through when the plugin starts and every 5 minutes (`R` at once); the
repositories are read every 30 seconds, 8 at once, each with `git status --porcelain=v2 --branch`
and `git for-each-ref` of its branches and its stash (and `git rev-list` to count the stash, `git
log` when HEAD is detached). An operation half done is read from the repository's git folder
(`MERGE_HEAD`, `rebase-merge`, …). Each git is run with `GIT_OPTIONAL_LOCKS=0`, so it never takes the
index's lock that an editor's or an agent's git may want, and with no prompt for a password. Here,
53 repositories under one folder were read in 3.2 seconds the first time; 305 small ones in 17
seconds on Windows (the table says it is reading until the first read is in). A round that takes
long is followed by a rest four times as long, when that is longer than 30 seconds: git runs a fifth
of the time at most. A round has a minute (`R` 50 seconds); one the time runs out on leaves the
repositories it did not get to as they were read before, and the next round reads those first. A
repository never read yet keeps the table saying "Reading the repositories… (138/305)". One whose
git was given 4 seconds and did not end is unreadable, and its details say so.

UnifyTerm is told to read the table again only when something changed. In a run for agents (`ut
mcp`), the repositories are read when asked, at most every 30 seconds, for up to 8 seconds (UnifyTerm
waits 10): with many, the first answers say how many are read so far (305 here: in the third
answer), and later ones may show a few as read a round or two before.

## Tests

`cargo test -p unifyterm-git` makes real repositories with git in a folder of the test's own (in
step, changed, ahead, behind, stashed, with branches ahead and gone, a merge left with a conflict,
no remote, no commit, one under `node_modules`) and runs the plugin as UnifyTerm 0.26, 0.24 and as
`ut mcp` start it, with UnifyTerm's own client (`unifyterm-plugin` v0.26.2).
