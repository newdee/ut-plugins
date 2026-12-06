# git 0.1.1: many presses of R are one

## Why

Found in tailscale 0.1.0's acceptance (`docs/acceptance-tailscale-0.1.0.md`, the second count, round 1): of the seven plugins that read in the background, git 0.1.0 and tailscale took one wake per rest, so wakes queued while a round ran made rounds one after another. The person's standing rule: a fault found in one place is looked for everywhere and fixed together.

## The fault, and the fix

- **The fault:** in a window's run, `R` reads a round itself (within the action's 50 s) and, when repositories are left unread, wakes the background's rounds to read the rest at once. Each such press queued a wake; the loop took one per rest, so after several presses it ran rounds back to back, without the pause it keeps between rounds (`pause_after`: many repositories are not read without rest). Reached only when one round's 50 s do not read every repository (hundreds of slow ones) and `R` is pressed more than once.
- Classified: common (two of seven loops); structural (the same loop written seven times). Fixed at the shared point made for it in tailscale 0.1.0: the kit's `rpc::rest(woken, pause)`, now used by git's `watch` (`git/src/main.rs`). The kit's unit test holds `rest` (ten wakes: one rest at once, then the full pause; a run ended: false).
- Not held by a plugin test of git: reaching the path needs a round that runs out of its 50 s with repositories left (the slow git takes 5 s a repository, 8 at once: over 80 repositories and minutes a test). Held by the kit's test and by reading the one call.
- New risk: none for one wake (one press: one round more, as before); the run's end (every sender dropped) still ends the loop; nothing else in git changed (`git diff git-v0.1.0 -- git/src`: the import and the loop's end).

## The tests made to hold on a busy machine

In tailscale 0.1.0's acceptance, two of git's plugin tests failed in 2 of 6 runs of the whole workspace (and 0 of 5 runs alone, 0 of 4 beside other plugins' tests): `a_fetch_asks_nothing_on_the_terminal_and_a_failure_is_named` ("Reading the repositories…": it pressed `u` before the first round had read) and `a_round_the_time_runs_out_on_is_made_up_by_the_next` (four of 16 slow repositories "unreadable": each given 8 s for 5 s of work).
- Classified: common to every test that starts a window's run and asks at once (three tests); an edge left out of the tests, not of the plugin: a person sees the rows before pressing a key. Fixed at the shared point, the tests' `World::start`: a window's run is asked until its first read is done (`first_read`, up to a minute), as UnifyTerm shows "Reading…" until then.
- The slow-repository test keeps its 3 s of room by design (UnifyTerm's 8 s for an answer, a fair 4 s, 5 s a repository): a machine that stalls longer than 3 s can still fail it. Left as it is, said here.

Shannon's methods used: similar problem (tailscale's fix, the five loops that were right); inversion (what must hold for `R` to cost one round: the wakes that came during it count as one).

## Before the rounds

- git: unit 13, plugin 8 passed; clippy 0; `cargo xtask check --tag git-v0.1.1`: the notes found.
