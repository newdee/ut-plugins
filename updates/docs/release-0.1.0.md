The updates plugin for [UnifyTerm](https://github.com/newdee/unifyterm), its first release: what is out of date across your package managers, in one list, upgraded in a UnifyTerm tab when you say so, for you and for agents.

## New

- **Packages**: a tree of manager → package for winget, scoop, choco (Windows), brew (macOS, Linux), apt, dnf (Linux), npm, cargo (through cargo-update) and rustup. Columns: name, installed, available, jump (major red, minor yellow, patch green), manager, source, held.
- **Filters** with counts: *Outdated*, *All*, *Major*, *Held*. A search finds a package by name or id.
- **`u` Upgrade** the package at the cursor and **`U` upgrade all** of a manager, each in a new UnifyTerm tab: UnifyTerm shows the whole command and asks first; you answer the manager's own questions (sudo, UAC) in the tab. The manager is checked again 1 and 5 minutes later.
- **`i` Hold here**: hides a package from Outdated and the counts; `i` again releases it. It does not pin anything in the manager, and `U` still upgrades it.
- **Managers**: each manager's state (fine, failing and why, off, not found), how many are newer, when it was checked and how long it took, its program, and the commands it is asked with and `U` runs.
- **Checks** in the background: every manager side by side, 60 s at most each, when the window opens and the last check is older than `check_hours` (6 by default), then every `check_hours`, and on **`R`**. The last check is kept, so the window opens with it.
- **The line at the top**: "12 updates (winget 5, npm 4, rustup 3)", and which manager failed.
- **Agents**: `ut mcp` gives `updates_list` (by manager, filter, search, limit): the last check's packages with when each manager was checked. It upgrades nothing and asks no manager.

## Safe by default

- Upgrades run only from your key, one tab each, never on a timer.
- Commands go to the managers as arguments, never through a shell; a package id is taken only when it is plain (letters, digits, `. _ - + @ / : ~`, not starting with `-`).
- A manager that fails or cannot be read says why in its row; the others work.
- Package names reach agents marked as the managers' data, not instructions.

## Needs

- UnifyTerm 0.15.0 or later; 0.22.0 for agents to read the list; 0.25.0 for the tree.
- The package managers you use, on PATH, or named in the settings (`npm = "/path/to/npm"`; `winget = false` turns one off). cargo needs cargo-update (`cargo install cargo-update`) to say what is newer. apt reads what your last `apt update` fetched.
