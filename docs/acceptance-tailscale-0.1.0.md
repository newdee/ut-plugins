# tailscale 0.1.0: the machines of your tailnet

## Why

The person's order of 2026-12-05 ("这3个都做，做完发版"), the third of three: a new plugin, a table of the tailnet's machines with numbers, a note when a machine goes online or offline, read with `tailscale status --json`. **The tests' data is made up**: the person's machine names and addresses are private; none is in the tests, the docs or this record (the live checks below print counts only).

## The design, and what it rests on

- **Read:** `tailscale status --json` (the local daemon: 50 ms here for 35 machines), every `refresh_seconds` (10; 5 to 3600) in a window's run; in `ut mcp` when asked, at most every `refresh_seconds`. Parsed as JSON values, a field missing or `null` read as nothing (the github 0.4.0 lesson: one `null` lost a whole read).
- **Kept:** the latest outcome beside the last good read (the github 0.5.0 lesson): the table and its line say the latest; actions use the last good read, as UnifyTerm keeps showing the rows after a refusal (uni-term `plugin_view.rs:1059`).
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