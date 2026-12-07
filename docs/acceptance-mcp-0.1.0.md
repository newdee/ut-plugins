# mcp 0.1.0: the MCP servers of this machine's agents

## Why

The person's request of 2026-12-07: a plugin "MCP 服务管理" that finds the local and remote MCP
servers, and tells people and agents what each says it does; when to call one is the agent's
choice. Decided with the person the same day ("按推荐来吧"): 0.1.0 only reads (find, probe on a key
press, describe, two read-only tools for agents); calling comes in 0.2.0, off by default. Design:
[`design-mcp.md`](design-mcp.md). **The tests' data is made up**: the person's own servers and
configuration are private; none is in the tests, the docs or this record (the live checks below
print counts and states only).

## The design, and what it rests on

- **Find:** only reads the agents' files (Claude Code user, local and project; Claude Desktop;
  Codex; Cursor; Windsurf; VS Code; Gemini CLI), each format from its documentation. One row a
  server: configurations that reach the same thing merged (`servers`), ids unique at one place
  (`unique`, the tailscale lesson).
- **Probe:** only on `p` or `P`, in a thread; 2026-07-28 `server/discover` first, then 2025-11-25
  `initialize`, as the specification's versioning page says; stdio and Streamable HTTP.
- **Kept:** `probes.json`, the latest outcome beside the last good description, with the
  configuration's fingerprint (the github 0.5.0 lesson: a failure does not erase what was good).
- **Trust:** a project's `.mcp.json` server needs Claude Code's approval; a server an agent turned
  off is not probed; an agent's tool never starts a server.
- **Secrets:** every value of env, headers and the address's query is taken out of what is shown,
  kept or given to agents.

Shannon's methods used: similar problem (rss/ics for the person's list, tailscale for ids, github
0.5.0 for latest and good); simplify (no SDK: three requests over stdio lines or HTTP POST);
inversion (what would make the plugin harmful: running a stranger's command, showing a key, leaving
a process, an agent starting a server; each answered above and tested).

## Before the rounds

- Tests: unit 19 (configs 10, client 5, kept 2, main 2), plugin 10.
- **Found by my tests: on Windows a server's own child was left running after a probe.** The probe
  closed the server's input, the server ended by itself, and then `taskkill /T` could not find its
  children through it (the left process held `cargo test` open for 600 s). Classified: common to
  every stdio probe on Windows; structural (the order assumed the parent still ran). Fixed: on
  Windows the tree is ended at once while the server runs; Unix keeps the graceful close and the
  group kill (a group outlives its leader). New risk: a Windows server gets no graceful end; a probe
  only reads, so nothing is lost. Tests now end a left process on failure (`Reaper`), so a failed
  run can no longer hang.
- Found by strict clippy: 13 lints (tests and the pretend server mostly; one collapsible `if` in
  `main.rs`). Fixed.
