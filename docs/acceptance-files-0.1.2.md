# Acceptance: files 0.1.2

What changed: with UnifyTerm 0.36 or later, action `up_h` (key `h`, on the view, Files only)
goes up a folder beside `-`; older hosts are not offered it. `icons = "auto"` is the new
default: Nerd Font icons when the window says `host.nerdFont: true` (UnifyTerm 0.36, from the
font's glyphs), emoji otherwise; `"emoji"` and `"nerd"` still choose, a wrong value is said and
read as `"auto"`. The kit reads `host.nerdFont` into `Hello.nerd_font` (only JSON `true` counts).
The test client from v0.35.0 to v0.36.0.

The user's decisions (2026-12-08): `h` goes up a folder in Files ("H 这个按键其实基本上没有什么用");
all plugin text in UnifyTerm's font (UnifyTerm's change); UnifyTerm tells plugins whether its
font draws Nerd icons, files picks with `auto` ("按做法1").

Each round: a review from one angle, and the tests (fmt, clippy, xtask check, the workspace on
Windows, and Linux or macOS). A fault in the code or the documents starts the count again; a
fault in a test or the machine does not, with the evidence written down.

## Before the rounds

- With the v0.36.0 client, UnifyTerm's own key check (`keys::taken_in`) found one clash:
  `action up_h: h is taken in view files (table), in the list of views: view before`. An action
  `on: view` is also pressed on the row of views, where `h` is UnifyTerm's. Kept, on purpose:
  `on: item` would clear it, but an empty folder has no row, and `h` would not go up from it.
  The test now expects exactly that one clash; README, release notes and the code comment say
  it. `ut plugin check` of the released ut 0.36.0 (Windows zip, SHA-256 checked) on the plugin
  lists the same single line, and "font     host.nerdFont: told by the window, from its font's
  glyphs (not by ut)".
- New integration test with the 0.36 client sending `host.nerdFont`: 11 cases (not set, `auto`,
  `" auto "`, `emoji`, `nerd`, `fancy`; nerdFont true, false, not sent).
- Review of the whole diff against main found the code comment on `up_h` silent on why it is on
  the view; added (59fb053) before round 1.

## Round 1: mechanism alive, Windows (clean, 1 of 3)

Review angle: does each new input change the output? Four mutations, each one regex match
(count printed), the file put back after (checked):

| Mutation | Test that failed |
|---|---|
| `host_at_least(0, 36)` replaced by `true` (h offered to every host) | `h_goes_up_a_folder_on_unifyterm_0_36_and_is_not_offered_before` |
| `auto` ignores the font (`if false`) | `icons_follow_unifyterm_s_font_unless_the_settings_say_which` |
| kit: any `host.nerdFont` counts (`.is_some()`) | the same (nerdFont false shown as Nerd) |
| a wrong `icons` value falls back to emoji, not `auto` | the same (`fancy` with nerdFont true) |

Tests: fmt clean; clippy `--workspace --all-targets -D warnings` clean; `xtask check --tag
files-v0.1.2` passes. Windows workspace `--no-fail-fast`: every crate passes but git's plugin
test, 1 of 8 failed (`a_round_the_time_runs_out_on_is_made_up_by_the_next`; files 37 + 41, kit 36).

Not the code, with evidence: the failure shows repositories read as `unreadable` (git status
past the test's time limit). Alone the git crate failed again 2 of 2 runs (that test and
`a_run_for_tools_reads_when_asked`, "Reading the repositories… (8/9)"; another test ran over
60 s). The control: a worktree of main (a112968, without this change) failed the same way, 2 of
8 (`a_round_the_time_runs_out...`, `a_row_asked_first_leaves_its_own_git_time`). Git's code is
not changed; the kit change only adds a field git does not read. Inferred: the machine runs git
slowly today (CPU at 8 % when checked, so not CPU; the cause is not found). Both tests are on the
known list of time-bound tests.

## Round 2: static consistency (fault found; the count starts again)

Checked every line that names `icons`, `auto`, `nerd`, `h`, `up_h` or 0.36 in files' code,
README and release notes against the code: README's settings line, keys table and needs line;
the release notes' four claims; the code comments on `Icons::of`, the start fallback and `up_h`.

