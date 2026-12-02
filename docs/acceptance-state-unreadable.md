# docker 0.2.2, feishu 0.3.2, github 0.1.2, ics 0.2.1, rss 0.3.1: a kept file that cannot be read is kept aside

Seen in the acceptance of rss 0.3.0 (`docs/acceptance-sources-0.21.md`, round D3), and fixed at the user's word.

## The fault

- `kit::state::load` read a file that is there but not what it should hold (damaged by a hand or the disk) as nothing. The file stayed. The plugin's next `save` wrote over it, and what it held was lost: one bad entry in rss's `added.json` lost every feed added in the window.
- Common to every plugin that keeps files with `kit::state` (docker, feishu, github, ics, rss; not procs). Structural: one shared function decided "unreadable is nothing" and left the file to be written over. Fixed there, once.

## What changed

- `load`: a file that is there but not what `T` reads is renamed to `<name>.unreadable-<ms>-<process>` beside it, and a line on standard error (UnifyTerm's log, `docs/plan-plugins.md` in UnifyTerm: "标准错误是日志") says why and where. Then the default, as before.
- Not moved: a file that cannot be read at all (held by another program for a moment, not allowed). It may be whole; a line on standard error, as before. If two runs (the window's and the agents') move the same file, the second finds it gone and says nothing.
- `write_whole`: when writing beside or putting in place fails, the file beside (`.<process>.new`) is deleted. Found in round 3 below.
- Tests: kit `a_file_that_cannot_be_read_is_kept_aside_not_written_over` (half JSON, empty, the wrong type), `a_folder_where_the_file_should_be_is_left_as_it_is`, `a_write_that_cannot_be_put_in_place_leaves_nothing_beside`; rss `a_damaged_file_of_feeds_added_is_kept_aside_not_written_over` (the plugin started on a damaged `added.json`, a feed added: the damaged one kept as it was, the new file whole, the log line said).
- Each file is read as one type only (all 11 callers listed), so a file is never moved for being read as another type.

## Round 1 (clean 1): the mechanism alive

- Mutations 5 made, 5 caught: S1 not moved (kit test), S2 a held file moved too (kit test), S3 the name without the process (kit test), S4 the line says nothing of why (rss test), S5 not moved (rss test). A first S4 did not compile (its text was wrong); replaced.
- fmt 0; clippy 0; the workspace 210 passed, 0 failed, 7 ignored.

## Round 2 (clean 2): static consistency

- `cargo xtask check` passed for the 5 tags.
- Private scan: 5802 lines, 0 found.
- The notes' claim that the line goes to UnifyTerm's log: UnifyTerm's protocol says standard error is the log, kept in UnifyTerm's log.
- The 5 notes generated from one text: each read; feishu's names its `state.json`.

## Round 3: edges

- Same output 3 times (kit, rss, feishu, github): exit 0, 149 lines, hash `DE-3A-F7-91-0E-48`.
- A damaged file held by another program on Windows (a probe, taken out after):
  - Shared for reading: read, not moved (the line says so: os error 32), the plugin starts without it; a save fails (os error 5) and the damaged file is as it was. As meant.
  - Shared for nothing: not read, not moved. As meant.
  - **Found**: the failed save left `state.json.<process>.new` beside it. `write_whole` did not clean up when it failed (there since kit began; same module). An edge, at one place. Fixed: the file beside is deleted when the write or the rename fails. So this round does not count.

## Round 4 (clean 1): the mechanism alive

- Mutations 6 made, 6 caught (S1 to S5, and S6: the file beside not deleted, caught by `a_write_that_cannot_be_put_in_place_leaves_nothing_beside`).
- The workspace 211 passed, 0 failed, 7 ignored; clippy 0.

## Round 5 (clean 2): static consistency

- fmt 0; `cargo xtask check` passed for the 5 tags; private scan 5738 lines, 0 found.
- The 5 notes: no mark of the text they were made from is left; each line of "Fixed" has a test or the probe behind it.

## Round 6 (clean 3): edges and the same output again

- Same output 3 times (kit, rss, feishu, github, ics): exit 0, 175 lines, hash `D7-C2-B4-41-94-1D`.
- The held-file probe again: held, the save fails and nothing is left beside (`["state.json"]`), the damaged file as it was; let go, the next read moves it aside, and a save and a read give `{"b": 2}` back.

Accepted: rounds 4, 5 and 6 clean in a row. CI on the commit before the tags.
