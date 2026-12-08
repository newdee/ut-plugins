# Acceptance: files 0.1.0

Three clean rounds in a row, each from another angle; a fault in the code or the docs found in a
round restarts the count. A fault in a test's expectation or in the environment does not, with
the evidence written here. Machines: Windows 11 (this one); the Mac (macOS, aarch64) for the
rounds that run there. Every folder is made by the tests, with made-up names.

## Before the rounds: first runs

- Unit tests, first run: 20 of 23 passed.
  - Code: `/002` alone (a name taken away) read as a new name starting with `/` ("leaves the
    folder") instead of "empty name"; fixed in `numbered`.
  - Code: inside a folder git reports untracked as a whole (`?? sub/`), the folder's own path is
    the prefix, and no entry was marked. Also an ignored folder deep inside (`!! src/target/`)
    marked `src` itself ignored (faint). Structural (one place reads the paths): fixed in `parse`:
    a path that covers the folder marks every entry; inside a tracked folder, added or untracked
    marks the folder changed, ignored says nothing.
  - Test: the expected order put `.hidden-folder` after `b-folder`; a dot sorts first (as `ls -a`).
- Integration tests, first run: 11 of 16 passed.
  - Code: a form filled before leaving a folder was accepted after coming back to it. Fixed:
    leaving a folder drops every kept edit.
  - Tests: `docs/guide.md` joined on Windows gives mixed separators (3 tests); the edit's numbers
    after the sync (`/003 notes/`, not `/004`).
- Reading the design against the code: the status line never said a Recent/Large walk was cut;
  `files_list` had no git state; each filter's count ignored the search typed (discovery's
  contract: the count is the rows shown under the query). All three fixed, with tests.

## Round 1: code correctness (error paths, resources, the order of changes) (not clean)

Read: every file of `files/src`. Tests after the fixes: 26 unit, 20 integration, all passed;
`cargo clippy --all-targets -D warnings` clean; `cargo xtask check --tag files-v0.1.0` passed.

Found in the code, 8:

1. A name holding a line break (Unix allows it) or a space at either end cannot be written as a
   line of the edit: an untouched line read back as a rename (or as an entry and a new file).
   Structural (the text format cannot hold every name): a folder holding such a name is not
   edited as text; the form names them. Test: ` lead.txt` (Windows allows a leading space).
2. Plan allowed "trash `b`, rename `a` to `b`", but the changes ran renames first, so the
   rename failed on "b is there already". Root cause: the order. Now trash, renames, new entries;
   the plan's order is the question's and the run's. Tests in `edit` and `ops`.
3. A rename failing after the temporary step left `.files-renaming-*` names. Now those still
   under a temporary name get their names back. Test: a swap, then a rename into a "folder" that
   is a file.
4. Copying a folder failed at any link to a folder inside it, leaving half a copy. Now a link is
   copied as a link (as `cp -R`); Windows without the right copies a link to a file as the file.
   Test (Unix): a link and a loop link inside a tree.
5. Paths in the details' fields, the places' path column, notes and the status line went out
   with control characters. Common (every place a path is drawn): one `shown_safe`, used at each.
6. Row ids split at U+001F from the left: a Unix name holding it split wrong. Common (3 places):
   all split from the right (the line number is last).
7. A trash that failed returned before the view was read again (some may have gone). Now read
   again either way.
8. The settings `editor`, `shell` and `git` set wrong were ignored for the defaults without a
   word. Now `git` set wrong is said in the status line, `editor` and `shell` when used. Test.

Risk of new faults, checked: an edit with no trash and no swap runs as before (the earlier tests
pass unchanged); the question lists changes in the new order (test updated to it).

## Round 2: boundary and degenerate inputs (not clean)

New tests (they stay): an empty folder (no row to choose; the edit's header only; an edit with
Windows line breaks makes `first.txt`; a search of spaces refused); 5,003 entries (5,000 rows, the
count and the status line say 5,003, the edit refuses "too many (5003)"); the folder shown
removed (the list says so with its path, `-` still goes up, the next run starts there); names in
Chinese and with an emoji renamed; `-` at the top of the drive refused. Tests: 27 unit, 25
integration, all passed after the fixes; clippy clean.

Found, 2:

