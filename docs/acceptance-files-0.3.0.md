# Acceptance: files 0.3.0 (UnifyTerm 0.40 preview)

Date: 2026-12-10. The change: the plugin side of three host features. The person chose the designs; UnifyTerm 0.40.0 added them.

## What changed

1. `l` on a file: with UnifyTerm 0.40 the action answers `{"preview": "<full path>"}`, and UnifyTerm shows the file whole (PDF pages, picture, video, Markdown, JSON, text). Before 0.40, or for a path that is not a file there: refused as before ("Not a folder: x opens it, e edits it").
2. The details' `file` names a video too (mp4, m4v, mkv, webm, mov, avi, wmv, flv, mpg), only for a host at least 0.40. An older host would read it as a picture.
3. `detailsShare: 0.5` on the views *Files* and *Found*. An older UnifyTerm does not read the field (the manifest has no `deny_unknown_fields`), so it is always sent.
4. The `l` action's title: "Open folder or preview file" from 0.40, "Open folder" before.
5. testkit and the files dev-dependency: unifyterm-plugin v0.38.0 to v0.40.0. Every plugin's key check now uses UnifyTerm 0.40's keys. `<` and `>` are new table keys; no plugin binds them (searched: no `"key": "<"` or `">"` in the repository).

## Risk check (what could break)

- Callers of the `enter` action: only `l` in *Files*. A folder: the same path as before (`go`). A file with an older host: the same refusal. Covered by the existing test (default host 0.30, `notes.txt` refused) and the new test (0.39: `paper.pdf` refused).
- `Rich::of` callers: one (`entry_details`). The new `Video` kind has no `format`, so the Markdown and JSON path is unchanged. Pictures and PDFs keep `file` for every host.
- `HostInfo` gained `settings` in 0.39: the test fixture fills it with an empty map (a test-only compile fix).

## Round 1 (review + tests)

- Review: the source diff (main.rs, preview.rs, words.rs).
  - A symlink to a file previews (`is_file` follows it).
  - A broken link or a missing path is refused as before.
  - A pending sync is not touched (no `go`).
  - Found: one bad test line. A "folder stays" check compared a value with itself. Fixed before the first run: it now compares the rows before and after.
- Tests: files 39 unit + 44 integration passed (1 new: `unifyterm_0_40_previews_a_file_whole_on_l_draws_a_video_s_frame_and_widens_the_details`).
- clippy `-D warnings`: clean. rustfmt: 3 places reflowed (no behaviour change).
- `ut plugin check files` with the released UnifyTerm 0.40.0 (Windows zip, SHA-256 matched), isolated settings: exit 0. The one key line ("h is taken ... in the list of views: view before") is known since 0.36; the existing test expects it.
- `cargo xtask check --tag files-v0.3.0`: passed.
- Whole workspace `cargo test --workspace --no-fail-fast` (Windows): 35 suites, 681 passed, 0 failed.
- After rustfmt: files 39 + 44 passed again; clippy clean.

Per the person's rule on proportionate testing (2026-12-09), this change gets the touched plugin's tests, the whole workspace's tests (testkit changed for every plugin), `ut plugin check`, and CI on three systems at release. It does not get three repeated local rounds.
