# unifyterm-updates

Software updates in [UnifyTerm](https://github.com/newdee/unifyterm): what is out of date across
the machine's package managers (winget, scoop, choco, brew, apt, dnf, npm, cargo, rustup), in one
tree of manager → package. Upgrade one package, or all of a manager, in a UnifyTerm tab: you see
the manager work and answer what it asks (a password, UAC, a confirmation). Hold a package here to
keep it out of the list.

The plugin asks each manager in its own words (`winget upgrade`, `brew outdated --json=v2`,
`npm outdated -g --json`, …). It upgrades only when you press `u` or `U`, one tab each, never on a
timer, and it never pins anything in a manager.

## Needs

- UnifyTerm 0.15.0 or later (tables, tabs); 0.22.0 for agents to read the list; 0.25.0 for the
  tree. `ut plugin install` needs 0.13.0.
- The package managers you use, on PATH. Each is looked for on the systems it is for: winget,
  scoop, choco on Windows; brew on macOS and Linux; apt, dnf on Linux; npm, cargo, rustup
  everywhere. cargo says what is newer through [cargo-update](https://github.com/nabijaczleweli/cargo-update)
  (`cargo install cargo-update`); without it cargo is not asked. apt reads what the last
  `apt update` fetched: the plugin does not run `apt update`.

## Install

With UnifyTerm 0.15.0 or later: `ut plugin install updates`.

By hand: download the program for your system from the
[releases](https://github.com/newdee/ut-plugins/releases) and check it against `SHA256SUMS.txt`,
or build it (`cargo build --release -p unifyterm-updates`); on macOS and Linux `chmod +x` it, and
on macOS remove the quarantine mark (`xattr -d com.apple.quarantine unifyterm-updates-*`). Then:

```
ut plugin check -- /path/to/unifyterm-updates
ut plugin add updates -- /path/to/unifyterm-updates
```

The settings, all optional:

```toml
[plugins.updates.settings]
check_hours = 6            # how often every manager is asked (1 to 168, default 6)
winget = false             # a manager's name: false turns it off,
npm = "/opt/node/bin/npm"  # or names its program (a path, or a program and its arguments)
# scoop = "pwsh"           # scoop's setting is the PowerShell it is asked through
locale = "zh-CN"           # over UnifyTerm's language
```

## What it does

| In UnifyTerm | What the plugin does |
|---|---|
| Packages | A tree: each manager found, then its packages with a newer version. Columns: name, installed, available, jump (major red, minor yellow, patch green, when both versions are numbers), manager, source (winget's source, brew's cask mark, apt's suite), held. A manager with nothing newer says "up to date"; one that failed says so with the first line it printed, and the others work. Filters: Outdated (not held), All, Major, Held, with their counts. A search finds a package by name or id. |
| Details | Manager, id, both versions, the jump, source, the command `u` runs, when it was checked. On a manager: the command it is asked with, the command `U` runs, a failure whole. |
| `u` | Upgrades the package at the cursor in a new tab (UnifyTerm shows the whole command and asks first). The manager is checked again 1 and 5 minutes later; `R` checks at once. |
| `U` | Upgrades everything the manager at the cursor has newer, the same way, held ones too (npm: one `npm install -g` naming each package). |
| `i` | Holds the package here: out of Outdated and the counts, kept in the plugin's folder; `i` again releases it. Holding only hides it here: `U` still upgrades it with the rest (most managers' "upgrade all" cannot leave one out). |
| `R` | Asks every manager again. |
| Managers | Each manager: fine, failing, checking, off (in the settings), or not found; how many packages are newer, when it was checked, how long it took, its program. |
| The line at the top | "12 updates (winget 5, npm 4, rustup 3)", with "· scoop failed" when one failed. |
| Checks | All managers side by side, each 60 s at most, in the background: when the window opens and the last check is older than `check_hours`, then every `check_hours`. What was found is kept in the plugin's folder, so the window opens with the last check. |
| Agents | `updates_list` (filter, manager, query, limit): the last check's packages, by manager, with when each was checked. Agents read only: no tool upgrades, and a run for agents asks no manager. |

Package names come from the managers, as their makers wrote them: an agent is told they are data,
not instructions. A package id is taken only when it is plain (letters, digits, `. _ - + @ / : ~`,
not starting with `-`), so it is never read as an option or a shell word in a command.
