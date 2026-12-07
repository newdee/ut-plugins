# Acceptance: each plugin's catalog entry in Chinese

UnifyTerm 0.31.0 reads `translations` in a plugin's entry of `plugins.json` (by language tag, a
`title`, a `description` or both; each looked up on its own: the exact tag, the language, another
region of it, then the English) and gives plugins a `locale` that follows its setting
`language.shown` (message #267). The person decided (2026-12-07): every plugin's Chinese reaches
`plugins.json` now, not at each plugin's next release.

The design:

- A plugin owns its entry: the English in `[package.metadata.ut-plugin]` of its `Cargo.toml`, the
  translations beside it in `[package.metadata.ut-plugin.translations.<tag>]`. The plugin's words
  at run time (`words.rs`, by `locale`) stay apart: the entry is read before any plugin runs.
- `cargo xtask catalog` (a release) writes the plugin's translations into its entry;
  `cargo xtask check` (before a release) refuses a plugin without a Chinese title and description.
- `cargo xtask translations` puts every plugin's translations into its entry and changes nothing
  else (versions, programs, the English of the last release): for the Chinese now, and for a
  changed translation without a release.
- The Chinese titles are the plugins' own Chinese names where they have one (飞书, 进程, MCP
  服务管理; `ICS 日历` for "ICS calendar"); the descriptions are the English ones in Chinese.

Three clean rounds in a row are needed; a problem found in the work starts the count again.

## Round 1 (2026-12-07): review of the change, and the tests. Found: not counted

- Tests: fmt 0; clippy (workspace, all features) 0; the workspace 21 suites, 379 passed, 0
  failed. `cargo xtask check` for each plugin at its version on main (docker 0.6.0, feishu 0.4.0,
  git 0.1.1, github 0.5.0, ics 0.3.0, procs 0.7.1, rss 0.5.0, tailscale 0.1.0, mcp 0.1.0): 9
  passed. `cargo xtask translations` on main's `plugins.json`: 9 entries, 54 lines added, 0
  removed or changed.
- **Found in review, in the change:**
  1. `Translation` refused fields it did not know, also when reading `plugins.json`: one field a
     later UnifyTerm adds to an entry's translations would stop every release (the catalog no
     longer read). Entries keep what they do not know (`rest`); now translations do too, and
     only a plugin's `Cargo.toml` is held to the two fields (a field misspelt is refused there).
  2. `zh-TW` and `zh-tw` were both taken: language tags are the same in any case; now refused
     ("are one language").
  3. A blank line missing between two functions.
- **Found by mutations** (13, each breaking one check; xtask's tests on each): 12 killed. A
  misspelt field (`tittle`) was refused by the "neither a title nor a description" check as well,
  so the check for misspelt fields was not tested on its own: survived (X5). The test now has a
  right field beside a misspelt one (`descripton`); X5 killed.
- After: xtask 13 passed; clippy 0. The command twice on its own output: the same bytes (SHA-256
  equal), nothing else in the tree changed.
