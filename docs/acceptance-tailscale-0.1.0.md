# tailscale 0.1.0: the machines of your tailnet

## Why

The person's order of 2026-12-05 ("这3个都做，做完发版"), the third of three: a new plugin, a table of the tailnet's machines with numbers, a note when a machine goes online or offline, read with `tailscale status --json`. **The tests' data is made up**: the person's machine names and addresses are private; none is in the tests, the docs or this record (the live checks below print counts only).

## The design, and what it rests on

- **Read:** `tailscale status --json` (the local daemon: 50 ms here for 35 machines), every `refresh_seconds` (10; 5 to 3600) in a window's run; in `ut mcp` when asked, at most every `refresh_seconds`. Parsed as JSON values, a field missing or `null` read as nothing (the github 0.4.0 lesson: one `null` lost a whole read).
- **Kept:** the latest outcome beside the last good read (the github 0.5.0 lesson): the table and its line say the latest; actions use the last good read, as UnifyTerm keeps showing the rows after a refusal (UnifyTerm's source `plugin_view.rs:1059`).
- **Told:** `view/changed` only when what the table shows changed (the byte counters left out of the comparison); the line at the top only when its text or tone changed.
- **Notes:** a machine told online or offline once two reads in a row agree (`HOLD`); the first read and machines new to the tailnet are taken as they are; this machine never; nothing while Tailscale is stopped or unreadable. More than three the same way at once: one note naming them (as rss does for many articles). `notify` and `notify_machines` (by name, MagicDNS name or host name, any case).
- **Actions:** `p` `tailscale ping --c 1 --timeout 5s --until-direct=false <address>` (10 s at most); `c` a tab running the `ssh` setting's command (default `ssh`) and the MagicDNS name; `w` `https://login.tailscale.com/admin/machines/<address>` (`host/open`); `R` wakes the reads (in `ut mcp`: the next ask reads).
- **Hosts:** tables and tabs from UnifyTerm 0.15; `agents: read` from 0.22; numbers and components from 0.25.
- **The command:** the setting, else PATH, else where Tailscale installs it on Windows and macOS (the App Store build's CLI is not on PATH).

Shannon's methods used: similar problem (git 0.1.0's table and background reads, rss's grouped notes, github 0.5.0's latest/good split); simplify (one command, read whole each time, no event stream: the daemon answers in 50 ms); inversion (what would make a note lie: a moment's blip, a stopped daemon taken as every machine offline, this machine's own state, a new machine taken as "came online"; each answered above).

New risk looked at: none outward (reads, a ping, a tab the person confirms, a page); 6 reads a minute of a local daemon; one read at a time (`reading`).

## Before the rounds

- Tests: unit 12 (parse, nulls, a stopped daemon, rows, filters, search, numbers, details, the watch over reads, this machine never told, grouped notes, names; settings' names, last lines, counters), plugin 9 (only what the table shows is news; as UnifyTerm 0.26: the manifest, keys not taken, rows, cells, filters, search, numbers, details; notes after two reads, once, grouped, chosen, off; ping direct and through a relay, no answer, SSH tab, the `ssh` setting, the admin page; unreachable, stopped, needs login, back again, actions on what was read; 0.15, 0.22, 0.25, `ut mcp`, a check; a slow tailscale; the same bytes three times).
- **Found by my tests: online machines were ordered by when they were last seen** (Tailscale may keep an old `LastSeen` on a machine online), not by name as designed. Fixed: the last seen counts only for a machine offline; unit test.
- Found by my tests, my expectations: the order of names in two tests; a test took the plugin's notices for 300 ms after a read and missed a note that came later in the same batch (now taken until nothing more comes).
- **Found against the real tailnet: `p` on a machine reached through a relay said "No answer"** though the pong came (`via DERP(iad) in …ms`): tailscale exits 1 when `--c` pings made no direct path (`--until-direct` is true by default). Classified: one place, an assumption that did not hold (the exit code taken as "answered"). Fixed: `--until-direct=false`. The pretend tailscale now does as tailscale does (a pong `via DERP` exits 1 without the flag); a plugin test pings a relayed machine.
- Live (Windows, the person's tailnet, read only, counts printed, names and addresses never): 35 rows (34 peers and this machine), as `tailscale status` gives (34 peers, 21 online, 1 direct): 本机 1, 在线 21, 离线 13; connection 中继 20, 直连 1; numbers 在线 21, 离线 13, 直连 1, 中继 20, 密钥过期 0; read in 51 ms, again in 0.9 ms; 35 details in 5.6 ms; the line "已连接 · …". Ping after the fix: 21 of 21 online machines answered (12 through a relay) in 28.9 s; an offline one "No answer … timed out" in 5.1 s. `c`: `ssh <name>.….ts.net`.
- Mutations 19: 16 caught at first. Not caught: the byte counters counted as a change (T8), this machine watched (T14: parsing makes it online whenever Tailscale runs, so no plugin test sees it), the line said at every read (T17). Tests added: a plugin test (the traffic alone: nothing said in two reads; a machine now direct: one `view/changed`, no new line), a unit test (this machine online and offline in turn: never told). 3 of 3 caught: 19 of 19.

## The first count

### Round 1 (clean 1): static consistency

- Words 51 of 51 used; constants 13 of 13; every setting the README names is read (`refresh_seconds` 5 to 3600, `notify`, `notify_machines`, `ssh`, `tailscale`; `locale` by the kit's hello). The README and the notes against the code (4213337): the order (this machine, online by name, offline the last seen first), the states and tones, the connection words, which machines the numbers count (keys expired: this machine too), the details left out when not known, two reads (`HOLD`), more than three in one note (`TOLD_ONE_BY_ONE`), the first read and new machines taken as they are, nothing told while stopped, ping 5 s and through a relay, the SSH tab, the admin page, 50 ms (51 ms measured), 5 s a read, the counters not news, the hosts the tests start (0.26, 0.25, 0.22, 0.15, `ut mcp`).
- Workspace: `cargo fmt --check` 0; clippy 0; the tests 337 passed, 0 failed, 7 ignored.

### Round 2 (clean 2): macOS, and reproducibility

- Windows (4213337): the tailscale tests 5 times running: 12 + 9 passed each, 5.5, 5.3, 5.5, 5.1, 5.1 s; each run has the same world give the same bytes three times (`the_same_world_gives_the_same_bytes`).
- The Mac (4213337): clippy (`+1.100.1`, the workspace, `-D warnings`) 0; the tailscale tests 3 times: 12 + 9 passed each, 5.2, 5.1, 5.1 s.
- The Mac's own tailnet (a scratch test on a branch never merged, counts printed only): 34 rows, as its `tailscale status` gives (33 peers, 21 online), the numbers Online 21, Offline 12, Direct 1, Relayed 20, Keys expired 0; one row this machine; 3 of 3 machines online answered a ping. First read 192 ms (the program's first run on macOS). **With `tailscale` not on PATH** (PATH the toolchain, `/usr/bin` and `/bin`): the plugin found the app's own command (`/Applications/Tailscale.app/Contents/MacOS/Tailscale`): 34 rows in 97 ms. Two forms of that run failed first, not the code's: the test program looked for by a name pattern that matched nothing, and cargo run with a PATH that had no rustc.

### Round 3 (found; the count starts again): edges

A scratch test (never merged) over odd input. Found:

1. **Two rows could share an id.** Two peers with the same `ID`, two with none and the same host name, and a peer that is `null` or a text (made into a machine with no id and no name): ids `n1` twice, `twin` twice, `""` twice; `row/get ""` refused ("no id"). Classified: common (every use finds a machine by its id: `row/get`, the actions, the watch over reads); structural: the id's uniqueness was taken from Tailscale's data, not made sure of. Fixed at the one point every machine passes, `parse`: a peer that is not an object is no machine; the id is Tailscale's `ID`, else (none, or one already taken) the machine's key (the peers' map key, this machine's `PublicKey`), else that with a number (`unique`). The github 0.5.0 lesson again (uniqueness belongs at the shared point). New risk: a machine with Tailscale's id keeps it (every earlier test unchanged, ids `n0`…`n5`); one with none is now found by its key, not its name; Tailscale gives every machine an `ID`. Unit test `every_machine_has_its_own_id`.
2. A status with no `BackendState` said "Tailscale is not running ()". Classified: one place, an edge left out. Fixed: "Tailscale is not running" (`not_running_bare`, both languages); unit test.

Held: 2,000 peers: 2,001 rows (345 KB) in 128 ms, a filter and a search 8 ms; control characters in names: line breaks and tabs made spaces by the kit's `one_line`, the rest left to UnifyTerm, which drops them when it draws (UnifyTerm's source `plugin_panel.rs:103`); a status empty, `null`, `[]`, HTML, cut short: each refused with what was wrong; settings `refresh_seconds` 0, `notify` "yes", `notify_machines` 5, `ssh` [] (the default `ssh`), `tailscale` a missing path, [] and 7: each read or refused with why; actions with no item, an empty item, an unknown action, an unknown machine: each refused.

After the fixes: unit 13, plugin 9 passed; clippy 0; mutations on the fixes 4 of 4 caught (the taken check, non-objects, the bare words, the number).

## The second count

### Round 1 (found; the count starts again): code correctness (error paths, resources, concurrency)

Read `main.rs` and `status.rs` whole (77526dc) for error paths, locks and threads. Held: the kit answers one call at a time (`kit/src/rpc.rs` `serve`), so two answers never read at once; `reading` keeps the background's read and an answer's apart; a poisoned lock is taken as it is; `stop` drops the waker and the reads end after the one running; a read is given up after 5 s; a failed or stopped read keeps `good` for the actions.

Found: **`R` pressed many times while a read runs made as many reads, one after another**: each press queues a wake, and the loop took one per rest. Classified: common: of the seven plugins that read in the background, rss, docker, ics, procs and feishu drop the wakes left after one (`while woken.try_recv().is_ok() {}`); git 0.1.0 and tailscale did not. Structural: the same loop written seven times, two of them wrong. Fixed at a shared point: the kit's `rpc::rest(woken, pause)` (waits, wakes that came meanwhile count as one, false when the run ended), used by tailscale; kit unit test; plugin test (after `R` starts a read of 800 ms, four more presses make one read more: 3 reads, not 6; three runs 4.1 to 4.2 s). Mutation (the wakes not dropped): caught. Git 0.1.0 has the same fault (its rounds after `R` while repositories are unread skip the rest it keeps between rounds): to be fixed in git 0.1.1 with `rest`, after this release; the five plugins that are right keep their own line until they next change.

## The third count

### Round 1 (clean 1): static consistency, and the whole workspace (the kit changed)

- Words 52 of 52 used (`not_running_bare` new); no `RecvTimeoutError` left in tailscale; `rpc::rest` used by tailscale only, as recorded. README and notes against b0cb11e: nothing they say changed (`R` reads now; many presses are not a promise either makes).
- Workspace: `cargo fmt --check` 0; clippy 0. The tests, 6 runs of the workspace: 340 passed, 0 failed, 7 ignored in 4 of them; **2 failed in two** (the first, fail-fast, stopped after 124 passed without naming it; the sixth named them): git's `a_round_the_time_runs_out_on_is_made_up_by_the_next` (four of 16 slow repositories "unreadable") and `a_fetch_asks_nothing_on_the_terminal_and_a_failure_is_named` ("Reading the repositories…" when the fetch came). Not the code under acceptance, on these grounds: git's code is as released (`git diff git-v0.1.0 -- git/` empty); the kit's change since then is `rest` and its import, which git does not call; both tests race a time limit with real processes (the first says itself that it "depends on the machine's load"); git's plugin tests alone 5 runs in a row: 8 passed each, 22.7 to 25.2 s. That the machine was busier in those two runs is inference. The count goes on; making git's tests hold under load goes with git 0.1.1.

### Round 2 (clean 2): macOS, and reproducibility

- Windows (b0cb11e): the tailscale and kit tests 5 times running: 13 + 10 + 30 passed each, the plugin tests 5.3 to 5.4 s. The same made-up world in three separate runs of the plugin: the rows (1,018 bytes) and every machine's details (1,698 bytes) gave the same hash each time (`aafb6ee0e945b53e`).
- The Mac (b0cb11e): clippy (`+1.100.1`, the workspace, `-D warnings`) 0; the tailscale tests 3 times: 13 + 10 passed each, 5.2 s; the kit 30 passed.

### Round 3 (clean 3): the mechanisms alive (an input changed, the output changes)

A scratch test (never merged), b0cb11e:
- `refresh_seconds`: unset (10), 2 reads in 11.5 s; 5, 3 reads (at 0, 5 and 10 s).
- `locale`: `en` the filter "Online" keeps 4 of 6, the state "online"; `zh-CN` the filter "在线" keeps 4, the state "在线"; "在线" in an English run is no filter of its own (all 6), as designed. Against the real tailnet (before the rounds) the line said "已连接 · …".
- The host: the numbers answered for 0.25.0, refused for 0.15.0, 0.21.0, 0.22.0, 0.24.0; `agents: read` from 0.22 and the components from 0.25 held by the plugin tests' manifests.
- The settings the plugin tests hold, each caught when broken (mutations above): `notify` (T7), `notify_machines` (T6), `ssh` (T12), the counters not news (T8), the line said once (T17), the relay pong (T10), two reads (T1), many in one note (T2), many wakes one read (W1).

**Acceptance passed: rounds 1 to 3 of the third count clean in a row.**