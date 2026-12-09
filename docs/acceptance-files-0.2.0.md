# Acceptance: files 0.2.0 (UnifyTerm 0.38's icon cell and rich details), 2026-12-09

## What changed

- UnifyTerm 0.38.0 added three things the person asked for: agenda keys (`j`/`k` a week, `n`/`N` the next event), a text cell with a colored icon (`{"text", "icon", "iconColor"}`), and `row/get`'s `format` and `file`.
- files 0.2.0 uses the second and the third. The name cells of *Files*, *Places* and *Found* are text cells for a host at least 0.38 (an older one draws an object cell as nothing). Pictures and PDFs get `file`; Markdown and JSON get `format` and their whole text, for a host at least 0.38 only (the text changes, so an older host keeps the numbered one).
- The agenda keys need nothing from a plugin: no action of feishu or ics is on `n` or `N`.
- `testkit` moved to `unifyterm-plugin` v0.38.0, so every plugin's key check reads 0.38's keys (calendars now take `n` and `N`). files' test client moved to v0.38.0 to read `TextCell` and `RowDetails.format`/`file`.

## Scope of the tests, and why

One plugin changed, and one shared test crate (`testkit`). So: files' own tests, the whole workspace on Windows (every plugin's key check goes through `testkit`), and real `ut plugin check` with UnifyTerm 0.38.0. CI runs the workspace on Linux, macOS and Windows on the push. Drawing the cells and the details is UnifyTerm's, accepted in its 0.38.0; here the plugin's answers are read by UnifyTerm 0.38's own types (`TextCell`, `RowDetails`).

## Results

| What | Result |
|---|---|
| files tests, Windows | unit 38/38, plugin 42/42 (new: `rich_kinds_are_by_extension_and_whole_text_is_never_cut`, colors in `nerd_icons_are_keepane_s_and_each_one_private_use_character`, `unifyterm_0_38_draws_icons_in_their_colors_and_shows_pictures_markdown_and_json`) |
| Workspace, Windows (`--no-fail-fast`) | 35 groups, 678 passed, 0 failed |
| clippy `-D warnings`, files and testkit, all targets | clean |
| `cargo fmt --all --check` | clean |
| `ut plugin check files`, UnifyTerm 0.38.0 (release zip, sha256 checked, own config and data folder) | as with 0.37: only `up_h` on `h`, the designed exception (the row of views keeps `h`) |

What the new plugin test holds, against UnifyTerm 0.38's own types:

- 0.38 host: name cells parse as `TextCell`; `docs/` has icon `\u{f07b}` and `Blue`, `paper.pdf` `\u{f1c1}` and `Red`, `notes.txt` no color; *Places*' name is a text cell too.
- `docs/guide.md`: `format` `markdown`, the text as written; `data.json`: `json`, tabs as spaces; a 280 KB JSON file: no format, numbered text.
- `pic.PNG` and `paper.pdf`: `file` is the full path, the text (hex, or numbered) stays.
- A sync question waiting: no `format`, no `file`, the question in the text.
- 0.37 host: one string per name (`\u{f07b} docs/`), Markdown numbered as before; `file` still sent (not read there).

Review (one pass, the diff): no finding. Checked: every caller of the old `entry_row` (2), every name cell with an icon (3: files, places, found); the details path for files only, folders and broken links unchanged; an older host gets the same text as 0.1.3 for every kind but pictures and PDFs, where only the unread `file` is added.

## 0.2.1: paths in Windows' own separators (2026-12-09)

unifyterm's window check of 0.2.0 in UnifyTerm 0.39 (#396): icon colors right (folders blue, `.ps1` green, `.json` yellow, `.pdf` red, `.png` magenta, `.md` and `.txt` the words' color); JSON laid out and colored, Markdown drawn, a PDF's first page and a PNG shown, the facts kept above each. One finding: on Windows the details' path mixed separators (`C:/Users/.../files-fx\pictures`) when `start` was written with `/`.

- Kind: shared, not one corner. Every path a person or an agent writes keeps its `/` on Windows, and each `join` adds `\`: the setting `start`, the copy and move form, agents' paths (`expanded`), and folders and places an older version kept.
- Kind of fix: one shared rule at the entry, `native()` (on Windows each `/` becomes `\`; a name never holds either; elsewhere the path is as given), used by `expanded`, `go` (every change of folder), the folder and the places read at start, and the home folder.
- Could it break what worked: on Linux and macOS `native` returns the path as given, so nothing changes there (a name may hold `\` there; unit test). On Windows a path already in `\` is unchanged; `Path` compares by parts, so the existing `expanded` tests hold as they were.
- Tests, Windows: files unit 39/39 (new `paths_are_in_the_system_s_separators_whoever_wrote_them`: mixed, UNC, `~/`, absolute, relative to a `D:/` base, `~` with a `/` home), plugin 43/43 (new `a_start_written_with_slashes_is_shown_in_the_system_s_separators`: rows' ids and the details' path in `\`, a copy into a folder typed with `/`). The new plugin test failed once on its own fault: the copy runs on a thread and the test looked before it ended; it now waits for the copy, as the other copy tests do. clippy and fmt clean. CI runs Linux and macOS on the push.
