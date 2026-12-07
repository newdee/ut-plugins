# mcp: a design for the MCP servers plugin

Status: decided by the user on 2026-12-07 (the three choices in section 2); 0.1.0 built to it.
Where the build changed the first draft, this page says so ("Changed in the build").

In one line: the plugin **finds** the MCP servers of this machine's agents and the ones the person
adds, **probes** them when the person asks, and **tells** people and agents what each server says it
does. It never decides when a server is used: the agent does.

## 1. What it solves

| Problem | Today | With the plugin |
|---|---|---|
| Each agent has its own list of servers | Claude Code, Codex, Windsurf, … each keep a file; nobody sees all of them | one table, each server once, with the agents that use it |
| A broken server shows only when an agent starts | an agent prints a connection error at start, or a tool is missing | the table shows the state of the last probe and its reason |
| An agent cannot use a server another agent has | the person copies the configuration by hand | the agent reads the server's description and tools through the plugin (0.1.0); calls it (0.2.0) |
| A remote server has no home | its address lives in one agent's file | the person adds it once, in the plugin's own list |

Not a gain: the description of each tool is already in front of the agent that has the server. The
plugin does not save that agent tokens.

## 2. Decided (user, 2026-12-07)

1. Two steps. 0.1.0 finds, probes and describes, and gives agents two tools that only read.
   0.2.0 adds `mcp_call`.
2. In 0.2.0 calling is off. The person turns it on server by server. A tool the server marks
   destructive asks the person each time.
3. The plugin probes only when the person presses a key. It keeps the last result.

Also decided: name `mcp` (the prefix of the agents' tools); title "MCP 服务管理" in Chinese,
"MCP servers" in English. A server's description is the server's own words. The plugin never writes
one.

## 3. Words

- **Server**: one MCP server, as one configuration starts or reaches it.
- **Source**: where the plugin found a server: an agent's file, or the person's list.
- **Probe**: connect, ask who the server is and what tools it has, disconnect.
- **Description**: what a probe brought back: name, version, `instructions`, tools.

## 4. Finding servers

The plugin only reads agents' files. It never writes them.

| Agent | File (macOS and Linux: `~` is home; Windows: `%USERPROFILE%`, `%APPDATA%`) | Where in it |
|---|---|---|
| Claude Code | `~/.claude.json` | `mcpServers` (user); `projects.<folder>.mcpServers` (local) |
| Claude Code | `<folder>/.mcp.json` for each folder in `projects` | `mcpServers` (project) |
| Claude Desktop | macOS `~/Library/Application Support/Claude/claude_desktop_config.json`; Windows `%APPDATA%\Claude\claude_desktop_config.json` | `mcpServers` |
| Codex | `~/.codex/config.toml` | `[mcp_servers.<name>]` |
| Cursor | `~/.cursor/mcp.json` | `mcpServers` |
| Windsurf | `~/.codeium/windsurf/mcp_config.json` | `mcpServers` |
| VS Code | the user's `mcp.json` | `servers` |
| Gemini CLI | `~/.gemini/settings.json` | `mcpServers` |

Each format is checked against the agent's own documentation when it is written, and tested with a
made-up file. A file that is missing is not an error. A file that does not parse shows as a row in
the failed state, with the reason; the other files still count.

**One server, one row.** Two configurations are the same server when they reach the same thing: the
same address, or the same command with the same arguments. The row lists every source. The id is
made unique at one place (the lesson of tailscale and github: `unique()`).

**The person's list.** A sources view (`kit::sources`), as ics keeps calendars: name, address and
an optional token, both kept in UnifyTerm's secrets (an address often holds a key); the plugin's
file keeps only the secrets' names. Changed in the build: no agent proposals in 0.1.0 (a proposal
carries no secret, and the address is one); an agent can tell the person instead.

**A project's server is named with its project** (`review · shop`). Changed in the build: on a
real machine, eight projects each had a server of the same name, shown as eight rows told apart
only by " 2" to " 8".

**Project servers need the person's trust.** A `.mcp.json` comes with a repository, so its command
is someone else's. The plugin probes such a server only if Claude Code has approved it for that
folder (`enabledMcpjsonServers`, or `enableAllProjectMcpServers`). Otherwise the row shows "not
approved" and the probe key says why it does nothing.

