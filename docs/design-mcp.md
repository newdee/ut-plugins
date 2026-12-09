# mcp: a design for the MCP servers plugin

Status: decided by the user on 2026-12-07 (the three choices in section 2); 0.1.0 built to it.
0.2.0 (section 9) decided the same day; it needs UnifyTerm 0.30.0, which builds what was asked of it (9.5).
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

A server never probed says so, and says the person probes it with `p`; one probed whose probes never answered says that instead (0.3.1), never "never probed". UnifyTerm wraps every tool's
answer as other people's words; the descriptions are exactly that.

No `"agents": "read"` on the table: the two tools give more (the schemas) and the same rows.

## 9. 0.2.0: calling

Decided by the user on 2026-12-07 (three choices, each the recommended one): the person is asked
in the agent's own window (MCP elicitation); `mcp_call` is a tool that sends; a tool may declare a
wait of up to 5 minutes.

### 9.1 Three gates, all needed

A call goes through only when all three say yes. Each belongs to someone else.

| Gate | Who sets it | Where | Default |
|---|---|---|---|
| The plugin may send | the person | `[plugins.mcp] agents = "send"` (UnifyTerm lists `mcp_call` only then; at most `agents_most` calls an hour, 20 by default) | off |
| This server may be called | the person | the window: `c` on a row turns calling on or off; kept in the plugin's folder (`calls.json`, by server sources, as probes are kept) | off for every server |
| This call, when the tool may destroy | the person, each time | a question in the agent's window (9.3) | asked |

A server that changes after it was turned on (its configuration's fingerprint, section 5) is off
again until the person turns it on again: what the person allowed was that command or address.

### 9.2 `mcp_call {server, tool, arguments}`

- `server` as `mcp_servers` gives it: its id; else the one server whose id or name it is in any
  case (changed in the build: more than one is refused with their ids, not the first found);
  `tool` one of the tools the last probe kept;
  `arguments` an object, passed as it is. The plugin does not check them against the schema: the
  server does, and says what is wrong.
- Refused, with why, when: the server is not turned on; it was never probed, or its configuration
  changed since (probe again: the tools may differ); the tool is not in the last probe; it is a
  kind not probed (`sse`, `ws`); the run is the window's (agents only call).
- A call connects as a probe does (same start of the command, same environment and headers), in
  the era the last probe found, sends `tools/call`, and disconnects. No server is kept running
  between calls in 0.2.0. A server that changed era since answers with an error; probe again.
- The 2026-07-28 era as its specification says: `_meta` with the protocol version and the
  client's capabilities (none) on the request; over HTTP the headers `MCP-Protocol-Version`,
  `Mcp-Method: tools/call`, `Mcp-Name: <tool>`, and `Mcp-Param-<name>` for each argument whose
  schema property carries `x-mcp-header` (a string as it is, an integer in decimal, true or
  false; left out when the argument is missing or null). A value that is not plain ASCII, has
  space at an end, or looks like the sentinel goes as `=?base64?<standard Base64 of UTF-8>?=`. A
  tool whose `x-mcp-header` breaks the rules (empty, not a token, twice, on a `number`, not
  reached through `properties`) is not called over HTTP, as the specification says of listing
  it; a tool whose schema was too big to keep is not called over HTTP either (its headers
  cannot be known).
- A result with `resultType: "input_required"` (the server asks the client for more) is not
  followed in 0.2.0: the answer says the tool wants input this plugin does not give.
- The answer: the server's `content` (text kept; other kinds named, not passed: an image as
  "[image, image/png, 41 bytes]"), its `structuredContent` as JSON text when no text gives it, and `isError` as
  the server set it. Within the plugin's line (8 MiB at UnifyTerm): cut at 4 MiB with a note.
  Every key the configuration holds is taken out of the answer, as from a reason.
- Requests the server makes during the call (sampling, its own elicitation, roots) are answered
  "not supported" in 0.2.0 (over HTTP in the legacy era they are not answered: the plugin offers
  no capability, so a server keeping to the specification asks none).
