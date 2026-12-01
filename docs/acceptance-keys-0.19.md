# UnifyTerm's own list of the keys it takes; github 0.1.1

What changed:

- kit: `rpc::keys_taken` and its copy of UnifyTerm 0.16's keys are gone.
- Every plugin's tests: they now ask `unifyterm_plugin::keys::taken_in` (UnifyTerm 0.19.0).
  - That list is UnifyTerm's own. UnifyTerm tests its key handling against it, so the list cannot drift from what the window does.
  - The test client (`unifyterm-plugin`, and `unifyterm-secrets` for ics) moved to the tag `v0.19.0` in all 6 plugins.
  - Cargo.lock now holds one version of each unifyterm crate (it held 0.14, 0.16 and 0.17).
- github 0.1.1: `comment` is on `C` (it was `c`).

Only github's program changes. The other plugins' changes are in their tests and READMEs, so they get no release.

## Before round 1: what the switch found

1. **github `c` never commented.** `taken_in` said:
   - "action comment: c is taken in view inbox (inbox): write something new"
   - the same for view `prs`.
   - UnifyTerm's inbox maps `c` to "something new" in every part of the view (`inbox/keys.rs`, `(_, Some('c')) => Step::New`). The 8 cached versions 0.10, 0.11, 0.12, 0.14, 0.15, 0.16, 0.17 and 0.19 all have that line.
   - github has no view action that takes writing, so UnifyTerm said "nothing new is written in this view" (`write_new`).
   - kit's copy missed it: it had no rule for an inbox.
   - Kind: common. It is the same cause as procs `k` in 0.2.0: a plugin guessed which keys UnifyTerm takes. The root fix is the one list (above).
   - This one place: an edge case, fixed where it stands.
   - Fix: `C`. No inbox key handling and no `host_takes` in the 8 cached versions names `C`. For 0.13 and 0.18 (not cached) this is an inference: both 0.12 and 0.14 leave `C` to the plugin, and 0.18 only added Ctrl-click on links.
   - The comment could still be written in 0.1.0: `4` (the writing part), then `i`. That goes on as before.
2. **Building against 0.19:**
   - `ActionRunParams` has a new field, `items`. feishu and github tests name every field, so they did not build: `items: None` was added at 6 places.
   - ics used `unifyterm-secrets` 0.14 with the 0.19 client (two `Keeper` types): moved to 0.19.
   - These were build errors, not findings.

## Round 1 (counted 0): tests, and the mechanism alive

- Test: `cargo fmt --check` 0, `cargo clippy --workspace --all-targets --locked -D warnings` 0, `cargo test --workspace --locked`: 190 passed, 0 failed, 7 ignored.
- Mutations: 8 made, 8 caught. The script `mutate.ps1` sets one key, runs that package's tests and puts the file back.
  - K1: github comment back to `c`.
  - K2: procs end `x`→`k` (table, item).
  - K3: feishu reply `r`→`c` (inbox, thread).
  - K4: ics add `a`→`t` (agenda, view).
  - K5: rss star `s`→`j` (inbox, item).
  - K6: docker logs `l`→`s` (table, item).
  - K7: docker refresh `R`→`c` (table, view).
  - K8: rss read all `A`→`l` (inbox, view).
  - kit's copy would have missed K4, K7 and K8: it had no rule for a calendar and none for a view's actions.
- Round 1 was clean, but round 2 found something, so round 1 is not counted.

## Round 2 (not counted): docs against code

- Finding: `kit/src/lib.rs` still said `rpc` holds "the keys UnifyTerm takes before an action's". Fixed: it now points to `unifyterm_plugin::keys`.
- The READMEs' "as UnifyTerm 0.14 runs it" is the version the tests say in their hello (0.14.0). The client's tag (0.19.0) is named beside it. Both are true; no change.

## Round 3 (not counted): every manifest a plugin sends

- Mutations: 3 made, 2 caught at first.
  - K9: feishu refresh `R`→`t`, a key taken only in a calendar: caught. The tests' manifest has the calendar.
  - K11: github approve `a`→`V` (conversation, select lines): caught.
  - K10: ics remove `x`→`q`: **not caught**.
- Why K10 escaped: ics offers `remove` only once a calendar was added in UnifyTerm (`main.rs`, "a choice with nothing to choose is refused"). The keys were checked on the first manifest, which has no `remove`.
- Same kind elsewhere?
  - docker and procs add their charts by host version, and are checked as 0.16 (K2, K6).
  - feishu adds the calendar by a setting, and K9 shows it is in the test's manifest.
  - ics was the only gap.
- Fix: the ics test also asks `taken_in` of the manifest after a calendar is added (where `remove` is). K10 rerun: caught by `a_calendar_added_keeps_its_link_sealed_and_can_be_removed`.

## Round A (clean 1): boundaries

- Test: fmt 0, clippy 0; 190 passed, 0 failed, 7 ignored.
- Review:
  - All 27 action keys of the 6 plugins are one character (`taken_in` skips longer ones), and every action has a key.
  - Every docker action names `views: [containers]`, so nothing stands on the Logs view opened from a row.
  - github's manifest does not depend on the host's version, so the one tested is the one sent.

## Round B (clean 2): the same twice, and the release notes against UnifyTerm's code

- Test: the whole workspace twice more. Both exit 0, and the 15 lines of results are the same, line for line (times taken out).
- Review of `github/docs/release-0.1.1.md`:
  - "nothing new is written in this view": `plugin_view.rs` in 0.11 and in 0.19.
  - "`4`, then `i`": `4` is the writing part (`Zone::ALL[3]`). There `i` or Enter starts the answer with the first thread action that takes writing, which is `comment`.

## Round C (clean 3): the change itself

- Cargo.lock adds no package. Its 5 new versions are github 0.1.1 and `unifyterm-plugin`, `-secrets`, `-process` and `-history` at 0.19.0, which replace 0.14, 0.16 and 0.17.
- Private names, ids and addresses in the diff and the notes: 0 found.
- The whole diff was read. The 4-line `taken_in` check repeats in 8 tests. Sharing it would need a crate of its own for tests, so it stays. This is not counted as a finding.

Accepted: rounds A, B and C clean in a row.

## Left as they are

- docker, procs, feishu, rss and ics get no release: their programs did not change.