- **Found on this machine's real files (read only, ids and states printed): eight rows
  `<name>`, `<name> 2` … `<name> 8`** (the real name left out here), one server name in eight projects, told apart
  only by a number. Classified: one place (the name of a project's server); a design gap. Fixed: a
  project's server is named with its project folder (`review · shop`); unit test; plugin tests
  updated. Real run after: 15 rows in 15 ms; one real stdio server probed: ready, 2025-11-25, 16
  tools, its instructions kept; no process left (the 3 of its kind running were older than the
  probe).
- Mutations 25: 23 caught at first. Not caught: M12 (`ut mcp` reading the probes from memory, not
  from the file, so a run for agents started before a probe never sees it) and M25 (the same for the
  person's list). Both test gaps, not code faults: the tests started a new run for agents after each
  change. Tests now keep one run for agents across the window's probe, add and remove. 25 of 25.
- Workspace (a7acabd plus the above): `cargo fmt --check` 0; clippy `-D warnings` 0; tests 369
  passed, 0 failed, 7 ignored. `cargo xtask check --tag mcp-v0.1.0`: package, bin and notes found.

## The first count

### Round 1 (found; the count starts again): static consistency

Words 83 of 83 used; every constant used; the three settings read (`probe_seconds` 5 to 50,
`home`, `app_data`; `locale` by the kit). README, release notes and design against the code.
Found 8, all in the docs, the code right in each:

1. README and design: the legacy era "taking 2025-06-18 or 2025-03-26"; the code takes the version
   the server answers with (a probe only reads; the era is kept and shown). Docs fixed.
2. Design: stdio falls back by "starting again"; the code asks `initialize` of the same process,
   and starts again only for a server that ended at the unknown method.
3. Design: `.cmd` "through `cmd /c`"; the code runs the found path, which Rust starts through
   `cmd.exe` with its own quoting.
4. Design's states: "not probed" also for a changed configuration; the code has "changed since
   probed", and "off" and "file unreadable" were missing.
5. Design: sign-in "401 with `WWW-Authenticate`"; the code takes any 401.
6. Design: the fingerprint left out the working folder, which the code includes.
7. Design: details "say 2 headers, 3 environment names"; the code lists the names.
8. Design's risks: on macOS and Linux a probe's command leads its own process group, so
   UnifyTerm's group kill of a hung plugin does not reach it (read in UnifyTerm's
   `crates/process` `stop`). Now written as a risk left; on Windows UnifyTerm's `taskkill /T`
   reaches it.

### Round 2 (found; the count starts again): edges and odd input

A scratch run (`edges-mcp.ps1`, never merged) over 17 made-up homes with odd agents' files, 2,000
servers in one file, and 14 odd calls; and a pretend server that floods its output and errors.
Found 5:

1. **A server that writes to its errors without a line break grew the plugin's memory without
   end** (`BufReader::lines` reads a whole line). Measured with a pretend server writing 100 MiB
   so (`--flood 100`, new): the plugin's peak 208.2 MiB at a7acabd. Classified: common, the same
   class twice: the errors had no limit, and the output's lines (each up to 16 MiB) were queued
   without a limit. Structural: what a server writes was read as fast as it came, not as fast as
   the probe used it. Fixed: the errors are read through `keep_said` (a line cut at 1,000 bytes,
   the rest passed over); the output's queue holds 4 lines (`sync_channel`), so a server that
   writes faster waits. After: peak 10.8 MiB, ready in 1.06 s. New risk: a server blocked on a
   full queue is ended at the probe's end like any other (checked: no process left); a line of
   its errors over 1,000 bytes is shown cut. Unit test (5 MiB without a break: one line of 1,000
   bytes, then the next lines whole); plugin test (a server flooding 20 MiB: ready, 3 tools).
2. **A configuration with no command or no address said "not probed in this version"**, and
   `"type": "stdio"` with no command said "a transport this plugin does not speak: stdio". The
   row told the person to wait for a version, when the person's file was the problem.
   Classified: common (the JSON reader and the Codex reader); structural (one variant,
   `Reach::Other`, meant both "a type not known" and "nothing to reach"). Fixed: a variant of its
   own, `Reach::Missing`, with the state "incomplete" (red; counted in "Needs you"); Codex's empty
   command and address are missing too, as the JSON reader's already were. Unit tests; the
   failures plugin test (incomplete, its why, not probed, in "Needs you"; a type not known).
3. **A server named with a control character (`\u0001file:0`) took the id of the first unreadable
   file's row**: its details were refused ("No such server"). Classified: one place, structural
   (two id spaces kept apart by a prefix no name was assumed to start with). Fixed at the one point
   ids are made (`unique`): no control character in an id; and names are put on one line
   (`one_line`) where servers are made. Unit test.
4. **A byte order mark, or commas before a closing bracket (VS Code's JSONC), made the file
   unreadable.** Classified: one place (`Read::file`, every agent's file passes it), an edge left
   out. Fixed there: the mark taken off, trailing commas taken out outside strings. Unit test
   (comments, trailing commas, a comma inside a string kept, a mark on a TOML file).
5. A project folder with no name (`""` in `projects`) made the name `p ·`. One place, edge;
   fixed (no project in the name); unit test.

Held: empty home, `null`, `[]`, servers `null` or a list, a cut file, HTML, broken TOML,
`mcp_servers = 5`: no rows or one unreadable row with why, never a refusal; 2,000 servers (140 KB)
read and listed in 70 ms, a search 22 ms, ids all unique; odd calls (no id, an unknown id or
table or action, tools with a number for a name or query, sources with a number for a field, an
unknown source) each refused with why or answered.

Mutations on the fixes: 8 of 8 caught (the mark, the commas, control characters, the empty
project, the incomplete state, the cut line, missing taken as a type, Codex's empty command).

### Round 3 (found; the count starts again): code correctness (error paths, resources, concurrency)

Read `main.rs` (`act`, `probe_and_keep`, `sources_asked`, `add`), `kept.rs`, `tools.rs` and the
client's reading whole, against UnifyTerm's client (`crates/plugin` `client.rs`, `wire.rs`,
`crates/process` `stop`). Held: one probe a server at a time (`probing`); `probes.json` written
under its lock, whole (`state::write_whole`: beside, then renamed); a poisoned lock taken as it is;
UnifyTerm ends a plugin with `taskkill /T` on Windows, which reaches the probes' commands. Found 3:

1. **A probe of the person's server could keep its result after the server was removed.** It asked
   "still in the list?" before it took the probes' lock; a removal between the two took the list
   entry and the (not yet kept) probe, then the probe was kept. A server added again with the same
   name showed that result as its own. Classified: one place; concurrency (a check and its act
   apart). Fixed: asked with the probes held; a removal takes the list entry before the probe, so
   either the probe sees it gone or the removal takes the probe after it is kept. Found by reading;
   no test makes the interleaving (a test hook for it was judged more code than the fix).
2. **A kept probe went with the id, not the server.** Ids are names, numbered in the order found;
   a server of the same name coming earlier (Claude Code read before Claude Desktop) took the id,
   and showed the other server's description as its own old one, and agents read it so. Against
   the decision "a description is the server's own words". Classified: common (all seven readers
   of the probes: rows, details, numbers, the sources view, both tools); structural (an id made for
   showing was used as the probe's key). Fixed at one shared point: a probe keeps the sources it
   was found at, and `kept::of` gives a server its probe only when they share one; `keep` the
   same. The seven readers call `kept::of`. New risk: a server whose every source moved (a renamed
   entry) shows as not probed until probed again; nothing wrong is shown. Unit test (an id passed
   on, the same digest); plugin test (Claude Desktop's `docs` probed, then Claude Code's `docs`:
   not probed, "Never probed.", and agents told it never answered).
3. **One server's words had no bound but the 16 MiB answer line; UnifyTerm reads a plugin's line
   of 8 MiB at most** (`wire.rs` `LINE_MOST`). Details or a tool's answer of such a server is a
   line UnifyTerm does not read: the call waits its 10 s, and the plugin is started again; again at
   every look. Classified: common (every text a server gives: names, description, instructions,
   tools); structural (bounds were set on the schema alone). Fixed where a probe's answer is read:
   names, titles, versions 200 characters; description, instructions, a tool's description 32 KiB
   (cut with `…`); tools 2 MiB in all, then left out (`cut`); a tool name over 200 characters (no
   MCP name: at most 128) left out. And the list of every server (`mcp_servers`) over 4 MiB leaves
   out the instructions and tool names and says so; `mcp_tools` now gives one server's
   instructions (they were only in the list). Unit tests (each bound; the list made to fit).

Mutations on the fixes: 7 of 7 caught after one more check (M40: `mcp_tools`' instructions were
not checked; now they are). The race fix (1) has no mutation test: said above.

## The second count

### Round 4 (found; the count starts again): static consistency, again

The code and docs changed in rounds 2 and 3, so the same angle again (d4634ed). Words 85 of 85
used (the compiler makes both languages whole); every constant and public function used; the
README, design and release notes read line by line against the code: the files and places read,
JSON leniency, merging and project names, approval, the states and their colors, details, numbers,
keys, the person's list, the tools, both eras, the bounds, stdio and HTTP, what is not probed or
used, secrets, what is kept. Workspace: `cargo fmt --check` 0; clippy `-D warnings` 0; tests 376
passed, 0 failed, 7 ignored.

Found 1: **the release notes were written before round 3 and said nothing of it**: `mcp_tools`
"one server's tools", now its instructions too; nothing of the bounds on a server's words, nor of
a probe staying with its server. The notes are what the person reads of the version. Fixed. Noted,
not counted (no claim was wrong): the README's tests did not name the flood (added); it gives no
UnifyTerm version for the tools (0.11), which every version that shows tables (0.15) has.

### Round 5 (clean 1): macOS, and reproducibility

- The Mac (203b979, Rust 1.100.1, a temporary folder, removed after): clippy (the workspace,
  `-D warnings`) 0; the mcp tests 3 times: 25 + 11 passed each, 23 s (with the build), 12 s, 12 s;
  no `fake_mcp` left (`pgrep`).
- Windows (203b979): the mcp tests 5 times: 25 + 11 passed each, 15.0, 14.7, 14.0, 13.9, 14.0 s;
  no `fake_mcp` left.
- The same made-up world (four servers: stdio with an environment key, HTTP with a key in its
  query, a project's server, an incomplete one), three fresh runs each of a window's run (rows in
  four filters, four details, numbers) and a run for agents (both tools): 6,431 bytes each time,
  the same SHA-256 (6C51436CF3E34182…); neither key in any answer.

### Round 6 (found; the count starts again): invariants at every entry

The rules every entry must keep, each followed through every entry that could break it (d4634ed
and the round's fixes):

- **A probe leaves no process.** Entries that start a command: `p`, `P`, a server added. All go
  through `probe_and_keep` and `probe_stdio`; every path ends the command (a start that fails
  returns before one runs; a restart ends the first). Held.
- **Not approved, never started.** The same three entries check `not_probeable`; a server merged
  from an approved and an unapproved source runs with the approved source's environment
  (`found()`), so a `.mcp.json` cannot slip in its own (`NODE_OPTIONS`, say). Held.
- **"probing" always cleared.** Every path of `probe_and_keep` takes it off. Held.
- **A run for agents only reads.** Found: **not held by the plugin**: `action/run` and
  `sources/*` were answered in a run for agents as in the window's; a probe asked there would
  start the server, and an add or remove would write `added.json` from that run's list. Only
  UnifyTerm's not asking kept it. Classified: one rule, two entries; structural (the rule rested
  on the host). Fixed at the plugin's one door (`answer`): refused in a run for agents. Plugin test
  (probe, probe all, the list: refused; nothing started, nothing written).
- **Keys are never shown.** Found: **an address's path was shown whole**, and some services put
  the key there (`/api/mcp/s/<key>/mcp`): in the table's search, details and `reached_by` for
  agents; and a reason quoting the address without its query kept it. Classified: one shared place
  for what is shown (`shown_address`) and one for what is hidden (`secrets_of`); a design gap.
  Fixed with one rule for both (`long_part`, `key_parts`): a path part over 16 characters is shown
  as `…` and hidden in reasons, as are the address's user and password. Left, written as a risk: a
  key in a command's arguments (never shown, but a server may quote it in its errors). Unit tests.

Mutations on the fixes: 3 of 3 caught. mcp tests: 25 + 11 passed; no `fake_mcp` left.

## The third count

### Round 7 (clean 1): the mechanisms live (an input changed, the output changes)

A scratch run (`live-mcp.ps1`, never merged; copies of the programs, 0080a13) over made-up files:

- `probe_seconds` against a server that answers each request after 7 s: 5: "No answer in 5 s"
  (5.7 s); 1 (below the range): the same, 5 s (5.6 s); 50: ready (29.0 s); 999 (above): ready
  (28.9 s); unset: "No answer in 20 s" (20.6 s).
- `${MCP_LIVE_TOOLS:-2}` in a server's arguments: unset, 2 tools; set to 5, 5 tools.
- Filters: All 4 rows; Ready `quick`; Needs you `half` (incomplete), `slow` (failed); Not probed
  `gone`. Search: `qui` 1, `claude` (the agent) 4, `fake_mcp` (the program) 2, `zzz` 0.
- Locale `zh-CN`: 未探测, 配置不完整; a failure "失败: 没能启动: …".
- Workspace: `cargo fmt --check` 0; clippy 0; tests 376 passed, 0 failed, 7 ignored.

Not a fault of the code: the first run counted 2 `fake_mcp` left; the workspace tests ran at the
same time and start the same program. They were gone a moment later with nothing done; the run
again alone, counting by path, left 0 (of the copy) and 0 in all. That they were the tests' is
inferred from those two facts. Later counts here are by path, and not beside other tests.

### Round 8 (clean 2): edges and odd input, again (the code changed after round 2)

The edge run again on 0080a13, with a new home of odd addresses:

- 18 homes: as in round 2, every row and refusal as fixed there (broken entries "incomplete" and
  counted in Needs you; a mark and trailing commas read; `\u0001file:0` its own id, its details
  answered; no project in an empty folder's name). 2,000 servers: 63 ms, a search 24 ms, ids
  unique. The 14 odd calls: each refused with why, or answered.
- Addresses as shown: `http://u:p4ss-word@[::1]:8080/s/abcdefghijklmnopqrstu/mcp?k=v` as
  `http://[::1]:8080/s/…/mcp`; `https://h.example/a@b/c` kept (an `@` in the path is no user);
  a Cyrillic part of 19 characters as `…`; no scheme, `/`, a fragment alone: as they are, less the
  fragment.
- A server flooding 100 MiB, and 300 MiB: ready in 0.97 s and 1.70 s; the plugin's peak 10.7 MiB
  and 11.7 MiB.
- A server of 5,000 tools in pages of 100: 1,000 kept, "left out" said; details 12,785 bytes; peak
  9.9 MiB; 0.47 s.
- No `fake_mcp` of the copy left. mcp tests: 25 + 11 passed; none left.

### Round 9 (found; the count starts again): code correctness of what changed since round 3

Read the code changed after round 3 (the bounded readers, `kept::of`, the guard of a run for
agents, `key_parts`) for error paths, locks and threads. Held: the only nested locks are the
probes then the person's list (`probe_and_keep`); no path holds the list while it takes the
probes, so no deadlock; a server blocked writing to a full queue still ends (Windows: the tree at
once; macOS and Linux: its group after 2 s); the errors' reader passes over a cut line and stops
at an error; the guard covers every `sources/*` and `action/run`.

Found 1: **two readings of an address.** `shown_address` read one with no scheme by a second
branch that kept the path whole, so `h.example/s/<key>/mcp` showed its key; `key_parts` read the
same address by the first way and hid it from reasons. Classified: one place, structural (two
parsers of one thing, apart). Fixed: one reading (`Address::of`) for both. No agent writes an
address without a scheme that works, so it was not seen live. Unit test (no scheme: the user
dropped, a long part hidden, an `@` in the path kept; the parts hidden the same). Mutations 2 of
2 caught. mcp tests 25 + 11 passed; clippy 0; none left.

## The fourth count

### Round 10 (clean 1): macOS, and reproducibility, on the last code

- The Mac (dd1a928, a temporary folder, removed after): clippy (the workspace, `-D warnings`) 0;
  the mcp tests 3 times: 25 + 11 passed each, 22 s (with the build), 11 s, 12 s; no `fake_mcp`
  left.
- Windows (dd1a928): workspace `cargo fmt --check` 0, clippy 0, tests 376 passed, 0 failed, 7
  ignored; then the mcp tests alone 3 times: 25 + 11 passed each, 14.6, 14.5, 13.9 s; none left.
- The made-up world of round 5, three fresh runs: 6,431 bytes each, the same SHA-256 as in round 5
  (6C51436CF3E34182…: no answer of that world changed with rounds 6 to 9); neither key in any
  answer.

### Round 11 (clean 2): secrets, from end to end, on live probes

A scratch sweep (`secrets-mcp.ps1`, never merged; dd1a928) with eight made-up keys in every place a
key sits: an environment value (a stdio server that writes it in its error), an address's
password, a long path part and its query (a live HTTP server that wants a token), the token in a
header, a wrong token, and the path and query of an address nowhere. Probe all, details of each,
numbers, a search; then a run for agents: the list and each server's tools. Searched: every line
the plugin wrote (answers, notes, its errors), both tools' answers and the kept files: 18,639
characters, `probes.json`.

- Each of the 8 keys: not found.
- Controls, so the search could find what is there: the hidden key's mark (`the key … was
  refused`) found; the address as shown (`127.0.0.1:<port>/s/…/mcp`) found.
- States: the stdio server failed with its words, the key as `…`; the HTTP server ready; the
  address nowhere failed, "Could not reach it". The two HTTP configurations of one address (a
  right token and a wrong one) were one row, probed with the first's token: one server, as
  designed (headers are not what makes a server).
- None left. mcp tests 25 + 11 passed; none left.

### Round 12 (clean 3): static consistency (what is declared is used; what the papers say is so)

- Words: 86 fields in `Words`, each used outside `words.rs`; EN and ZH both filled (the compiler
  checks every field).
- Settings: `home`, `app_data`, `probe_seconds` (5 to 50, default 20) each read in `main.rs`;
  README and design say the same range and default.
- Bounds in the README against the code: names 200 (`NAME_MOST`), texts 32 KiB (`WORDS_MOST`),
  tools 1000 (`TOOLS_MOST`) and 2 MiB (`DESCRIPTION_MOST`), a schema 64 KiB (`SCHEMA_MOST`), an
  errors' line 1,000 bytes (`SAID_LINE_MOST`), the agents' list 4 MiB (`LIST_MOST`), a path part
  16 (`PATH_PART_MOST`): all equal.
- Versions: README, release notes 0.15 / 0.21 / 0.25; the code asks `host_at_least(0, 21)` and
  `(0, 25)`.
- The release notes' claims, each against the code and a test: the agents' run refuses (round 6
  test), keys in addresses (rounds 6, 9, 11), no process left (rounds 7, 8, 10), bounds (round 8).
- The 11 plugin tests in the README's list, and the 11 run.
- Not a contradiction, filled in: the design's section 6 (secrets) gave the rule for environment
  and headers only, and section 11 the address's; section 6 now says it too. Words of the design
  only; no claim was wrong, so the round counts.
- mcp tests 25 + 11 passed; none left.

Three rounds in a row with nothing found (10, 11, 12): accepted.
