# rss 0.2.1, ics 0.1.2: `manifest/changed` (UnifyTerm 0.20)

UnifyTerm 0.20.0 takes a notice `manifest/changed` that carries the whole manifest (asked of the unifyterm pane, keepane #63; landed #64, out #65):

- UnifyTerm checks it as it checks the hello, and then uses its views, filters, actions and tools.
- What the person is on stays.
- Older UnifyTerm passes over the notice.

What changed:

- `kit::rpc::Peer::manifest_changed`.
- rss: after `add` and `remove`, the whole manifest is sent.
  - To UnifyTerm 0.20 or later (`Hello::host_at_least(0, 20)`), the note no longer says "once the plugin starts again".
  - To an older UnifyTerm, it still does.
- ics: after `add` and `remove`, the whole manifest is sent. ics's notes said nothing of a start again; its README did, and now says both.
- The test client (`unifyterm-plugin`, and `-secrets` for ics) is at tag `v0.20.0` in all 6 plugins. The READMEs and the docker test's header say so.

## Round 1 (clean 1): tests, the mechanism alive

- **Mutations**: 7 made, 7 caught.
  - M1: rss add tells nothing.
  - M2: rss remove tells nothing.
  - M3: every UnifyTerm taken as 0.20. Caught by the 0.14 test's note.
  - M4: none taken as 0.20.
  - M5: ics add tells nothing.
  - M6: ics remove tells nothing.
  - M7: the notice misnamed in kit.
- **Test**: fmt 0, clippy 0; the workspace 200 passed, 0 failed, 7 ignored.
- **New tests**:
  - rss: started as UnifyTerm 0.20, a feed added.
    - The note is "Added News: 1 article(s), 1 unread".
    - The client's manifest has the filter `News` and `remove` with the choice `News`, and no key of it is taken.
    - Removed, the filter goes, and `remove` too, as none is left.
    - UnifyTerm's client logged nothing of the notice, so it was taken whole.
  - ics: the existing add-and-remove test checks the manifest after each.
    - Added: filters `Work`, `Home`, and `remove` offered.
    - Removed: `Work` alone, and no `remove`.

## Round 2 (clean 2): docs against code, the change as a whole

- **The note's suffix**: only UnifyTerm older than 0.20 gets it (M3, M4).
- **`x` goes when none is left**: tested in rss and ics.
- **Sent after initialize was answered, as UnifyTerm asks**: the notice is sent only in `add` and `remove`, which are actions, and an action comes after the hello.
- **Cargo.lock** changes rss's and ics's versions, and the unifyterm crates from 0.19.0 to 0.20.0.
- **Private scan** of the diff and the notes: 0 found.
- **`cargo xtask check`**: passed for `rss-v0.2.1` and for `ics-v0.1.2`.

## Round 3 (clean 3): the same thing again, and the code's locks

- **Test**: the rss and ics tests 3 times. All exit 0, and the lines are the same, times taken out.
- **Review**:
  - rss sends the manifest after the add's locks (`list`, `feeds`, `read`) are let go.
  - ics sends it after `cals` is let go: the `push` is a guard of its own, and `remove`'s block ends before.
  - So `manifest_of`, which takes `list` (rss) or `cals` (ics), never waits on a lock its own thread holds.

Accepted: rounds 1, 2 and 3 clean in a row. CI on the commit before the tags.
