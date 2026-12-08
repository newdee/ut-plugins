# unifyterm-mcp

MCP servers in [UnifyTerm](https://github.com/newdee/unifyterm) ("MCP 服务管理" in Chinese): the
MCP servers your agents are set up with (Claude Code, Claude Desktop, Codex, Cursor, Windsurf,
VS Code, Gemini CLI) and the ones you add, in one table. For each server: which agents have it,
whether it answers, and what it says it does (its instructions and its tools). Agents read the
same through two tools, so an agent can learn of a server another agent has; and, where you allow
it, call a tool of a server you opened to calls.

The plugin finds, probes and tells. It never decides when a server is used: the agent does. It
only reads the agents' files; it never writes them. It starts a server only when you press a key,
or when an agent calls a server you opened.

## Needs

- UnifyTerm 0.15.0 or later (tables); 0.21.0 for your own servers; 0.25.0 for the numbers above
  the table. `ut plugin install` needs 0.13.0. Calls: UnifyTerm 0.30.0 (a tool's
  `waitSeconds`, `person/confirm`, `maybeSent`); an older one gives a call 6 s and asks nobody, so
  a tool that may change or delete things is not called.
- Nothing else: the plugin speaks MCP itself.

## Install

With UnifyTerm 0.15.0 or later: `ut plugin install mcp`.

By hand: download the program for your system from the
[releases](https://github.com/newdee/ut-plugins/releases) and check it against `SHA256SUMS.txt`,
or build it (`cargo build --release -p unifyterm-mcp`); on macOS and Linux `chmod +x` it, and on
macOS remove the quarantine mark (`xattr -d com.apple.quarantine unifyterm-mcp-*`). Then:

```
ut plugin check -- /path/to/unifyterm-mcp
ut plugin add mcp -- /path/to/unifyterm-mcp
```

The settings, all optional:

```toml
[plugins.mcp]
command = ["/path/to/unifyterm-mcp"]

[plugins.mcp.settings]
probe_seconds = 20   # how long one probe may take (5 to 50, default 20)
locale = "zh-CN"     # over UnifyTerm's language
# home = "/home/me"         # the folder the agents' files are read under (default: your home)
# app_data = "C:/Users/me/AppData/Roaming"   # Windows' %APPDATA% under it (default: yours)
```

To show the plugin without your agents' servers (made-up agents' files and pretend servers),
see [demo/](demo/).

## Where it looks

| Agent | File | Servers under |
|---|---|---|
| Claude Code | `~/.claude.json` | `mcpServers`; each project's `projects.<folder>.mcpServers` |
| Claude Code | `<folder>/.mcp.json` of each project in `~/.claude.json` | `mcpServers` |
| Claude Desktop | `claude_desktop_config.json` in `%APPDATA%\Claude` or `~/Library/Application Support/Claude` | `mcpServers` |
| Codex | `~/.codex/config.toml` | `[mcp_servers.<name>]` |
| Cursor | `~/.cursor/mcp.json` | `mcpServers` |
| Windsurf | `~/.codeium/windsurf/mcp_config.json` | `mcpServers` |
| VS Code | `mcp.json` in `%APPDATA%\Code\User`, `~/Library/Application Support/Code/User` or `~/.config/Code/User` | `servers` |
| Gemini CLI | `~/.gemini/settings.json` | `mcpServers` |

A file that is missing is nothing. A file that does not read is a row of its own, with why. The JSON files may have comments, commas before a closing bracket (as VS Code writes them) and a byte order mark.
Two configurations that reach the same thing (the same command with the same arguments, or the
same address) are one row, with every agent that has it. A project's server is named with its
project: `review · shop`.

**A project's `.mcp.json` comes with a repository: its command is someone else's.** The plugin
probes such a server only when Claude Code has approved it for that project
(`enabledMcpjsonServers` or `enableAllProjectMcpServers`); until then the row says "not approved".
A server an agent turned off (`enabled = false` in Codex, `disabled: true` elsewhere) says "off" and
is not probed either.

## What it does

| In UnifyTerm | What the plugin does |
|---|---|
| Servers | A table: name, state, transport (stdio, http, sse), used by (the agents, and "you"), tools, calls ("on" for a server open to agents' calls), when probed. Filters: All, Ready, Needs you, Not probed. A search finds a server by name, agent or address. With UnifyTerm 0.32, the number of rows beside each filter too. |
| States | not probed; probing; ready (green); failed (red, with why); needs sign-in (yellow: the server wants the agent's own sign-in, which the plugin cannot do); changed since probed (the configuration changed); not approved (yellow); off; incomplete (red: the configuration gives no command and no address); not probed in this version (`sse`, `ws`, a type not known); file unreadable (red). |
| Details | The state and why; transport; how it is reached (the command's program, or the address without its user, query and any part of its path over 16 characters: a key is often there); used by; each source (agent, file, place); the names of its environment variables and headers, never their values; then what the server said: its name, title, version, protocol version, its description and instructions as it wrote them, and each tool with its first lines and the server's hints (read only, destructive). A description from an older probe is marked so. |
| Numbers (UnifyTerm 0.25) | Above the table: servers, ready, need you, tools. |
| `p` Probe | Asks the server at the cursor who it is and what tools it has, in the background: the row says "probing", then what came of it. |
| `P` Probe all | Probes every server that may be probed, four at a time. |
| `R` Read again | Reads the agents' files again. |
| `c` Agents may call | Opens the server at the cursor to agents' calls, or closes it. Every server starts closed. A server whose configuration changes is closed again (what you opened was that command or address). Details say "Calls: on" or "off". |
| Your servers (UnifyTerm 0.21) | Add a server by its Streamable HTTP address and, if it needs one, a token (sent as `Authorization: Bearer`). UnifyTerm keeps both as secrets; the plugin keeps only their names. An added server is probed at once. |
| Agents | `ut mcp` gives agents `mcp_servers` (every server: agents, state, why it failed, its instructions and tool names) and `mcp_tools` (one server's instructions and tools in full, with their input schemas). When the list of every server would pass 4 MiB, `mcp_servers` leaves out the instructions and tool names and says so. Both only read what your probes kept; a run for agents refuses to probe or to change your list. With `agents = "send"` for this plugin, also `mcp_call` (below). UnifyTerm marks what they give as other people's words. |

## Calls (0.2.0)

`mcp_call {server, tool, arguments}` calls one tool of one server. It goes through only when all
three say yes:

1. **You let this plugin send**: `agents = "send"` under `[plugins.mcp]`. Until then UnifyTerm does
   not even list `mcp_call`. UnifyTerm counts its calls with every send (`agents_most`, 20 an hour
   unless you set more). A call that may have been done (no answer in time, the tool answered an
   error) counts too; one refused before it went does not.
2. **You opened the server**: `c` on its row. And its last probe answered, with this configuration
   (a server changed since is probed again first: its tools may differ).
3. **For a tool that may change or delete things, you say yes, each time.** MCP says a tool may,
   unless its server marks it read-only (`readOnlyHint`) or harmless (`destructiveHint: false`).
   The question comes up in your agent's own window (MCP elicitation), with the server, the tool
   and the arguments (shortened to fit UnifyTerm's 500 characters). No answer in 2 minutes is no.
   An agent whose program shows no questions gets "nothing was called".

The call connects as a probe does, in the era its probe found, sends `tools/call`, and disconnects.
Over HTTP in the 2026-07-28 era it carries the headers the specification asks for: `Mcp-Name`, and
`Mcp-Param-…` for arguments the tool marks `x-mcp-header` (a value that is not plain ASCII as
`=?base64?…?=`). The answer is the server's: its texts, other content named ("[image, image/png,
8 bytes]"), its structured content when no text gives it; at most 4 MiB; no key of the
configuration. A request the tool cannot answer in time is cancelled (stdio:
`notifications/cancelled`; HTTP: the request closed) and the answer says it may have been done. A
tool that asks for more input (`input_required`) is not followed in 0.2.0.

## How it probes

A probe connects, asks, and disconnects, within `probe_seconds` (20). It speaks both eras of MCP:
2026-07-28 first (`server/discover`), and a server that does not speak it is asked the 2025-11-25
way (`initialize`, offering 2025-11-25 and taking the version it answers with), as the
specification's versioning page says a client does. Then `tools/list`, every page. What is kept of
a server's words has bounds, so that one server cannot fill what is shown or given: names, titles
and versions 200 characters; a description, instructions and each tool's description 32 KiB
characters (cut with `…`); at most 1000 tools and 2 MiB of tools in all; a tool's input schema
over 64 KiB, or a tool name over 200 characters (no MCP name is), is left out.

- **stdio**: the command, its arguments and its environment as the agent's file gives them, with
  `${NAME}` and `${NAME:-default}` filled in from the environment as that agent fills them (Gemini
  CLI's `$NAME` too; Codex fills in nothing). On Windows a command found as `.cmd` or `.bat` on
  PATH (`npx`) runs as such. When the probe ends, the command and every process it started are
  ended (`taskkill /T` on Windows; its process group on macOS and Linux), and so are the ones of a
  probe cut short when UnifyTerm ends the plugin.
- **Streamable HTTP**: posted with the configuration's headers (Codex's `bearer_token_env_var` and
  `env_http_headers` read from the environment); an answer as JSON or as an event stream; a legacy
  session is ended afterwards (`DELETE`, given 1 s). Through UnifyTerm's proxy, else the
  environment's; a server on this machine (`localhost`, `127.0.0.1`, `::1`) never through one.
- **Not probed**: the HTTP+SSE transport of 2024-11-05 (`sse`) and WebSocket. **Not used**: Claude
  Code's `headersHelper` (a command the plugin does not run: the server is probed without those
  headers, and details say so); VS Code's `${input:…}` values (VS Code keeps them: the probe says
  the value is not set).

Every value of the configuration's environment and headers, and the address's user, password,
query and long path parts, is taken out of a reason before it is shown or kept. A command's
arguments are never shown, but a server that quotes them in its errors is not stopped from it: put
keys in the environment. What a probe found is kept in the plugin's folder
(`probes.json`), with where the server was found and a digest of the configuration it was of; a
failed probe keeps the last good description, marked old. A probe stays with the server it was
of: when another server of the same name takes its id, that one shows as not probed.

Here, on Windows: the agents' files of a real machine (15 servers in three agents' files) were read
in 15 to 22 milliseconds; a real stdio server answered a probe in the 2025-11-25 era with 16 tools.

## Tests

`cargo test -p unifyterm-mcp` runs the plugin as UnifyTerm 0.30, 0.28, 0.20 and `ut mcp` start it,
with UnifyTerm's own client and secrets (`unifyterm-plugin`, `unifyterm-secrets` v0.30.0); calls
also through `ut mcp`'s own code (its toolbox: the send journal, the question, the wait), over made-up
agents' files in a folder of the test's own, against a pretend server (`examples/fake_mcp.rs`): of
either era or both, over stdio and HTTP, slow, crashing, paged, with a token, wanting a sign-in,
leaking its key on its errors, flooding its output and errors, and starting a child of its own;
and calls: read-only, destructive (the person asked by a driver that answers yes or no), failing
with a key, wanting input, giving pictures, too slow (cancelled), with `x-mcp-header`s over HTTP.
No test reads the real home folder.
