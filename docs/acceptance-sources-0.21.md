# rss 0.3.0, ics 0.2.0: the sources view (UnifyTerm 0.21)

UnifyTerm 0.21.0 draws a view from the components its plugin names, and has a view of the person's own entries, the sources view (UnifyTerm's `docs/plan-plugins.md`, section 15; agreed with the unifyterm pane, keepane #69 to #75). The design is `docs/design-components.md`.

What changed:

- `kit::sources`: the four requests read (`Asked`, `FieldValue`), and their answers (`Entry`, `listed`, `component`). `kit::rpc`: `keys_taken` and `key_taken` removed; UnifyTerm keeps that list (`keys::taken_in`).
- rss, to UnifyTerm 0.21 or later (`Hello::host_at_least(0, 21)`):
  - The articles view names its components: a list and a detail, no composer.
  - A second view, `feeds` (Sources): `sources/list` (address, name, from, state, read, count), `sources/add` (the add of 0.2.0: read first, a page's feed found), `sources/update` (rename a feed added here; its filter with it, by `manifest/changed`), `sources/remove`.
  - No `x` remove action in the articles view; `a` stays there.
  - Each feed's last read is kept (`feeds.json`'s `read`), and why it failed.
- ics, to UnifyTerm 0.21 or later:
  - A second view, `calendars`: `sources/list` (name, color, the link's secret name for one added here, from, state, read, count), `sources/add` (the link given as a secret UnifyTerm keeps; read first, refused when it reads no ICS calendar), `sources/update` (the color), `sources/remove` (UnifyTerm deletes the secret).
  - A calendar keeps the name of its link's secret (`calendars.json`'s `secret`); one without it is `url:<name>`, as in 0.1.x.
  - No `x` remove action in the calendar view; `a` stays.
- Both: every refusal in the plugin's own words (UnifyTerm 0.21 shows it on the form as written). One gone since it was listed is refused, and the sources view is told to read again. A read that just added an entry clears a failure from before.
- With UnifyTerm 0.20 or older both plugins are as before: one view, `a` and `x`.
- The test client (`unifyterm-plugin`, and `-secrets` for ics) is at tag `v0.21.0` in all 6 plugins.

## Before the rounds: what was found and fixed