Found: `Icons` derived `Default` with `#[default] Emoji`. Nothing used it (no `Icons::default`,
no struct deriving `Default` holds it), and it said emoji is the default while the setting's
default is now `auto`. A code fault: removed (cdde3e3); clippy and files' tests pass after
(37 + 41). Two test comments said "emoji" for a wrong value where the plugin reads "auto"
(emoji there only because the 0.30 host tells nothing of its font): reworded.

Linux (WSL, on 59fb053, before the fix): every crate passed, 33 result lines.

## Round 3: logic and invariants, Linux (clean, 1 of 3)

Review angle: does each rule hold at every way in?
- Icons: one value, decided once at start from `Hello` (`Icons::of`, or its `auto` result on a
  wrong value). Every icon goes through it: entries (`icon`: folder, link, broken, file by
  `file_icon`/`nerd_file_icon`), Places (home, folder, drive by `pick`), the details title, the
  Found rows. No icon outside `main.rs` (0 matches of `icon`/`Icons` in the other sources), so
  the agents' tools hold none. A font change restarts the plugin (UnifyTerm 0.36); the folder
  shown is kept in the data folder as before, so a restart keeps it.
- `h`: offered only by `manifest_of`, the one builder for `initialize` and `manifest/changed`,
  only with `host_at_least(0, 36)`, only for Files. `host_at_least` reads the first two numbers:
  `0.36.0-rc.1` counts as 0.36; `v0.36.0` or a word reads as no, so `h` is not offered (safe:
  `-` stays). `up_h` runs the same arm as `up`.
- Kit: `Hello` gains one public field; no crate builds `Hello` by its fields (the workspace
  compiles), and only files reads `nerd_font`.

Tests (cdde3e3): Linux WSL: fmt clean; clippy `--workspace --all-targets --locked -D warnings`
clean, from cold for files and the kit (15 crates checked, 0 warnings); workspace `--locked
--no-fail-fast`: 33 result lines, 675 passed, 0 failed.

## Round 4: edges and poor input, macOS (clean, 2 of 3)

Review angle: empty, top, odd values.
- `host.nerdFont` not a bool (`"true"`, `1`), missing, or no `host` at all: no (kit unit test);
  `false`: no. `icons` as `true`, `5`, `"NERD"`, `"fancy"`: said, and read as `auto`; `" nerd "`
  and `" auto "`: trimmed (unit and integration tests).
- `h` from an empty folder (no row, the reason it is `on: view`): goes up, the cursor on the
  folder left; at the top of the disk (`C:\` here, `/` on macOS): "At the top already", as `-`
  says. Both added to the `h` test (c326f31; a test, not the code: the count goes on).
- A host version the kit cannot read (`v0.36.0`, a word): `h` not offered (round 3).

Tests: macOS (the Mac, aarch64, cargo 1.100.1), on cdde3e3: clippy `--workspace --all-targets
--locked -D warnings` clean; workspace `--locked --no-fail-fast`: 33 result lines, 0 failed
(files 37 + 42). On c326f31, files alone: 37 + 42 passed, 0 failed.

## Round 5: reproducibility, Windows (clean, 3 of 3)

Review angle: the same input gives the same output.
- `ut plugin check` of the released ut 0.36.0 on the plugin, 3 runs, the `hello N ms` line
  dropped: 3 equal SHA-256 (`55-E6-77-8D-…`).
- files' tests 3 runs in a row: 37 + 41 passed each time.
- The manifest is built from fixed lists; the only inputs are the host version (`h`), the sync
  question and the locale; `icons` is fixed at start. Nothing in it reads the clock.

Tests (c326f31): Windows workspace `--locked --no-fail-fast`: 33 result lines, 670 passed, 2
failed: git `a_round_the_time_runs_out_on_is_made_up_by_the_next` (as in round 1, where main
failed the same way) and mcp `a_call_with_no_answer_in_time_is_cancelled_and_leaves_no_process`
("within UnifyTerm's wait: 10.428902s": a time bound passed). Not the code: mcp's code is not
changed, it passed alone 3 of 3 (15.8 to 17.2 s), and it is on the known list of time-bound
tests; inferred: load from the workspace run. fmt clean; clippy clean.

## Result

Accepted after rounds 3, 4 and 5 (clean in a row, on Linux, macOS and Windows); round 2 found
a code fault (the `Icons` default) and started the count again. Test resources made for this
were removed: the Mac's pane and its folder, the WSL clone, the downloaded ut 0.36.0, the
control worktree of main.
