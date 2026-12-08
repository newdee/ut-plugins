# Acceptance: files 0.1.1

What changed: `icons = "nerd"` (a Nerd Font's icons, keepane's code points, in Files, Places,
Found and the details; emoji by default and for any other value, which is said); `x` with
UnifyTerm 0.35 or later asks UnifyTerm to open the file (`host/open` with a path) through the
kit's new `Peer::open_path`, older UnifyTerm as before (`opener`); the test client from v0.30.0
to v0.35.0 (for `host/open` with a path).

The user's decisions (2026-12-08): Nerd Font icons set by hand in the settings (not detected,
not waiting for UnifyTerm); `x` through UnifyTerm on 0.35.

Each round: a review from one angle, and the tests (fmt, clippy, xtask check, the workspace on
Windows, and Linux or macOS). A fault in the code or the documents starts the count again; a
fault in a test or the machine does not, with the evidence written down.

## Before the rounds

- `icons`: tests: the files view and Places in Nerd icons with `icons = "nerd"`; `"fancy"`
  said ("icons: \"fancy\" (emoji or nerd)") with emoji. A unit test: keepane's names, a readme
  by its stem, an extension only here, the default; every icon one character in a private use
  area; no extension in two kinds. Mutation ("nerd" read as emoji): the test fails.
- `x`: a test with a 0.35 host: `notes.txt` opened as `Open::Path`, note "Opened: notes.txt"; a
  file removed since it was listed: refused "not there", UnifyTerm not asked. Mutation (the
  kit's "there" check gone): UnifyTerm refuses, the test fails. The older path (`opener`) has no
  test: it would open the file on the machine running the tests; it is unchanged since 0.1.0.
- Kit: `open_path` refuses a relative path, a line end, a path over 8 KiB and one not there,
  before UnifyTerm is asked (a unit test).
- My expectation first had `blob.bin` as a plain file; keepane counts `bin` as a program
  (`\u{eae8}`), and files follows keepane: the test was fixed, not the code.

## Round 1: static consistency (clean, 1 of 3)

Checked: files' Nerd tables against keepane's (its `src/dashboard/files.rs`), compared by a
script over both sources with whitespace folded: keepane's 101 name/extension pairs all in files
with the same code point; 31 pairs only in files (java, kt, scala, cs, swift, rb, php, lua, zig,
rst, org, heic, tiff, dmg, iso, img, audio, video, msi, app, deb, rpm); folder `\u{f07b}` and file
`\u{f15b}` as keepane's. The edit form holds no icons (`edit.rs` `text_of`: number and name), so
renaming reads the same with either. The agents' tools write no icons. No settings schema to
update: settings are read where they are used. README and release notes against the code.

Found: nothing.

Tests: Windows (f29c84f): fmt, clippy, xtask check (`files-v0.1.1`) clean; workspace 33 binaries,
661 passed, 7 failed:

- git `a_round_the_time_runs_out_on_is_made_up_by_the_next`, `a_run_for_tools_reads_when_asked`;
  github `no_runs_a_failed_read_and_a_slow_one_are_said`,
  `unifyterm_0_26_opens_a_pull_request_s_actions_as_a_timeline`; mcp
  `a_call_with_no_answer_in_time_is_cancelled_and_leaves_no_process` (13.8 s past the wait),
  `reading_your_servers_secrets_is_in_a_calls_time` (11.1 s past the wait): git, github and mcp
  unchanged on this branch (kit only gained `open_path`, which none of them calls); each passed
  alone (22.2 s, 24.9 s, 18.8 s, 0.7 s, 15.9 s, 6.6 s). The load-only kind.
- temporal `a_timeline_shows_each_activity_once_and_the_pending_one_retrying`: a lane had
  `waiting, completed` where `completed` was expected. A fault of the test: two events "119
  minutes ago" were made by two calls of `ago`, each reading the clock; across a millisecond the
  start was 1 ms after the schedule, and the plugin rightly drew the wait. Now one "now" for the
  whole test run (`OnceLock`); the temporal suite: 27 unit, 27 integration, all passed.

Linux (bd58c61): clippy clean; 33 binaries, 671 passed, 0 failed.

## Round 2: edge and odd input (not clean; the count starts again)

Checked: `icons` set to `true`, `5`, `"NERD"`, `" nerd "` (the last read as nerd, the rest said
with emoji, by `Icons::of`); `x` on paths UnifyTerm 0.35 refuses.

Found in the code, 1:

1. On UnifyTerm 0.35, `x` refused a file whose name holds a control character (Linux and macOS
   allow a line end in a name) or whose path is over 8 KiB: UnifyTerm does not take such a path,
   and the plugin no longer opened it itself, though 0.1.0 did. One-off (the one caller), edge:
   the behaviour before was not kept for every input. Now the kit says whether UnifyTerm takes a
   path (`rpc::host_opens`: whole, at most 8 KiB, no control character), `open_path` uses it, and
   files opens a path UnifyTerm does not take itself, as before 0.35. Test: the kit's unit test
   now checks `host_opens` (a line end, 9 KiB, a relative path: no; a plain whole path: yes).
   The files side is one condition; a test of it would open the file on the test machine.

Risk of new faults: a plain path goes to UnifyTerm as before (the 0.35 test passes unchanged).

Round 2's record named `true`, `5`, `"NERD"` and `" nerd "` as checked before a test held them;
the test now does (`icons_are_emoji_unless_the_settings_ask_for_a_nerd_font_s`: emoji for the
first three, Nerd for the last), so the claim is now backed (0dbc8a8).

## Round 3: the real host (clean, 1 of 3)

Checked: `ut plugin check` of a local UnifyTerm 0.33 build on the plugin: "files 0.1.1", every
view and action listed, nothing refused, no warning, exit 0. The `icons` setting changes no part
of the manifest (it is read only where rows are made).

Found: nothing.

Tests: Windows (0dbc8a8): fmt, clippy, xtask check clean; workspace 33 binaries, 665 passed, 3
failed: git `a_round_the_time_runs_out_on_is_made_up_by_the_next`, github
`no_runs_a_failed_read_and_a_slow_one_are_said`, mcp
`a_call_with_no_answer_in_time_is_cancelled_and_leaves_no_process` (the load-only list; their
crates unchanged; alone 20.7 s, 17.6 s, 15.2 s, passed). Linux (0dbc8a8): clippy clean; 33
binaries, 671 passed, 0 failed.

## Round 4: the mechanism reaches every place (clean, 2 of 3)

Checked: every place an icon is written takes the setting (`icon(.., icons)` or `icons.pick`):
the files rows, the Places rows, the Found rows, the details title, the folder list in the
details, the Places details' list (12 call sites, by search; no emoji written elsewhere but the
emoji table itself and the `▶` line mark). Every name or extension with its own emoji (102) has
its own Nerd icon too (a script over both tables: 0 left to the plain file icon). A test now
shows the Nerd icons in the details title (`\u{e7a8} main.rs`) and the Found rows (guide.md
`\u{e73e}`, main.rs `\u{e7a8}`) (b20f3ee): adding checks, not changing code.