1. Code: the names an edit does not list (hidden ones, while hidden) were not taken: "new
   `.env`" with `.env` hidden passed the checks, and the sync stopped at it after doing the
   changes before it. Structural (the plan knew only what was listed): the edit keeps every
   name it did not list, and no change may take one (case left out where the system leaves it
   out). Unit and integration tests.
2. Docs: README, release notes and design said a run for agents writes nothing; `state::load`
   sets a damaged kept file aside, as in every plugin. Said now.
## Round 3: the Mac, mechanisms alive, repeated runs (not clean)

macOS aarch64, Rust 1.100.1, a temporary clone (removed after). Workspace clippy on Windows
(`--workspace --all-targets --locked -D warnings`): clean.

- Unit tests: 28 of 28 passed.
- Integration tests: 24 of 25 passed. Failed: `a_name_with_control_characters_is_shown_as_symbols`
  (Unix only, so never run on Windows), at `files/tests/plugin.rs:1006`: `files_list` gave an
  agent a name with its escape (`\u{1b}[2J`).
- Code (kit), the root: `text::one_line` turned only line breaks and tabs into spaces; every
  other control character went through. Common: every plugin's tools put others' text through
  it (155 calls in 14 crates), and ssh's tools say "no control characters" on the strength of
  it. Fixed in kit: every other control character (C0, DEL, C1) and each bidirectional
  override becomes `U+FFFD`; letters of any script stay (kit test). Ordinary text is unchanged.
- New faults, checked: `cargo test --workspace` after the change: every crate it ran passed but
  git's `a_round_the_time_runs_out_on_is_made_up_by_the_next`. (Corrected in round 15: that run
  stopped at git, so the crates after it did not run; mcp's test then failed. See round 15.) Not the change: git calls `one_line`
  only for shown text (a commit's subject, an error), and the failure is `unreadable` states
  (its 8 s budget run out). The same full git suite without the change: failed 2 of 2 on the
  same test; that test alone with the change: 5 of 6 passed (the last 4 in a row). A known
  flaky test under load (in the open list), not this change.
- Docs: macOS trashes through Finder (the `trash` crate's default: Put Back works) and may ask
  once for Automation. Said in the README and the release notes.
- Code (tests), found by clippy on the Mac: `use std::path::Path` was used only by `purge`, which
  is built on Windows and Linux; on macOS the import was unused and `-D warnings` failed. CI runs
  clippy on all three systems, so CI would have failed. Common check: every OS-only block in
  `files/src` and `kit/src` (23 places) is built by the Mac's workspace clippy: clean after the fix.
- Mechanisms alive (new test): `hidden: true` in the settings shows `.env` from the start;
  `locale: zh-CN` gives Chinese filters (此处/最近/最大), notes and refusals.
- Repeated runs (new test): the same folder answers the same rows and counts twice; the same
  search answers the same twice. Test fault first (no count reset): the test compared the first
  answer (before the other walk was kept, so no count beside Large) with the second. Fixed by
  asking once before comparing; the count shown once kept is by design (Design §10).
- After the fixes: Windows, `cargo test -p unifyterm-files` 3 runs, 27 + 27 passed each; Mac,
  workspace clippy clean, files and kit tests 3 runs, 28 + 27 + 33 passed each.
- Not checked by hand on the Mac: the trash. It goes through Finder and may show the user a
  permission question on a machine in daily use; the `trash` crate's macOS path is its own
  tested code. The files tests skip the trash on macOS.

Found, 2 code faults (`one_line`, the macOS import): the count stays 0.
## Round 4: static consistency, docs against code (not clean)

Each claim in the README checked against the code: the settings read (`start`, `hidden`,
`editor`, `shell`, `git`; `locale` read by kit), the keys of the 21 actions, the editors that take a
line (README names 9; the code also knows `hx`, `codium`, `cursor`, `code-insiders`: fewer named,
none wrong), the tools' bounds (`LIST_MOST` 1000, limit 1–500, 100 by default), the faint rows
(hidden or git-ignored), the numbers (entries, size, waiting, given), Found's lines around a hit.

Found, 3:

1. Code: Found's details read the lines around a hit through the preview (256 KiB, 2,000 lines),
   but a search reads 2 MiB: a hit at line 2,400 showed no lines at all. Structural (two bounds
   for one file): `search::around` reads as the search reads (the first 2 MiB), each line made
   safe and cut to 300 characters, its indent kept, numbered as a file's details are. Common
   check: the only other reader of a found line is the search itself. Test: a hit at line 2,400
   of 2,500 shows lines 2,395–2,405, the tab as spaces. The earlier find test (line 2) passes
   unchanged.
2. Docs: README said `T` gives "other shells" the folder as `$1`; `cmd` gets `cd /D` and refuses a
   folder with `&|<>^%!"`, and on Windows other shells are refused. Said now.
3. Docs: README and design said "Windows' hidden attribute"; the system attribute counts too, as
   in Explorer. Said now.

After the fixes: 27 unit, 28 integration passed; clippy clean. The count stays 0.
## Round 5: code correctness, error paths, threads, locks (not clean)

Read: the copy and find threads, every lock taken in `main.rs` (20 places), the glob in
`search::matches`, the paths a copy or move compares.

Found, 1:

1. Code: `copy_or_move` compared paths as written. A folder written another way (`other/..`, or
   another case on Windows and macOS) was not seen as the same: a move or copy with "replace"
   into the folder a file is in put the file itself in the trash first, then failed; a folder
   copied into a folder under it, written through `..` or in another case, was not refused and
   copied into itself. The test showed the first before the fix (`skipped` empty). Structural (a
   path's text taken for the entry it names): both are compared as the system names them, each
   folder canonicalized, the last name not followed (a link stays a link). Common check: the
   other path comparisons (recent folders, places added, the folder shown) only decide what is
   listed twice, never what is changed. Unit test: `..`, another case, nothing trashed, nothing
   copied.

Checked, no fault: no lock is held while another is taken; a guard drops at the end of its
statement or block. The glob's indexes stay within bounds (`p` never passes the pattern's length).
A find thread holds no lock while it walks. A panic in a find would leave `running` set; no
panic source was found in `search` or `listing`, so nothing was changed.

After the fix: 28 unit, 28 integration passed; clippy clean. The count stays 0.
## Round 6: invariants at every entry (not clean)

Invariant: a name or path someone else wrote reaches the screen with control characters as
symbols. Checked: every `.display()` in `main.rs`, `ops.rs`, `tools.rs` (28), whether it is shown
or is an id or a program's argument.

Found, 1 (7 places):

1. Code: names and paths shown raw in 7 places: the Found details title, the place details title,
   the `x` note, the editor tab's title (a terminal's title), the list's error when a folder
   cannot be read, the start problem, and the edit's header (a folder with a line break made the
   header two lines). Common (each output escaped on its own, and these 7 did not): `file_name`
   (used only to show) now makes the name safe itself; the others are made safe where built. The
   header stays one line and is compared as built, so the edit still works there. Rows, details
   fields, status lines and the sync question were already safe (`preview::safe`, `shown_safe`).
   Test (Unix, run on the Mac): the details title, the tab title (the command keeps the real
   path), the Found title, and a folder named with a line break that is edited and synced.

