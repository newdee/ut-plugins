# rss 0.4.0, ics 0.3.0: agents read and propose (UnifyTerm 0.22)

UnifyTerm 0.22.0 (`docs/plan-plugins.md` section 16; keepane #76 to #83) makes agents' tools of a plugin's views: `<plugin>_read` for a view with `"agents": "read"`, and `<plugin>_propose` for a sources view with `"proposals": true` (requests `sources/propose`, `sources/decline`; `sources/list` answers `proposals`; `sources/add` may take one). The person decided: rss's agents read the articles, never the feeds' addresses.

What changed:

- `kit::sources`: `Asked` reads `proposal` and `by`; `listed` answers the proposals; `component` says `proposals`. `Proposals`: kept in the plugin's folder (`proposals.json`), by view, at most 50 a view, each change with the file's lock held (`<file>.lock`, made only if absent; one older than 10 s taken over); `watch` reads the file each 2 s and tells each new proposal once.
- rss, to UnifyTerm 0.22 or later:
  - The articles view says `"agents": "read"`; the Sources view does not. The plugin's own tools are not offered (UnifyTerm's `rss_read` does what both did; its `read` is a name UnifyTerm keeps then).
  - Started for agents, `items/list` and `thread/get` read what the window's run keeps first (`tools::fresh`), and reading an article marks nothing.
  - `sources/propose`: a feed checked as an add is (a web address, not a feed already, the name free, not proposed already), not read; refused in the plugin's words. `sources/decline`; `sources/add` with a proposal lets it go. The window's run tells each new proposal (`view/changed`, `notify`: "<by> proposes a feed", the address).
  - Older UnifyTerm: the own tool `articles`'s `feed` matches names only, no longer addresses.
  - `feeds::host` (a feed's name when it has none) no longer keeps a name and key before `@`.
- ics, to UnifyTerm 0.22 or later: `sources/propose` (a name and a color; the link is the person's), `sources/decline`, `sources/add` with a proposal; the window's run tells each new one. Its own `calendar_events` stays (any day, 1 to 31 days); the calendar view is not opened to `ics_read`.
- The test client is at tag `v0.22.0` in all 6 plugins (0.22.1 changes only how its client passes a refusal on; the tests read the refusal's own message).

## Before the rounds: what was found and fixed

- **rss's own tool `read`**: a name UnifyTerm keeps once a view says `"agents": "read"`. Decided: with 0.22, the made `rss_read` stands for both own tools.
- **An agent reading an article would mark it read**, and the run for agents would write `marks.json` (the window's run keeps it). Not marked when started for agents.
- **The run for agents proposed from an old list** (`propose` read `added.json` again, not `feeds.json`): a feed the window just added was named by its host. The re-reading of `tools::fresh` is now one function (`reload_kept`), used by both. A test caught it the first time it ran.
- **`feeds::host` kept a name and key before `@`** (`https://me:key@host/feed` named `me:key@host`): shown in the window, and read by agents. Since rss began; one function every name comes through. Fixed and tested (`a_host_names_a_feed`).
- **Mutations, first run**: 21 made, 19 caught. P7 (agents' lists not read again) and P21 (the own tool's `feed` matching addresses) had no test; both added. A first P21 test asserted a filter of "127.0.0.1" finds nothing, but a feed with no name is named by its host: the test's own belief, changed to a piece of the path.

## Round 1 (clean 1): the mechanism alive

- **Mutations**: 22 made (P1 to P21, H1), 21 caught. P11 (`propose` not reading the window's files again) was not: the P7 test, moved before it, had read them. The code is right (an agent may propose without listing first); the test lacked a case. Added: the window removes a feed, the run for agents proposes it at once. P11 rerun: caught. A check's fault, not the code's: counted.
- fmt 0; clippy 0; the workspace 216 passed, 0 failed, 7 ignored.

## Round 2 (clean 2): static consistency

- `cargo xtask check` passed for `rss-v0.4.0` and `ics-v0.3.0`. Private scan: 14584 lines, 0 found. Every field of `words.rs` read: rss 58, ics 40.
- The README says `rss_read`'s `query` finds a title's words or a feed's name: rss had no test of `query` at all (the window's `/` search uses it since 0.1). Added (a title in any case, a feed's name, never an address); it passed at once. A check's gap: counted.

## Round 3: edges

- Two writers of `proposals.json` at once (a probe, 2 threads × 20): 20 of 40 kept, 3 times of 3. Each change read, changed and wrote the file with no lock, so one wrote over another's change. In use: the window's run declining while a run for agents proposes, or two agents' runs at once. **Found**, so this round does not count. Fixed: the file's lock around each change (`Lock`); test `writers_at_once_lose_nothing_and_an_old_lock_is_taken_over` (4 × 10, all 40 kept; a lock 60 s old taken over).

## Round 4 (clean 1): the mechanism alive

- **Mutations**: 24 made (the 22, L1 no lock, L2 an old lock never taken over), 24 caught.
- fmt 0; clippy 0; the workspace 217 passed, 0 failed, 7 ignored.

## Round 5 (clean 2): static consistency

- `cargo xtask check` passed for both tags. Private scan: 14892 lines, 0 found. Every field of `words.rs` read: rss 58, ics 40, 0 unused.
- Each line of the notes and READMEs held against a test: at most 50 (P4), an agent's read marks nothing (P6), no address to agents (the view's `agents`, `query`), the link never an agent's (ics), proposed already (P10, P17), `feed` by name (P21).

## Round 6 (clean 3): edges and the same output again

- kit, rss and ics tests 3 times: exit 0 each; the result lines the same, 83 lines, hash `85-F3-A9-7D-EE-DB`.
- A damaged `proposals.json` (a probe, taken out after): moved aside as `proposals.json.unreadable-…` and said; none listed; a new proposal kept.

Accepted: rounds 4, 5 and 6 clean in a row. CI on the commit before the tags.

## CI on `d0a97d1`, and rounds 7 to 9

- macOS: `cargo` could not fetch the `unifyterm-plugin` git dependency ("failed to fetch into …/git/db/unifyterm-…"). The network's, not the code's.
- Windows: **found**: `writers_at_once_lose_nothing_and_an_old_lock_is_taken_over` failed: making the lock was refused "Access is denied (os error 5)". On Windows a file just deleted is "delete pending" while another handle is open on it (here another writer reading the lock's time), and making it again is refused so, not "exists". Here, 1 run of 40 failed the same way. One place (only `Lock::take` makes a file only if absent); a Windows state not handled. Fixed: refused as not allowed is busy, waited for within the 3 s; longer, said as it is. 0 of 60 runs failed after.
- The test catches the branch taken out only by chance (about 1 run in 40): no sure guard of it.

### Round 7 (clean 1): the mechanism alive

- Mutations 24 made, 24 caught. fmt 0; clippy 0; the workspace 217 passed, 0 failed, 7 ignored.

### Round 8 (clean 2): static consistency

- `cargo xtask check` passed for both tags. Private scan of the commit and the change: 2077 lines, 0 found. The change is the 9 lines of the branch; its words say what it does.

### Round 9 (clean 3): the same output again

- kit, rss and ics tests 3 times: exit 0 each, 83 lines, hash `85-F3-A9-7D-EE-DB` (as in round 6).
- The writers' test 40 times: 0 failed.

Accepted again: rounds 7, 8 and 9 clean in a row.