- **Refusals not in the plugin's words**: "no feed", "no calendar", "no name" (English only). Common to both plugins (the same `with_context(format!(…))`), an edge (an entry gone since listed, a name of spaces). Now `gone` and `name_needed`, in Chinese and English.
- **A text's mark not replaced**: ics's English `not_added` had `{name:?}`, the code replaces `{name}`. One place, but no test looked at any text's marks: structural. Both plugins' `words.rs` now test every text with marks.
- **"not an ICS file"** (English only) was the state of a calendar that reads no ICS file, and in the status line. One place, an edge. Now `not_an_ics_file`.
- **Mutations, first run**: 29 made, 25 caught. Not caught:
  - R12 (rss remove keeps the feed's failure), I9 (ics fetch error not recorded): no test had them. Tests added: a feed and a calendar that fail, listed as wrong with why; removed; added again.
  - I12 (ics gone does not list again): the test's own timing; the round the old form wakes said `view/changed` first. The test now waits for that round.
  - K2 (an empty id taken as an id): unit test added.
- **A read that adds an entry did not clear a failure from before**: a feed or calendar that failed, removed and added again showed the old failure until the next round. Common to both plugins, an edge. The add now clears it. Each plugin now has two clears (remove, add): each alone is not caught (R12, R15, I14), both removed are caught in both plugins (`mutate-both`).

## Round not counted: mechanism alive

- **Mutations**: 29 made, 28 caught; R12 alone not caught, as above (the add's clear holds it).
- **Test**: the workspace 206 passed, 0 failed, 7 ignored; fmt 0; clippy 0.
- **Found**: `docs/design-components.md` still said "to be settled", and that `y` adds at once (0.22 opens the form). Fixed. So this round does not count.
- Then: rss 0.3.0, ics 0.2.0; the READMEs and the plugins' test notes name tag `v0.21.0`; the rss and ics READMEs no longer say `x` shows with 0.20 "or later".

## Round A: static consistency

- `cargo xtask check`: passed for `rss-v0.3.0` and `ics-v0.2.0`.
- fmt 0, clippy 0 findings; the workspace 206 passed, 0 failed, 7 ignored.
- Private scan of the diff and the new files: 2661 lines, 0 found.
- Every new text of `words.rs` (12 rss, 11 ics) is read by `main.rs`: 0 unused.
- Clean.

## Round B: edges and the same output again

- rss, ics and kit tests 3 times: exit 0 each; the result lines (times taken out, sorted) the same, 72 lines, hash `87-1C-AF-C2-90-C5`.
- Kept files: no `deny_unknown_fields`, so 0.2.x and 0.1.x read the files 0.3.0 and 0.2.0 write.
- **Found**: going back to ics 0.1.x, a calendar added in the Calendars view cannot be read (0.1.x looks for `url:<name>`). Cannot be fixed in the old program; the release notes now say so and what to do. So this round does not count.

## Round C1 (clean 1): static consistency

- `cargo xtask check`: passed for both tags. fmt 0; clippy 0; the workspace 206 passed, 0 failed, 7 ignored.
- Private scan: 2716 lines, 0 found.
- Each line of both release notes held against a test: all held. One had no assertion of its own (a rename to a fixed filter's word refused); the code does it (`others` = the fixed words and the other names). An assertion added; it passed at once. Not a fault: counted clean.

## Round C2 (clean 2): the code's errors, locks and threads

- **Mutations**: 29 made, 28 caught; R12 alone not caught, as before.
- **Locks**, read from the code: every new function takes them in the order the code has (rss read, list, feeds; ics cals, loaded). `gone()` takes none (it only tells UnifyTerm). `manifest_of` is called with none held.
- **Threads**: requests are answered one at a time (`kit::rpc::serve`). The round takes the same locks in the same order as an add.
- **Errors**: an add that cannot be saved takes back what it put in memory. ics leaves the copy it wrote; nothing reads it, and an add of the same name writes it again.
- **Secrets**: removed in the view, the plugin deletes none; the list names `url:<name>` too, so UnifyTerm deletes those.
- Clean.

## Round C3: edges

- A damaged `calendars.json` (a probe test, taken out after): an empty secret's name, a color not offered, an empty name. The plugin starts, lists each, a wrong one says why, and removing works. The color is mended to magenta.
- **Found**: a calendar whose link UnifyTerm lacks was listed as "no link kept for "Odd"": the plugin's own English, the same kind as "not an ICS file" above, which was fixed without looking for more. All the plugins' own sentences searched:
  - To UnifyTerm or agents (no action, no method, no tool, a day as YYYY-MM-DD): left in English.
  - Of the settings, said in the status line since 0.1 (feeds is not a list, not a web address, not a calendar address): not part of this change; left.
  - Of a read, now shown as an entry's state: ics "no link kept for …", rss "{url} is no feed". Common to both plugins, an edge. Now `no_link_kept` (with what to do) and `no_feed_here`, followed by the reader's own reason. rss's status line named the address twice (`{url}: {url} is no feed`); now once.
  - A library's reason (the server said 500, the feed reader's) stays as it is.
- So this round does not count. Tests: ics `a_calendar_whose_link_unifyterm_lost_says_what_to_do`; rss's failing-feed test now checks the words and the address once.
- Also found before the next round: rss's "the page names feeds, but none could be read (…)" (since 0.2.0, and changed here) had no test. Added to the 0.21 test: a page naming a page.

## Round D1 (clean 1): the mechanism alive

- **Mutations**: 32 made (the 29, and R16, R17 rss's words for no feed in the round and in a page's candidate, I15 ics's lost link said in English), 31 caught; R12 alone not caught, as before. Every file put back (each mutation's text found once after).
- fmt 0; clippy 0; the workspace 207 passed, 0 failed, 7 ignored.
- Clean.

## Round D2 (clean 2): static consistency

- `cargo xtask check`: passed for `rss-v0.3.0` and `ics-v0.2.0`.
- Private scan: 2889 lines, 0 found.
- Every field of `words.rs` read by the plugin's code: rss 53, ics 36, 0 unused. (The check first said rss `taken` and `added` were unused: its pattern did not allow a line break between `words` and `.taken`. The check's fault; with `words\s*\.\s*name`, 0.)
- The two new lines of the release notes each have a test (the address once; the lost link with what to do).
- Clean.

## Round D3 (clean 3): edges and the same output again

- rss, ics and kit tests 3 times: exit 0 each; the result lines the same, 73 lines, hash `62-D5-79-DB-5D-5C`.
- A damaged rss folder (a probe test, taken out after): `added.json` with an entry that is no source, `feeds.json` with a `read` that is words. The plugin starts, reads the settings' feed and lists it ("Fine", 2 articles).
- Seen, not of this change: one entry `added.json` cannot read makes the whole file read as empty (`kit::state::load`, by design and tested there: "unreadable: nothing"), and the next save writes over it. `state::save` writes beside and renames, so only a hand or the disk damages it. The same in all 6 plugins since kit began; not changed here. Raised with the user as work of its own.
- Clean.

Accepted: rounds D1, D2 and D3 clean in a row. CI on the commit before the tags.

## Release

- CI on `677cc41`: Windows, macOS, Linux passed. Tags `rss-v0.3.0`, `ics-v0.2.0` on it.
- ics-v0.2.0: released; not a draft, 5 assets, 4 of 4 hashes as `SHA256SUMS.txt` says, the notes in place.
- rss-v0.3.0, first try: the macOS test job cancelled at 15 minutes with no runner named (it never had one). Not the code: rerun.
- rss-v0.3.0, second try: on macOS, ics's `a_calendar_removed_while_it_is_read_is_not_kept_again` counted 3 files in the cache folder, 2 wanted. The same test passed on macOS in CI and in ics's release a few minutes before, on the same code.
  - Why, inferred: the test's calendars are read each second, and each read writes Work's marks again by `state::write_whole` (a `….new` file beside, then renamed). Counted between the two, the folder holds 3.
  - Data for it: a calendar really kept after its removal leaves 2 files more (its `.ics` and `.json`): with the code's check taken out the test lists 4. The failure had 1 more.
  - Not seen: the names of the 3 (the test did not print them). So this is inference.
  - The test hardened on main: it lists the names, says them when it fails, and does not count a `.new` file. With the check taken out it still fails (4 names, 2 calendars); as it is, 5 runs passed. No other test counts a folder.
  - rss's release run rerun from the same tag.
- rss-v0.3.0, third try: the macOS test job cancelled again at 15 minutes with no runner. Rerun.
- rss-v0.3.0, fourth try: every job passed; released. Not a draft, 5 assets, 4 of 4 hashes as `SHA256SUMS.txt` says, the notes in place.