Test fault (no count reset): the test first expected the Found title without the icon; a name
found has the file's details, icon first. Evidence: the code's title for a hit by name is
`entry_details`, as in Files.

After the fix: Windows 28 + 28 passed, clippy clean; Mac workspace clippy clean, 3 runs of
29 + 28 passed. The count stays 0.
## Round 7: damaged and stale kept state, degenerate settings (clean, 1 of 3)

New tests (they stay):

- `view.json` naming a folder that is gone (with `hidden: true`): starts at the start folder,
  hidden kept: 5 rows. `recent.json` naming a folder that is gone: offered, and chosen it is
  refused by name; nothing moves. `places.json` of the wrong shape: the usual places and drives.
  `current.json` of bytes: written again by the window's run; `files_current` reads it.
- `hidden: "yes"`, `editor: []`, `shell: 7`, `start: 5`: hidden and start fall back to their
  defaults (as `hello.flag` does in every plugin); the editor and the shell set wrong are refused
  with the setting's name when used.

Test faults only (no count reset): an expected row count of 6 where the fixture has 5 with hidden
(docs, src, notes.txt, blob.bin, .env); a lint in the new test (`assert!(!….is_empty())`).
Evidence: the fixture lists 5; the lint was in the test, not the plugin.

Data: Windows workspace clippy clean; `cargo test -p unifyterm-files -p ut-plugin-kit` 2 runs,
28 + 30 + 33 passed each. Mac workspace clippy clean; 2 runs, 29 + 30 + 33 passed each.
No code or docs fault: counted, 1 of 3.
## Round 8: mechanisms alive, repeated runs (clean, 2 of 3)

