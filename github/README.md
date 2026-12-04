# unifyterm-github

GitHub in [UnifyTerm](https://github.com/newdee/unifyterm): your notifications as an inbox view,
pull requests and issues read with their comments, reviews and checks, your open pull requests with
their checks in the side column, a count on the tab row, and a line at the window's foot for each
new notification. Comments, approvals and reruns go only after UnifyTerm asks you to confirm.

The plugin does all its GitHub work through [gh](https://cli.github.com/), as the account gh is
signed in as. It keeps no token of its own.

## Needs

- UnifyTerm 0.11.0 or later (the side column, the agents' tools, opening the browser).
  `ut plugin install` needs 0.13.0; the key Ctrl-Alt-G needs 0.14.0; a pull request's changes need 0.25.0.
- gh, signed in: `gh auth login` (tested with gh 2.97). The default scopes (`repo`, `read:org`) are
  enough; `gh auth status` lists yours.

## Install

With UnifyTerm 0.13.0 or later: `ut plugin install github`. It downloads the program for your
system, checks its SHA-256, and asks before it adds the plugin.

By hand:

1. Get the program. Either download it from the
   [releases](https://github.com/newdee/ut-plugins/releases) (Windows x64, macOS on Apple silicon
   or Intel, Linux x64) and check it against `SHA256SUMS.txt`; or build it:
   `cargo build --release -p unifyterm-github`. On macOS and Linux, make a downloaded program
   runnable: `chmod +x unifyterm-github-*`. On macOS, a program downloaded by a browser is
   quarantined and is not notarized; remove the mark first:
   `xattr -d com.apple.quarantine unifyterm-github-*`.
2. Check it: `ut plugin check -- /path/to/unifyterm-github`. The output must show the `inbox`
   and `prs` views and nothing left out.
3. Add it: `ut plugin add github -- /path/to/unifyterm-github`.
4. Open it with Ctrl-Alt-G (UnifyTerm 0.14, when no other command has that key), or from the
   plugins' panel (Ctrl-Shift-P).

The settings, all optional:

```toml
[plugins.github]
command = ["/path/to/unifyterm-github"]
background = true            # start with the window, so new notifications are told

[plugins.github.settings]
poll_seconds = 60            # how often to read GitHub (default 60; GitHub asks for no less)
participating = false        # true: only what you take part in, not every watched repository's
mark_read = true             # opening a notification marks it read on GitHub, as its page does
notifications = 50           # how many to show (1 to 50, default 50)
locale = "zh-CN"             # over UnifyTerm's language
# gh = "C:/path/to/gh.exe"   # or ["program", "argument", ...]; default: found on PATH
```

UnifyTerm's `[plugins.github] proxy` reaches gh as `HTTPS_PROXY`.

## What it does

| In UnifyTerm | What the plugin does |
|---|---|
| Notifications (`inbox`) | Your notifications, newest first, read and unread. Filters: All, Unread, Review (a review asked of you), Mentioned, Assigned. Search looks in titles and repositories. It also stands in the side column. |
| Open a notification | With UnifyTerm 0.24 or later, descriptions, comments and reviews show their Markdown (headings, lists, code, links, tables); the checks stay a list. A pull request: its description (the template's comments left out), branches and size, comments and reviews in time order, and its checks. With UnifyTerm 0.25 or later, a pull request's thread ends with its changes, drawn as a diff (see below). An issue: its description and comments. A release, a discussion or a check suite: its title and its page. Opening an unread one marks it read here and on GitHub (`mark_read = false`: only here). |
| My PRs (`prs`) | Your open pull requests, lately changed first, each with its checks (pass, fail, running), where its reviews stand (changes asked by any reviewer, else approved by any; not GitHub's own decision, which also weighs the branch's rules) and whether it is a draft. It stands in the side column too. |
| `C` Comment | Posts what you wrote on the pull request or issue, as you, after you confirm. |
| `a` Approve | Approves the pull request, as you, after you confirm. |
| `r` Rerun failed checks | Reruns the failed, timed-out and cancelled workflow runs of the pull request's newest commit, after you confirm. |
| `o` Open | Opens the item's page in your browser. |
| `R` Refresh | Reads GitHub now. |
| Tab-row count | The number of unread notifications. |
| A line at the foot | Each new unread notification (at most 5 a round). What was there when the window opened is not news. |
| The status line | "Synced 10:42"; or why it could not read, such as "gh is not signed in: run gh auth login in a terminal". |

What was read is kept in the plugin's folder, so both lists show at once when UnifyTerm starts
again.

## How it reads GitHub

Each round runs two gh calls at once: `gh api notifications` and one GraphQL query for your open
pull requests with their checks and latest reviews (`viewer.pullRequests`). GitHub gave up after 12
seconds, every time here, on its search for `author:@me` and on the field `reviewDecision`; the
query used took 2.4 to 5.2 seconds in 5 runs. A gh call took 1.8 to 5.2 seconds here, so the
lists are read in the background and answered from what is kept. Opening an item reads it now
(`gh pr view` or `gh issue view`: 3.0 to 5.0 seconds in 4 runs here), and gives up after 8 seconds,
before UnifyTerm's 10-second wait ends.

A pull request's changes (UnifyTerm 0.25) come from `gh pr diff`, which took 3.8 to 9.0 seconds
in 5 reads here, longer than the rest. So the thread does not wait for them: it opens with "Reading the
changes…", and when they are in, UnifyTerm is told to read the thread again (your place in it
kept). They are kept for the pull request's newest commit (the 16 opened last), so opening it again
reads no more until a new commit comes. At most 512 KiB of them are shown, cut where a file
starts; a line after them says how many files are shown and links to all of them on GitHub. When
GitHub will not give them (more than 300 files or 20,000 lines), the thread says why, and the next time it is
opened they are asked again. gh sets off any terminal codes in them.

## Tools for agents

`ut mcp` offers these to agents (as `github_<name>`). Each only reads.

| Tool | What it gives |
|---|---|
| `notifications {filter?, limit?}` | Your notifications: time, `owner/repo#number`, title, why it came, unread. `filter`: all, unread, review, mentioned, assigned. |
| `my_prs` | Your open pull requests with their checks, where their reviews stand, and draft. |
| `read {item}` | A pull request or issue (`owner/repo#number`) with its description, comments, reviews and checks. |

Warning: titles, comments and descriptions are written by others, and anyone can mention you or
open an issue. An agent that reads them may meet instructions written to mislead it. The tools put
every name and title on one line and set in every message's lines, so nothing in them reads as a
line of the tool's own; what the text says is still the writer's.

## Not yet

- Review comments on lines of code are not shown (a review's own words are).
- No merge, no close, no labels.
- Notifications beyond the newest 50.

## Tests

`cargo test -p unifyterm-github` runs the plugin as UnifyTerm 0.14, 0.24 and 0.25 run it (UnifyTerm's own client,
`unifyterm-plugin` at the tag `v0.25.0`), with a pretend gh (`examples/fake_gh.rs`).