## 5. Probing

A probe runs on a key press (section 7) in a thread of the window's run. The action answers at
once; the row shows "probing"; `view/changed` tells UnifyTerm when the result is in. So the action's
minute is never the limit. Each probe has its own time (setting `probe_seconds`, default 20, 5 to
50).

**Two eras of the protocol.** MCP 2026-07-28 removed `initialize`; a client asks `server/discover`.
Servers of 2025-11-25 and before answer only `initialize`. The plugin speaks both, as the
specification's versioning page says a client does:

1. stdio: send `server/discover`. On an error that is not a known modern error, or no answer in
   5 s, send `initialize` to the same process (offering 2025-11-25, taking the version the server
   answers with: a probe only reads, and the era it answered is kept and shown); a server that
   ended at the unknown method is started again for it.
2. Streamable HTTP: post `server/discover` with the modern headers (`MCP-Protocol-Version`,
   `Mcp-Method`). On a 400 whose body is not a known modern error, post `initialize`, keep the
   `Mcp-Session-Id`, send `notifications/initialized`, and end the session with `DELETE` afterwards.
3. Then `tools/list`, following `nextCursor`, at most 1000 tools and 64 KiB of schema a tool.
   Changed in the build: what is kept of a server's words has bounds (names 200 characters; a
   description, instructions, a tool's description 32 KiB; 2 MiB of tools in all), because
   UnifyTerm reads a plugin's line of 8 MiB at most and one server's words were up to 16 MiB.

The old HTTP+SSE transport of 2024-11-05 (configuration type `sse`) is listed but not probed in
0.1.0: the row says so.

**Starting a command.** The command, its arguments and its environment come from the configuration,
with `${NAME}` and `${NAME:-default}` filled in as the agent fills them. On Windows a command found
as `.cmd` or `.bat` on `PATH` (as `npx` is) runs as such (Rust starts it through `cmd.exe`, with
its own quoting of the arguments). When the probe ends: close the
server's input, wait 2 s, then end the process group (macOS, Linux). Changed in the build: on
Windows the tree is ended at once (`taskkill /T /F`), while the server still runs: a server that
ends by itself when its input closes takes the way to its children with it, and they were left
running (the test caught it). The commands still running when UnifyTerm ends the plugin are ended
too. A probe never leaves a process behind; the tests check it.

**What a probe can find.**

| State | When |
|---|---|
| not probed | never probed |
| changed since probed | the configuration changed since the last probe |
| probing | now |
| ready | answered; N tools |
| failed | did not start, did not answer in time, answered an error; the reason in the plugin's words |
| needs sign-in | HTTP 401: the agent signs in its own way; the plugin cannot |
| not approved | a project server Claude Code has not approved |
| off | an agent turned it off (`enabled = false`, `disabled: true`) |
| incomplete | the configuration gives no command and no address (a known type, or none) |
| not probed in this version | `sse`, `ws`, and types not known |
| file unreadable | a row for an agent's file that does not parse, with why |

**What is kept.** `probes.json` in the plugin's folder, by server id: the time, the state, the
description, the sources it was found at (a probe is a server's only while they share one: an id
passes to another server when one of the same name comes before it; changed in the build), and a
fingerprint of the configuration (transport, command, arguments, working
folder, address; not the environment). A changed fingerprint makes the row "changed since probed"; the old description stays
visible, marked old. The lesson of github 0.5.0 holds: a failed probe does not erase the last good
description.

## 6. Secrets

Configurations hold tokens in `env` and `headers`. The plugin uses them to probe, and shows them
nowhere: not in the table, not in details, not to agents, not in a reason. Details list the names
of the environment variables and headers, never the values. A reason quoted from a library is cut
before it is shown if it contains any value the configuration holds. Changed in the build: an
address holds keys too (its user and password, its query, a long part of its path): one reading of
the address gives what is shown and what is hidden (section 11). A test puts a made-up token in
every place and searches every answer for it.

## 7. The window

One table, `servers`, with `details` (`row/get`).

