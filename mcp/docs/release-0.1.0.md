The MCP servers plugin for [UnifyTerm](https://github.com/newdee/unifyterm) ("MCP 服务管理"), its first release: the MCP servers of your agents and your own, whether each answers, and what each says it does, for you and for agents.

## New

- **Servers**: one table of the MCP servers set up in Claude Code (the user's, each project's own, and each project's `.mcp.json`), Claude Desktop, Codex, Cursor, Windsurf, VS Code and Gemini CLI. The same command or address in two agents is one row, with every agent that has it; a project's server is named with its project (`review · shop`). Columns: name, state, transport, used by, tools, when probed. Filters: All, Ready, Needs you, Not probed.
- **`p` probe** the server at the cursor, **`P` probe all** (four at a time), **`R`** read the agents' files again. A probe asks the server who it is and what tools it has, in the background, then disconnects.
- **Both eras of MCP**: 2026-07-28 (`server/discover`) first, then 2025-11-25 and before (`initialize`). Over stdio and Streamable HTTP (JSON or event-stream answers).
- **Details**: what the server says of itself, as it wrote it: name, title, version, protocol version, description, instructions, and each tool with its first lines and the server's hints (read only, destructive); each source (agent, file, place); the names of its environment variables and headers.
- **States**: ready, failed (with why: did not start, no answer in time, ended with what it wrote, an error, an HTTP status, not reachable, a variable not set), needs sign-in, changed since probed, not approved, off, incomplete (no command and no address), not probed in this version, file unreadable.
- **Your servers** (UnifyTerm 0.21): add a server by its address and an optional token; UnifyTerm keeps both as secrets. Probed at once.
- **Agents**: `ut mcp` gives `mcp_servers` (every server, its state, its instructions and tool names) and `mcp_tools` (one server's instructions, and its tools with their input schemas). They only read what your probes kept: an agent never starts a server.
- With UnifyTerm 0.25: numbers above the table (servers, ready, need you, tools).

## Safe by default

- The agents' files are only read, never written. A server is started only when you press `p` or `P`.
- A project's `.mcp.json` server is probed only after Claude Code has approved it; a server an agent turned off is not probed.
- Keys stay hidden: environment and header values, and an address's user, query and long path parts, are never shown, kept or given to agents; a reason that quotes one has it taken out.
- A run for agents only reads: it refuses to probe or to change your list, whatever it is asked.
- A probe leaves no process: the command and every process it started are ended, also when UnifyTerm ends the plugin during a probe.
- One server cannot flood the plugin: what it writes is read as it is used (a line of its errors at most 1,000 bytes), and what is kept of its words has bounds (names 200 characters, each text 32 KiB, its tools 2 MiB). A description from a probe stays with the server it was of, even when another server of the same name comes along.

## Not in this version

- Calling a server's tools through the plugin (`mcp_call`): planned for 0.2.0, off by default and turned on by you server by server.
- The HTTP+SSE transport of 2024-11-05 and WebSocket: listed, not probed. Claude Code's `headersHelper` and VS Code's `${input:…}` values are not used.

## Needs

- UnifyTerm 0.15.0 or later; 0.21.0 for your own servers; 0.25.0 for the numbers.

## Install

With UnifyTerm 0.15.0 or later: `ut plugin install mcp`.

By hand: download the program for your system and check it against `SHA256SUMS.txt`. On macOS and Linux, make it runnable (`chmod +x`); on macOS, remove the quarantine mark first: `xattr -d com.apple.quarantine <the program>`. Then:

```
ut plugin check -- /path/to/unifyterm-mcp-0.1.0-<target>
ut plugin add mcp -- /path/to/unifyterm-mcp-0.1.0-<target>
```

Acceptance record: [`docs/acceptance-mcp-0.1.0.md`](https://github.com/newdee/ut-plugins/blob/mcp-v0.1.0/docs/acceptance-mcp-0.1.0.md).
