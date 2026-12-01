# rss 0.2.0: feeds added and removed in the window

What was asked:

- A key to add a feed.
- The interaction was first shown as an HTML demo, and the user accepted it.
- The demo's suggestion was taken too: given a site's page, the plugin finds the feed in it.

What changed:

- `feeds.rs`:
  - `Source` gains `added`, and is kept as JSON.
  - `is_web` (with the `url` crate, already in Cargo.lock).
  - `discover`: a page's `<link rel="alternate">` feeds, made whole against the page's address.
- `main.rs`:
  - The list of feeds (sources and names) is behind a lock, `List`.
  - `add`: the form; read first; a page's feed found.
  - `remove`: only a feed added here.
  - `added.json`.
  - `forget_gone`, one place for dropping the marks of articles gone.
  - `reload_added`, for the agents' run.
  - `Filter::Gone`.
  - `name_for`: the fixed filters' words are reserved.
- `tools.rs`: the agents' run reads `added.json` again, after `feeds.json`.
- `words.rs`.

## The design, against UnifyTerm

- UnifyTerm's runtime asks one plugin one thing at a time, and an action may take 1 minute (`ACTION_WAIT`). So reading a page and then up to 3 of its feeds, 8 s each, fits.
- A form that fails stays, with what was written, and the error is the note. A form that succeeds closes (`plugin_view.rs`, `answered`).
- While it runs, UnifyTerm shows its own "sending…", not the plugin's words (the demo showed the plugin's).
- **Left to UnifyTerm**: a plugin's filters and actions are read once, at start. The protocol has no "the manifest changed" notice.
  - So the filter of a feed added shows from the next start, and `x` is offered from the next start after the first feed is added.
  - Asked of the unifyterm pane as `manifest/changed` (keepane #63), with the user's agreement.

## Round 1 (not counted: the code changed in it): tests, the mechanism alive

- **Test**: the rss tests, 7 + 14 passed.
- **Mutations**: 12 made, 12 caught. R9 did not apply at first, and was rerun against the code as merged.
  - R1: any link, alternate or not.
  - R2: href not made whole.
  - R3: no check for a feed already there.
  - R4: added not kept.
  - R5: added not loaded.
  - R6: a settings feed removed.
  - R7: a filter gone shows all.
  - R8: a page's feed, listed already, read again.
  - R9: marks kept when removed.
  - R10: a name given, taken.
  - R11: remove offered with nothing to remove.
  - R12: the others' names made again.
- **The test's own fault**: the assertion for R8 ("not read again") raced with the round an add wakes, which reads every feed.
  - The data pointed there: the count rose without the code at fault.
  - Fixed in the test: it counts after that round's "synced".
  - The add test then passed 3 times of 3, and R8 was caught again.
- **Code changed**: the two copies of "drop the marks of articles gone" (remove, and the round) became one, `forget_gone`.

## Round A (counted 1, then reset by round B): docs against code

- **Test**: fmt 0, clippy 0; the workspace 198 passed.
- The 24 new words are all used. Two (`taken`, `added`) looked unused to the check, because rustfmt puts `words` and `.taken` on two lines; they are used.
- Checked against the code: 8 s a read; 3 feeds of a page at most; 6 reasons refused; the settings never written; `x` from the next start.
- The form staying is UnifyTerm's own (above).

## Round B (not counted): names

- **Finding**: a feed named, or titled, like a fixed filter ("Unread", "All", "Starred") could never be chosen. `filter()` takes the fixed one first.
  - This was so for the settings' feeds too.
  - Fix: the fixed words are reserved. A name made from a title gets "(2)", and such a name given in the form is refused.
  - Tests: the unit test (`All (2)`, `Unread (2)`; with none reserved, as before), and the form refusing "Unread".
  - Mutations R13 and R14: caught.

## Round C (not counted): the code, its paths and locks

- **Locks**: one order, `read` → `list` → `feeds`.
  - `mark()` holds `read` and tells the count, which reads `list` and `feeds`.
  - `add` takes `list` and `feeds`, then `read` after them.
  - `remove` and `round` take `list` before `feeds`.
  - A round's fetch that comes back for a feed removed meanwhile is passed over.
- **Rollback**: `added.json` that cannot be written undoes the add whole.
- **Finding**: when the time of an action was spent before any of a page's feeds was tried, the refusal ended in "()". Fixed: the reason is added only when there is one.

## Round D (not counted): what else reads the feeds

- **Test**: the workspace, 198 passed.
- **Finding**: the agents' run (`ut mcp`, a process of its own) read `added.json` only when it started. A feed added in the window was not there for agents.
  - The same kind as before: what the window's run writes, the agents' run reads again. It did so for `feeds.json`; now for `added.json` too.
  - Fix: `reload_added` keeps the names of those that stay, lets go those removed, and names new ones by the titles just read. `fresh()` reads `feeds.json` first, then `added.json`.
  - The first try named the feed by its host; that showed the order was wrong.
  - Test: a window's run and an agents' run share one folder. The feed added is seen; the feed removed is not seen, and not read by the agents' run once that run reads the feeds itself (its poll 1 s).
  - Mutation R15 (never reload): caught.
  - Mutation R16 (reload keeps a removed feed): **not caught** at first. The test then gained the read-itself step, and R16 was caught.

## Round E (counted 1, then reset by round F): the same again

- **Test**: fmt 0, clippy 0; the workspace 199 passed, 0 failed, 7 ignored. The rss tests 3 times: the same lines (times taken out).
- **A real blog**, twice, with the release binary:
  - Its home page alone was added in 3.7 s: 20 articles, the feed found in the page.
  - Its feed's address then was refused in 0.0 s, as already there.
  - A page that names no feed was refused in 1.7 s.
  - The two runs gave the same answers, timings aside.
  - Earlier, the feed's address alone was added in 3.9 s.

## Round F (not counted): the change as a whole

- Cargo.lock changes only rss's version and its use of `url`.
- **Finding**: the user's blog's address stood in a unit test (`is_web`), a public file. Replaced with `example.org`. The scan for private names, ids and addresses then found 0.

## Round G (clean 1): the code of the agents' reload

- **Test**: fmt 0, clippy 0; 199 passed, 0 failed, 7 ignored.
- **Review**:
  - `reload_added` takes `list`, then `feeds`, and nothing else is held.
  - With no `added.json`, it lets every added feed go, which is right: the window removed them.
  - With no folder, it does nothing.
  - In `fresh()`, the "no feeds" answer now comes after the files are read; it gives the same answer.

## Round H (clean 2): inputs at the edges

- **Forms**:
  - A form with no fields gives an empty address: no web address (tested).
  - A name of spaces is no name: the feed's title.
- **Pages**:
  - One past 512 KB is read to there; feeds' links stand in the head.
  - A `<link-…>` tag is not a link.
  - A type with parameters (`; charset=utf-8`) is still a feed's type (tested).
- **Saved files**:
  - `added.json` with an entry twice gives one feed.
  - An entry that is no web address is passed over.
  - A broken file reads as none (kit's `state::load`).
- **A page's feed**: one that sends a page again is the reason given, and the next is tried.

## Round I (clean 3): CI and the last look

- **Test**: CI on 9664312, Windows, macOS and Linux: 3 of 3 passed.
- **Review**: `cargo xtask check --tag rss-v0.2.0` passed (version, notes). The scan of the diff, the notes and this record for private names, ids and addresses found 0.

Accepted: rounds G, H and I clean in a row.

## Left as they are

- **A feed's address is kept as written** (`http://` and `https://` of one feed are two), and a page's relative link is made whole against the address given, not the one it was sent on to.
- **A private feed's address** (a token in it) is kept in `added.json` as it would be in the settings: plain text in the plugin's folder. ics keeps calendar links as secrets, because such a link reads the whole calendar.
- **UnifyTerm's manifest**: a new filter shows, and `x` is offered, from the next start, until UnifyTerm takes a "manifest changed" notice.