- One run for agents does one request at a time (the kit's loop): a long call holds that run's
  next request. UnifyTerm's client waits for each call too, so little is lost.

### 9.3 Asking the person

A tool may destroy unless its server says otherwise: MCP's `destructiveHint` is true by default
when `readOnlyHint` is false. So the plugin asks for every tool with no hints, every tool marked
destructive, and never for a tool marked `readOnlyHint: true` or `destructiveHint: false`. The
hints are the server's word; the person turned that server on.

Asking is UnifyTerm's (asked for, 9.5): the plugin asks the host `person/confirm {message}`;
`ut mcp` passes it to the agent's client as MCP `elicitation/create`; the client shows it. The
message says: the server, the tool, its title, "the server says it may change or delete things",
and the arguments as compact JSON. UnifyTerm shows at most 500 characters ("<plugin title>
(<name>) asks: " before them), so the plugin shortens the arguments to the room the rest leaves
(changed in the build: 2,000 characters first, which UnifyTerm would have cut, frame and all).
Accept is yes; decline, cancel or no answer in 2
minutes is no. A client that did not declare elicitation gets no question, and neither does a UnifyTerm before
0.30: the call is refused, "the person cannot be asked here (the agent shows no questions, or
UnifyTerm is older than 0.30): nothing was called". The window run never asks (agents only call).

### 9.4 Time

- A tool declares how long it may take (9.5); `mcp_call` declares 300 s.
- The plugin's own deadline for the request is the declared wait less 15 s; with a UnifyTerm that
  reads no `waitSeconds`, 6 s (its wait is 10; ending the server takes up to 3 s after the
  request, and answering a moment). Changed in the build: 8 s first, and under load the end of
  the server took the answer past UnifyTerm's 10 s. Reading a server of the person's from
  UnifyTerm's secrets (address, token) is in that time (changed in the build: it was before it,
  up to 10 s more). Past it the plugin sends `notifications/cancelled
  {requestId}` (stdio; the specification's way) or closes the request (HTTP: closing the stream
  is the cancel there), ends the command, and answers: "no answer in N s; it may have been done:
  look before you call it again".
- The time the person takes to answer a question does not count (UnifyTerm stops the clock while
  it asks, 9.5).

### 9.5 Asked of UnifyTerm (agreed for 0.30.0)

1. **A tool's wait**: `"waitSeconds": 1..300` in a manifest's tool entry; none is 10 (as now);
   over 300 is refused (`Manifest::check`: the tool is left out, with why). Past it the answer
   says the call may have been done, and the send stays counted; the plugin is not restarted:
   its late answer is dropped, and the run's next call waits behind the one still running. Older hosts ignore the field
   and wait 10 s: with them the plugin gives a call 6 s.
2. **Asking the person from a tool**: plugin to host `person/confirm {message}` answered
   `{"answer": "yes" | "no" | "cannot"}`. In `ut mcp`: `elicitation/create` to the client when it
   declared `elicitation`, else `cannot`; the wait's clock stops while asking; a limit of 2
   minutes. The message shown with the plugin's name first (a plugin cannot speak as UnifyTerm),
   cut at 500 characters. One ask per tool call, only while an agent's call to that plugin runs;
   any other ask, and any ask in a window run, is `cannot`. A UnifyTerm before 0.30 answers
   -32601 "person/confirm: not offered": the plugin takes any error as `cannot`.
3. **The send lock**: held while counting and writing, not while the tool runs, so one long call
   does not hold every other agent's send (the turn waits 30 s today). The hour's most still holds:
   a call reserves its place under the lock and the line is written after it.
4. **A call that may have been done** (asked in the build): an error answer may carry
   `"maybeSent": true`. The plugin sets it when the request went and no answer says what became of
   it (its own deadline, the server ended, a broken connection, HTTP 5xx, an answer not MCP), and
   when the tool ran and answered `isError`. UnifyTerm then counts the send, as for its own
   timeout, and does not say "did not send". A refusal before the request, a JSON-RPC error, HTTP
   4xx and `input_required` say nothing was done: not counted.

### 9.6 Risks

| Risk | What stops it |
|---|---|
| One `mcp_call` reaches every turned-on server | the person turns servers on one by one; a changed server is off again |
| A server lies in its hints (marks a destructive tool read-only) | the person turned that server on; the hints are shown in details, so the person sees the claim |
| An agent sends a key in its arguments to the wrong server | not stopped; arguments are the agent's; keys the configuration holds are taken out of answers only |
| A long call is cut and was done anyway | the answer says it may have been done, and the send is counted (`maybeSent`) |
| The agent's client gives up before 300 s (its own tool timeout); `ut mcp` passes no cancel on | the plugin still ends the call at 285 s and the send is counted; the agent may not see the answer |
| An agent without elicitation | destructive calls refused; read-only ones go through |

## 10. How it is built

- Its own small MCP client (JSON-RPC 2.0 over stdio lines, and over HTTP POST with a JSON or SSE
  answer), synchronous like the rest of the kit, on `ureq`. The official Rust SDK pulls in an async
  runtime for three requests.
- Tests run against `examples/fake_mcp.rs`: a server that answers as the modern era, the legacy
  era, or both; that is slow, crashes, lists many pages, asks for sign-in; over stdio and HTTP.
  Agents' files in the tests are made up. No test reads the real home folder (settings `home` and
  `app_data` point the plugin at the test's folder).
- The test client is the newest UnifyTerm tag (v0.30.0). Calls are also tested through its
  `tools::Toolbox`, the code of `ut mcp` itself: listing by `agents`, the person's question as
  shown, the send journal (counted, `maybeSent`, not counted), the tool's wait.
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
