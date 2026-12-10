# updates: a design for the software updates plugin

## 1. What it solves

A person's machine has several package managers (winget and scoop on Windows, brew on macOS, apt
on Linux, and npm, cargo and rustup everywhere). Each knows what it installed and what is newer.
The person asks: what is out of date, across all of them, and can I update it from here?

The plugin asks each manager, in the manager's own words, shows one list, and runs an upgrade in a
UnifyTerm tab when the person asks, so the person sees and answers whatever the manager asks
(a password, a confirmation).

## 2. Managers

Found on PATH when the plugin starts, on the systems each is for. The setting of a manager's name turns it off (`"winget": false`) or names its program (a path, or a program and its arguments; then it is used on any system). scoop's setting is the PowerShell it is asked through.

| Manager | Systems | Outdated, asked as | Upgrade one / all |
|---|---|---|---|
| winget | Windows | `winget upgrade` (its table, read from the right: source, available, version, id; the rest is the name, so its words in any language and wide names do not move what is read) | `winget upgrade --id ID --exact` / `winget upgrade --all` |
| scoop | Windows | `scoop status` (PowerShell objects, as JSON) | `scoop update APP` / `scoop update *` |
| choco | Windows | `choco outdated -r` (lines `name\|installed\|available\|pinned`) | `choco upgrade NAME -y` / `choco upgrade all -y` (elevated: the tab asks) |
| brew | macOS, Linux | `brew outdated --json=v2` (formulae and casks) | `brew upgrade NAME` / `brew upgrade` |
| apt | Debian, Ubuntu | `apt list --upgradable` (after the last `apt update`; the plugin does not run `apt update` itself) | `sudo apt install --only-upgrade NAME` / `sudo apt upgrade` |
| dnf | Fedora | `dnf check-update` (exit 100 = updates) | `sudo dnf upgrade NAME` / `sudo dnf upgrade` |
| npm | all | `npm outdated -g --json` | `npm install -g NAME@latest` / one command naming all |
| cargo | all | `cargo install-update -l` (when cargo-update is installed; else not offered) | `cargo install-update NAME` / `cargo install-update -a` |
| rustup | all | `rustup check` | `rustup update TOOLCHAIN` / `rustup update` |

Each check: 60 s at most (brew and winget are slow), all managers side by side, in the background, when the window opens and the last check is older than `check_hours`, every
`check_hours` (default 6, 1 to 168) and on `R`. What was found is kept in the plugin's folder, so
the window opens with the last check and its time, and agents read it.

## 3. The window

- **View `packages`**: a tree table with details.
  - Rows: manager → package. A manager with nothing outdated shows folded, with "up to date".
  - Columns: name (grows), installed, available, manager, kind (a jump: major, minor or patch
    when both versions are `x.y.z`; else empty), source (winget's source, brew's cask mark,
    apt's suite, dnf's repository), held (pinned or ignored here).
  - Filters: Outdated (default), All (held too), Major, Held. Counts for each.
  - Details: manager, id, both versions, the jump, source, held, the command `u` runs, when
    checked. (Homepage and release notes from brew `info` / winget `show`: not in 0.1.0.)
  - Keys:
    - `u` upgrade the package at the cursor: opens a UnifyTerm tab (UnifyTerm shows the whole command and asks first)
      that runs it. The tab is the person's: they answer `sudo`, UAC, or the manager's questions.
      UnifyTerm does not tell the plugin when a tab ends: the manager is checked again 1 and 5
      minutes after, and on `R`. On Windows a `.cmd` manager (npm, scoop) runs through `cmd /c`.
    - `U` upgrade all of the manager at the cursor (in packages and in managers), the same way;
      npm's names every package. Held packages too: holding only hides one here.
    - `i` hold here: hide the package from Outdated and the counts (kept in the plugin's folder;
      `i` again to release). The plugin does not pin it in the manager, and `U` still upgrades it.
    - `R` check again.
- **View `managers`**: each manager: state (fine, failing, checking, off, not found), outdated
  count, last check, how long it took, its program. Details: the command it is asked with, the
  command `U` runs, the failure whole; not found: how to set it (cargo: install cargo-update).
- **Status line**: "12 updates (winget 5, npm 4, rustup 3)" after each check, with "· scoop
  failed" (tone wrong) when one failed; "Everything is up to date" when none.

## 4. Agents

- `updates_list {manager?, filter?, query?, limit?}`: the last check's packages, by manager,
  each with when it was checked; failed managers say why. A run for agents asks no manager: it
  reads what the window's run kept.
- No tool upgrades. An agent that wants an upgrade tells the person the command.

## 5. Bounds and safety

- Commands are run with arguments, never through a shell string. A package id is taken only
  when it is plain (letters, digits, `. _ - + @ / : ~`, not starting with `-`), so it is never
  read as an option or a shell word.
- Upgrades only from the person's key, one tab each, never on a timer.
- A manager's output that cannot be read: its row says so with the first line of what it printed;
  the others work.

## 6. How it is built

- Crate `updates` (`unifyterm-updates`): `managers.rs` holds a function a manager from its output
  to packages, tested with outputs shaped as real managers print them (made-up package names).
- Acceptance: Windows (winget, scoop, npm, rustup, cargo), macOS (brew, npm), Linux in WSL (apt,
  npm, rustup).