New test (it stays): the number "Given to agents" goes 0 → 1 → 0 with `y`, `y`; in a git
repository committed, the folder `docs` shows nothing, then after `guide.md` changes and a sync
(which forgets what git said) `docs` shows `M` and the new file `?`.

Test fault only (no count reset): a lint in the new test (`.to_owned()` on a `&String`).

Data: Windows `cargo test -p unifyterm-files -p ut-plugin-kit` 5 runs, 28 + 31 + 33 passed each;
workspace clippy clean. Mac workspace clippy clean; 3 runs, 29 + 31 + 33 passed each.
No code or docs fault: counted, 2 of 3.
## Round 9: error paths with failures put in (not clean)

New tests (they stay): a trash that fails at the first change of a sync stops it, and nothing
after it is done (renames and new entries left); "replace" with a trash that fails leaves the
file there and the one moved as they were; a line leaving the folder (`../escaped.txt`) is
refused with its line; a sync after its folder was removed outside.

Found, 1:

1. Code: a sync after its folder was removed answered "Changes done (1)": a new entry's missing
   parents were made, the folder among them, so the folder came back with the new file. One
   place (`copy_or_move` and `go` check their folder already); an edge left out: `apply`, the one
   way a sync changes anything, refuses before the first change when its folder is gone. Risk
   checked: with the folder there, or no changes, nothing differs (every earlier test passes).
   Unit and integration tests.

Test fault (no count reset): the test first expected the refusal to name `../escaped.txt`; it
names the line ("Line 4: a name that leaves the folder"), as every edit refusal does.

After the fix: 29 unit, 32 integration passed; clippy clean. The count goes back to 0.
## Round 10: macOS names, Unicode forms (not clean)

Found, 1:

1. Code: on macOS (APFS) the two Unicode forms of a name (`é` as one character or as `e` and a
   combining mark) name one file, but the edit's checks took them as two: a new line `café.txt`
   (one form) beside `café.txt` (the other form) passed, and the sync would stop at it after the
   changes before it. Shown on the Mac before the fix ("Changes kept … (1)"). Structural: two
   copies of the "same name" rule (`edit::Rules::key`, `ops::same_name` and
   `same_file_case_changed`), one of them knowing case only. Now one rule (`Rules::key`,
   `Rules::same`), used by both: on macOS a name's NFC form, lowercase; on Windows lowercase; on
   Linux as written. `unicode-normalization` (already in the lock through another crate) is now a
   dependency of files. A rename to the other form alone is a rename, as a case change is.
   Risk checked: on Linux and Windows the rule gives what each copy gave before (every earlier
   test passes on Windows and the Mac). Unit test (macOS, Linux and Windows rules) and an
   integration test on macOS.

Test faults (no count reset): the macOS test first expected the note "No changes" (it is
"Nothing changed"); two lints in the new unit test.

After the fix: Windows 30 + 32 passed, workspace clippy clean (`--locked`, the lock updated with
the one new direct dependency line). Mac workspace clippy clean; 3 runs, 31 + 33 + 33 passed
each. The count stays 0.
## Round 11: the real host, the release build, release checks (not clean)

- UnifyTerm 0.32.0's own `ut plugin check` on the Mac, with the release build and `HOME` set to an
  empty temporary folder: exit 0, hello in 514 ms, no warning; 3 views (files with stats, table
  and detail, refreshed each 3 s; places each 30 s; found), 18 actions with the keys of the
  design, 3 tools marked read only, words in Chinese from the Mac's language. Nothing was
  written to the temporary home or to the user's UnifyTerm folder (looked for files changed
  since the check).
- `cargo xtask check --tag files-v0.1.0`: package, binary, version and notes found.

Found, 1:

1. Docs: the privacy scan found a private project name in `docs/design-files.md` (where the
   design's keys came from). Rewritten without it; `git grep` of every private name over
   `files`, `kit`, the design and this record: no hit; the scan clean. The branch is merged by
   squash, so the old line is never pushed.

The count stays 0.
## Round 12: docs against code after rounds 4–11 (clean, 1 of 3)

Read again: the README, the release notes and design §10 against the behavior rounds 4–11
changed (names shown safe everywhere, one name rule with the Unicode form on macOS, a sync
refusing when its folder is gone, copies comparing folders as the system names them, Found's
lines around a hit). No claim found wrong; §10 did not list these rules yet, so they were added
(an addition, not a fault), each checked against the code (`FOUND_SIDE` 5, the 2 MiB read,
`Rules::key` used by `edit` and `ops`).

Data: Windows workspace clippy clean; `cargo test -p unifyterm-files -p ut-plugin-kit` 3 runs,
30 + 32 + 33 passed each. The code has not changed since commit 50160ba (`git diff --stat` over
`files/src`, `kit/src` and `files/Cargo.toml`: empty), so the Mac's runs of round 10 (workspace
clippy clean, 3 runs of 31 + 33 + 33) hold for it. No code or docs fault: counted, 1 of 3.
## Round 13: a line-by-line read of the agents' tools and the places (not clean)

Read: `tools.rs` (argument checks, paths, bounds, what agents get), `places.rs`, and the search
the tools call.

Found, 1:

1. Code: a drive mounted at `/` with an empty label got an empty name (`"/"` with its trailing
   `/` trimmed). One place, an edge left out: the name is now made by `drive_name`, which keeps
   the mount itself when trimming leaves nothing. Every other input gives what it gave before
   (Windows `C:` and `D: (Label)`; Unix with a label, its last name; Unix without one, its
   whole path). Unit test of both systems' cases.

Noted, not a fault: after `limit` hits a search still walks to its bounds (20,000 files, 10 s)
before it answers; the answer is right and the bound is the one documented. The tool `current`
says "the entry at its cursor", the README "the entry whose details were shown last": the same
thing (UnifyTerm asks for the details of the row at the cursor).

After the fix: 31 unit, 32 integration passed; workspace clippy clean. The count stays 0.
## Round 14: long names (not clean)

Found, 1:

1. Code: the README says every line is checked first, names the system refuses among them, but
   no check knew length: a name over 255 units (refused by NTFS, APFS and ext4) passed, and the
   sync stopped at it after the trash and the renames before it. An edge left out of the one
   check (`edit::allowed`, used for every part of every new name): a name over 255 units is
   refused, counted as the system counts (UTF-16 units on Windows, bytes elsewhere). Common
   check: the one other place a name is made (`free_name`, "name 2.txt") fails that copy alone
   and says so. Unit test: 255 taken, 256 refused, 200 `é` refused on Unix (400 bytes) and taken
   on Windows (200 units), a long part inside a new path refused. Design §10 says it.

Test fault (no count reset): the unit test first joined its new line onto the last listed one.

After the fix: 32 unit, 32 integration passed; workspace clippy clean. The count stays 0.
## Round 15: the action handlers, and every crate of the workspace (not clean)

Read: every action handler in `main.rs` (`enter`, `up`, `hidden`, `open`, `editor`, `terminal`,
`trash`, `path`, `give`, the places, `found_open`). No fault: each change refuses to write over
an entry, so changes kept from before an outside change fail and say so, never overwrite.

Found, 1:

1. Test of another crate, broken by this branch's kit change (round 3): mcp's
   `ids_have_no_control_characters_and_names_one_line` expected `file:0` for a server named
   `\u{1}file:0`; with `one_line` replacing control characters the id is `\u{fffd}file:0`. The
   new id is right by kit's rule (a control character seen as U+FFFD, never kept), mcp's
   invariant holds (no control character in an id), and only names holding control characters
   change. CI runs every crate's tests, so the merge would have failed CI. Fixed: the test expects
   the new id, with why. Round 3's claim was wrong: `cargo test --workspace` stops at the first
   crate that fails, and git's flaky test failed first. From now on the workspace runs with
   `--no-fail-fast`. Every plugin's next release says kit's change (names and text from others
   shown with U+FFFD for a control character).

Data: Windows `cargo test --workspace --no-fail-fast` after the fix: every target passed but
github's `no_runs_a_failed_read_and_a_slow_one_are_said`, a timing test (two calls of 3 s in an
8 s wait) under the whole workspace's load; it passed in the run before with the same code, and
alone 3 of 3. Environment, not code (inferred from the timing and the reruns). files and kit 3
runs, 32 + 32 + 33 passed each; the Mac on c4d12bb clean (3 runs of 33 + 33 + 33).
The count stays 0.
## Round 16: two processes at once (clean, 1 of 3)