Found: nothing.

Tests: Windows (b20f3ee): fmt, clippy, xtask check clean; 33 binaries, 665 passed, 3 failed:
feishu `the_demo_world_shows_its_chats_of_today_and_keeps_a_reply` ("not said in time": the
sync notice not reached within the wait), git `a_round_the_time_runs_out_on_is_made_up_by_the_next`
and `a_run_for_tools_reads_when_asked`; feishu and git unchanged on this branch (`git diff main`
empty for both); alone 0.7 s, 18.5 s, 17.8 s, passed. The load-only kind (inferred from the
timeouts and the passes alone). macOS on Apple silicon (b20f3ee, a temporary clone): clippy
clean; 33 binaries, 670 passed, 0 failed.

## Round 5: error paths and repeatability (clean, 3 of 3)

Checked: files' suite 3 times in a row: 36 unit and 39 integration passed each time; the `x`
test 10 times: 10 passed. A refused `host/open` reaches the person as one line ("UnifyTerm
refused host/open: ..."), no trace. The README's "before 0.35 ... on Windows it does" against
UnifyTerm's `docs/plan-plugins.md` section 4: before 0.33 UnifyTerm stops a plugin with
`taskkill /T`, from 0.33 with its job; both end what the plugin opened on Windows; 0.34 lets a
plugin leave the job, which `opener` does not ask. So the sentence holds for every host before
0.35.

Found: nothing.

Tests: Linux (24078dc): fmt, clippy clean; 33 binaries, 671 passed, 0 failed. Windows (24078dc):
clippy, xtask check clean; 33 binaries, 661 passed, 7 failed, all waits run out: feishu
`with_no_chats_the_count_is_told_once_and_a_long_list_is_shown_as_it_fills` and
`when_a_search_holds_more_than_it_gives_each_chat_is_read` ("not said in time"), git
`a_round_the_time_runs_out_on_is_made_up_by_the_next` (repositories "unreadable" when the round's
time ran out), github `unifyterm_0_26_opens_a_pull_request_s_actions_as_a_timeline` and
`the_runs_of_the_repositories_named_older_hosts_and_nothing_to_show` (still "Reading ..."), mcp
`a_call_with_no_answer_in_time_is_cancelled_and_leaves_no_process` (13.4 s) and
`reading_your_servers_secrets_is_in_a_calls_time` (10.4 s). feishu, git, github and mcp are
unchanged on this branch (`git diff main` empty); alone each passed (3.1 s, 1.4 s, 19.3 s,
2.4 s, 0.9 s, 16.4 s, 6.9 s). The load-only kind (inferred from the messages and the passes
alone); making these tests steady is listed as work apart.

## Result

Accepted: rounds 3, 4 and 5 clean in a row (after rounds 1 and 2; round 2 found one fault in
the code, fixed in 9289571).