| Column | Kind | What |
|---|---|---|
| name | text | the server's name in the configuration |
| state | tag | section 5 |
| transport | text | stdio, http, sse |
| used by | text | the agents, and "you" for the person's list |
| tools | number | from the last good probe |
| probed | time | the last probe |

Details of a row: the name, title and version the server gave, where each source is (file and
place), the `instructions` as the server wrote them, then each tool: its name, title, the first
lines of its description, and the hints (read only, destructive). The text is the server's, shown
as it is.

The sources view `added`: the person's list (section 4).

Keys (checked against `unifyterm_plugin::keys::taken` by the tests): `p` probe the server at the
cursor, `P` probe all that may be probed (four at a time), `R` read the agents' files again.

## 8. Agents

Two tools, both `readOnly`. They read `probes.json` and the agents' files; they never start a
server (a tool that only reads must not run a command).

- `mcp_servers {query?}`: each server: id, name, title, version, transport, sources (agent and
  file), state and reason, probed time, `instructions`, and the tools' names.
- `mcp_tools {server, tool?}`: the server's `instructions` and tools: name, title, description,
  input schema, hints. With `tool`, that tool alone. `mcp_servers` over 4 MiB leaves out the
  instructions and tool names, and says so.

A server never probed says so, and says the person probes it with `p`. UnifyTerm wraps every tool's
answer as other people's words; the descriptions are exactly that.

No `"agents": "read"` on the table: the two tools give more (the schemas) and the same rows.

## 9. 0.2.0: calling (not built in 0.1.0)

- `mcp_call {server, tool, arguments}`: `sends: true`, so UnifyTerm lists it only when the person
  sets `agents = "send"` for the plugin; then the plugin itself refuses servers the person has not
  turned on (a key in the window).
- A tool with `destructiveHint` asks the person each time (how is settled with UnifyTerm then).
- **Open:** UnifyTerm waits 10 s for any call (`CALL_WAIT`, `crates/plugin/src/client.rs`) and
  restarts the plugin when it does not answer. Many MCP tools take longer. Ask UnifyTerm for a
  longer wait a tool declares, before 0.2.0.
- **Risk:** one `mcp_call` reaches every turned-on server. The person's switch per server is the
  only line between them.

## 10. How it is built

- Its own small MCP client (JSON-RPC 2.0 over stdio lines, and over HTTP POST with a JSON or SSE
  answer), synchronous like the rest of the kit, on `ureq`. The official Rust SDK pulls in an async
  runtime for three requests.
- Tests run against `examples/fake_mcp.rs`: a server that answers as the modern era, the legacy
  era, or both; that is slow, crashes, lists many pages, asks for sign-in; over stdio and HTTP.
  Agents' files in the tests are made up. No test reads the real home folder (settings `home` and
  `app_data` point the plugin at the test's folder).
- The test client is the newest UnifyTerm tag (v0.28.0).
- Not read in 0.1.0: agents whose formats were not checked against their documentation (Kiro,
  opencode and others). Each is one reader more when wanted.

## 11. Risks

| Risk | What stops it |
|---|---|
| A probe runs a stranger's command | project servers need Claude Code's approval; probing is a key press |
| A token shows | section 6, with a test; an address shows no user, query or path part over 16 characters (changed in the build: a key in the path, as some services give, showed). Left: a key in a command's arguments, quoted by the server in its errors |
| A run for agents starts a server | refused in the plugin itself (changed in the build: it rested on UnifyTerm never asking) |
| A server's words give the agent orders | UnifyTerm marks tool answers as other people's words; the plugin adds nothing of its own to them |
| A probe leaves a process | ends the tree; tests check the server's own child is gone. Left: on macOS and Linux a probe's command leads a process group of its own (so the plugin can end it with its children); when UnifyTerm kills the plugin without a shutdown (a hang), its group signal does not reach that group. Most stdio servers end when their input closes, which the plugin's death does. On Windows UnifyTerm's `taskkill /T` reaches them. |
| The protocol moves again | both eras now; the era a server answered is kept and shown |
| An agent's file format changes | one reader per agent, each with a test; a file that fails is one failed row |