Read: kit's `state::save` (written beside, then renamed into place; std opens files on Windows
with delete sharing, so the rename works while another process reads). New test (it stays): an
agent run calls `files_current` 60 times on a thread while the window goes into `docs` and up 30
times: every answer is whole and names one of the two folders; afterwards the data folder holds
only `current.json` and `view.json` (nothing set aside, nothing left beside). 6 runs, all passed.

Data: Windows workspace clippy clean. `cargo test --workspace --no-fail-fast`: every target
passed but six tests with time limits under the whole workspace's load (git's
`a_round_the_time_runs_out…`, three of github's, two of mcp's: "no answer in time", "in a call's
time"). Each crate alone: mcp 36 + 29 passed, github 29 + 27 passed; git's one fails in its own
suite with or without this branch (round 3: 2 of 2 without it). Environment (load), not code:
inferred from the time limits, the slower run (git's suite 70 s against 52 s) and the reruns.
Mac (1ab155b): workspace clippy clean; files, kit and mcp 3 runs, 33 + 34 + 36 + 29 + 33 passed
each. No code or docs fault: counted, 1 of 3.
## Round 17: a line-by-line read of the preview and the listing (not clean)

Read: `preview.rs` (bounds, a byte cut inside a character, empty files, the hex view, `safe`) and
`listing.rs` (reading, sorting, links, hidden, the walk). The preview: no fault (U+2028 and
U+2029 stay inside a line; they are no control characters and UnifyTerm splits lines on `\n`
only, so line numbers stay right).

Found, 1:

1. Code: a name that is not Unicode (bytes on Linux, an unpaired surrogate on Windows) is read
   with a stand-in character, so its line in the edit names a file that is not there: deleting
   that line made the sync stop at it after the changes before it. The design's rule (a folder
   holding a name no line can hold is not edited as text) knew control characters only; an edge
   left out. Now such a name is one of the odd names the form lists. Shown before the fix (the
   Windows test failed: the edit was offered) and after (refused, the entry still listed). Tests:
   Windows (`0xD800` then `x`) and Linux (`x\xff`; APFS refuses such names). Row actions on such
   an entry (by its id, also a stand-in) fail with "not there" and change nothing. README and
   design say it.

After the fix: 32 unit, 34 integration passed on Windows; workspace clippy clean. The count goes
back to 0.
Linux (WSL Ubuntu, Rust 1.100.1, a clone of 4d51ccf in its own `/tmp`): workspace clippy clean;
files, kit and mcp 2 runs, 33 + 35 + 36 + 29 + 33 passed each, with the Linux-only tests (a
name of bytes not UTF-8; the trash, purged after).

## Round 18: a line-by-line read of git and the edit's parser (not clean)

Read: `git.rs` (two git calls with a time limit, the status parsed: states by strength, rename
pairs, folders untracked or ignored as a whole) and `edit.rs` (`plan`, `numbered`,
`check_path`). Checked on Windows: git prints the prefix in the folder's real case even from a
path typed in another case (`SRC` gives `src/`), so states match whatever case the folder was
reached in. git: no fault.

Found, 1:

1. Code: a path under a name that is a file when the edit is done passed the checks: a new
   file `x` and a new `x/y.txt`, a new `notes.md/y.txt` under a listed file, a rename to
   `a.txt/b.txt`. The sync then stopped there, after the changes before it. An edge left out of
   the checks (the parents were checked against folders renamed or trashed only): now no path
   may have a parent that is a listed file kept or renamed, or a new file (`Refusal::UnderFile`,
   with its line). Unit test of the four forms and the fine ones (into a listed folder, a new
   folder, folders a new path makes); integration test: refused with its line and the file's
   name, nothing done. README and design say it.

Test fault (no count reset): the unit test first expected line numbers one short (the base
text has five lines).

After the fix: 33 unit, 35 integration passed; workspace clippy clean. The count stays 0.
Linux (43b754e): files, kit and mcp 2 runs, 34 + 36 + 36 + 29 + 33 passed each (its clippy line
looked cached; checked again in round 19).

## Round 19: a line-by-line read of the changes on disk (not clean)

Read: `ops.rs` (renames through temporary names and giving names back, `move_one`, `copy_one`,
links on Unix and Windows, `free_name`).

Found, 1:

1. Code: `move_one` fell back to copy-then-remove on any failed rename, not only across disks.
   A file another program holds on Windows (open, shared for reading only) cannot be renamed;
   the copy then succeeded and the remove failed, so a failed move left a copy in the target.
   Shown with the old code (the test found `held.txt` in `into`). One place, an edge left out:
   the copy is done only when the rename says another disk (`ErrorKind::CrossesDevices`: EXDEV
   on Unix, `ERROR_NOT_SAME_DEVICE` on Windows, read in std's source); any other failure is
   said and nothing is done. Risk checked: a move across disks still copies and removes, tested
   in WSL from ext4 (`/tmp`) to drvfs (`/mnt/c`), a folder tree and a file, sources removed (the
   test runs where `FILES_TEST_OTHER_DISK` names such a folder). Windows test of the held file.

Data: Windows 34 unit, 35 integration passed, workspace clippy clean. Linux (0fc5869): files
clippy checked (`Checking unifyterm-files`), clean; the move across disks passed; files 35 + 36
passed. The count stays 0.
## Round 20: a line-by-line read of the edit's way through main (not clean)

Read: `file_rows` (the form made again, counts, the walk kept), `edited`, `synced`,
`snapshot_text`, `refusal_text`; again `git.rs` against the git plugin's way of running git.

Found, 2:

1. Code (structural): every check of an edit (names taken, under a file, into a folder renamed)
   was of the folder as the form was made, but nothing made sure the folder was still so when
   the edit was read or synced. A file made by another program under a name the edit gives,
   then the sync: the rename stopped there, after the trash and the renames before it. And the
   form was made again only when the listed names changed: a hidden name never made it again.
   Root: two rules for "the folder changed" (the form: listed names; the edit: none). Now one
   rule, `every_name` (every name, hidden ones too, read without looking at each entry): the
   form is made again on it; an edit of a form made before is refused on it ("The folder
   changed: press i again", and the form is made again), and so is a sync of changes kept
   from it (let go, said). `ops::apply` keeps its own checks as a last guard. Risk checked: all
   36 integration tests pass, the old ones unchanged but one: a sync after its folder is
   removed now says "The folder changed" before `apply`'s "not a folder" (still nothing done
   anywhere). New test: a form refused after a name is added outside; changes kept, then a
   hidden name added outside: the sync refused, nothing done, the changes let go, the other
   program's file untouched. README and design say it.
2. Code: `git status`, run in the background, took the index lock and could write the index:
   a `git commit` of yours at the same moment fails ("index.lock exists"). Shown: in a repo with
   a file touched after `git add`, a plain `git status` changed `.git/index`'s time, with
   `--no-optional-locks` it did not. One-off: the git plugin already runs every git with
   `GIT_OPTIONAL_LOCKS=0`; no other plugin runs `git status`. Now `--no-optional-locks`.

Test fault (no count reset): once, under all 36 integration tests in parallel,
`agents_see_each_entry_s_git_state` got no git state: git's ask has a 3 s limit
(`ASK_WITHIN`), and the column is left empty past it, as designed. The test passed 3 of 3
alone and in 2 more full runs, with no code change between. (Inferred: the one slow git was
the load.)

Data: Windows 35 unit, 36 integration passed (3 full runs); workspace clippy clean. The count
stays 0.
Mac (0675c9c): workspace clippy checked (`Checking unifyterm-files`), clean; 3 runs of files,
kit and mcp, 35 + 36 + 36 + 29 + 33 passed each. Linux (0675c9c): clippy clean; 2 runs,
35 + 37 + 36 + 29 + 33 passed each.

## Round 21: where the new state lives, and degraded input (not clean)

Checked: the state round 20 added (`every` in a form and in kept changes) is only in memory
(`Pending` is never written), made with each form, let go with the changes; a visit to
another folder clears the forms. Then the degraded inputs of the new rule: an empty folder,
a removed one (round 9's test), a huge one (the 5003-entry test), one that cannot be read.

Found, 1:

1. Code (in round 20's change): a folder that cannot be read (no right to list it) kept "no
   names" in its form (`unwrap_or_default`), while the check read "could not be read" (None).
   The two never matched: every edit said "The folder changed: press i again" and made the
   form again, never the form's own reason (permission denied). Root: "could not be read"
   folded into "no names". Now the form keeps the `Option`; two reads that fail match, and the
   form's reason is said. Unix test: a folder closed (`0o300`) before it is entered, edited
   twice: refused for "permission denied" both times, never "folder changed", nothing made
   (skipped where run as root). Shown in Linux (WSL, uid 1000): the old code fails the test
   with "The folder changed: press i again"; the new code passes.

Data: Windows 35 unit, 36 integration, workspace clippy clean. Linux (93de43a): clippy
checked, clean; 2 runs of 35 + 38 + 36 + 29 + 33. The count stays 0.
Mac (93de43a): clippy checked, clean; 3 runs of 35 + 37 + 36 + 29 + 33 (the Unix test of a
folder that cannot be read among the 37).

## Round 22: static consistency and mechanism liveness (clean, 1 of 3)

- Declared, never read: every `const` in `files/src` counted across the crate (43); each is
  read at least once besides its declaration (`EDIT_MOST`, whose other use round 20 removed,
  is still read by the form).
- Docs against code: 25 numbers in README, design and release notes checked against the
  constants (rows 5,000; edit 2,000; text 256 KiB and 2,000 lines; hex 512 bytes; walks 200,
  20,000 files, 5 s, kept 10 s; Found 500, 2 MiB, 10 s, 5 lines each side, 300 characters;
  `=` names 30; git 3 s, kept 5 s; refresh 3 s; tools 1,000, 100 by default, 1 to 500, 24 h;
  names 255 units): all equal.
- Liveness: a new test shows the form is the same while nothing changes (no needless form),
  made again when only a hidden name is added (a new header, the hidden name not listed),
  and the new form is taken and synced.

Data: Windows 35 unit, 37 integration, 3 full runs; files clippy clean. No fault found.
## Round 23: concurrency and error paths, and a CI-like run on three systems (clean, 2 of 3)

- Locks: `form_stale` lets `edits` go before `manifest_again`; in `synced` the `pending` guard
  is a temporary of its `let … else`, gone before `manifest_of` takes `pending` again; `go`
  lets `pending` go in its own block. No lock is held over a call that takes another.
- Error paths of round 20 and 21: a folder removed (sync refused, nothing made), one that
  cannot be read (its own reason), an edit refused (the form made again, kept changes kept);
  each has a test.
- Workspace, as CI runs it (`--workspace --locked --no-fail-fast`, clippy `-D warnings`):
  - Linux (WSL, ca39a00): clippy clean; 2 runs, 30 of 30 test binaries passed each.
  - Mac (ca39a00): clippy clean; 2 runs, no failure printed, then 30 of 30.
  - Windows: 5 runs: 30 of 30 once; the others failed only in other crates' timing tests:
    git `a_round_the_time_runs_out_on_is_made_up_by_the_next` (4 times; it fails without this
    branch too), github `no_runs_a_failed_read_and_a_slow_one_are_said` (once), and feishu
    `the_first_round_counts…`, `when_a_search_holds_more…`, `with_no_chats…` (once, in one
    run, while the WSL run shared the machine).
  - Test environment, not code: the feishu tests wait at most 15 s (`WAIT`) for a notice, and
    passed 3 of 3 alone right after; this branch changes nothing in feishu, and its one kit
    change (`one_line`) would fail them every time, not once in five. (Inferred: the load of
    30 binaries at once.) The files crate passed in every run on every system.

No code or docs fault found.
## Round 24: the README read whole against the code, and reproducibility on the real host (clean, 3 of 3)

- README, each claim not checked before: the editors `e` gives a line to (`main.rs`: vi, vim,
  nvim, nano, emacs, kak, micro, hx, helix; code, codium, cursor, code-insiders), `y` on the same
  rows takes them back (`give`), `i` again or another folder lets kept changes go, the new
  paragraph on a folder changed after an edit (round 20), the safe-shell claims, the bounds:
  all hold.
- Reproducibility with UnifyTerm 0.32.0 on the Mac: `ut plugin check` three times, exit 0,
  36 lines each. The whole outputs differ only in line 2, `hello 569 ms` / `60 ms` / `64 ms`:
  the host's own measure of the time (wall clock, the first run cold). Without that line, the
  three are byte for byte the same (SHA-256 `df6c07867c6ffba3…`). The check now leaves the
  timing line out. `the_same_folder_gives_the_same_answers` 5 runs on Windows and 5 on the Mac:
  all passed.

No code or docs fault found. Three clean rounds in a row (22, 23, 24): accepted.