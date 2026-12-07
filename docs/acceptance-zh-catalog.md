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

## Round 2 (2026-12-07): the mechanism, end to end, as UnifyTerm reads it. Clean: count 1

- A release's path on a copy of main's `plugins.json` with a made-up program:
  `cargo xtask catalog --tag rss-v0.5.0` wrote rss's entry with its Chinese (title "RSS", the
  description); the other 8 entries got none (only `translations` adds them). rss without its
  `[…translations.zh]`: `cargo xtask check --tag rss-v0.5.0` refused ("needs a title and a
  description"); put back after.
- **Read by UnifyTerm 0.31's own reader** (`unifyterm_plugin::source::catalog` from its source at
  296033a, in a throwaway program in the temporary folder): for `zh-CN`, `zh-TW` and `zh`, all 9
  plugins in Chinese (27 of 27 titles and descriptions); for `en-US`, all 9 in English.
- **Read by UnifyTerm 0.30's reader** (tag v0.30.0, before translations): the 9 plugins, their
  versions and English titles, nothing refused. No reader of the 15 versions in the cargo cache
  refuses unknown fields (`deny_unknown_fields`: 0 in each `source.rs`).
- Tests: xtask 13 passed; `cargo xtask check` for the 9 plugins at their versions: 9 passed. No
  problem found.
## Round 3 (2026-12-07): static consistency, privacy, and the Chinese against the English. Clean: count 2

- Privacy scan of the 13 files the branch changes and its commit messages: 0 hits.
- Each plugin's Chinese description against its English one: the same UnifyTerm versions named
  in the same order (docker and procs 0.15, 0.16, 0.25, 0.26; github 0.26; the other 6 none),
  and each program, service and format the English names is in the Chinese (docker, lark-cli,
  git, gh, tailscale, Compose, ICS, RSS, Atom, JSON, Claude Code, Codex, Cursor, Google, Outlook,
  iCloud, ping, SSH, diff, stash). My check first said `gh` was missing in 5: its pattern `gh\b`
  matched the end of "through"; with `\bgh\b`, only github's English and Chinese have it. Only
  that name was checked again. mcp's says two tools that read: main's mcp is 0.1.0 (0.2.0 brings
  its own, with calls).
- The claims against the code: the README ("also in Chinese", "an older one passes over them",
  `check` "refuses a plugin without its Chinese title and description", `translations` "changes
  nothing else") and xtask's own comment: each held by a test or by round 2's reading. Every new
  item is read: `LANGUAGES_NEEDED` (by `check` and `translations`), `Translation::rest` (written
  back; refused from a `Cargo.toml`).
- Known and left: the Chinese is Simplified; UnifyTerm shows it for `zh-TW` too (another region of
  the language) until a `zh-TW` is written.
- No problem found.
## Round 4 (2026-12-07): other systems, and the same bytes. Clean: count 3, accepted

- CI on the pull request (#1, run 47809693825, Rust 1.100.1, the workspace's fmt, clippy and
  tests): macOS passed (4 min 20 s), Ubuntu passed (2 min 56 s), Windows passed (3 min 53 s).
- `cargo xtask translations` three times more on the committed `plugins.json`: the same SHA-256
  before and after, `git diff` empty.
- No problem found. Three clean rounds in a row (2, 3, 4): accepted.