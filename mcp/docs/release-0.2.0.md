The MCP servers plugin for [UnifyTerm](https://github.com/newdee/unifyterm) ("MCP 服务管理"), 0.2.0: agents can call a tool of a server you opened, and a tool that may change or delete things asks you first, every time.

## New

- **`mcp_call {server, tool, arguments}`** for agents: calls one tool of one server and gives back the server's answer (its texts, other content named, its structured content), at most 4 MiB, with no key of the configuration in it. Listed only where you let this plugin send (`agents = "send"`); counted with every send (`agents_most`). A call that may have been done (no answer in time, the server ended, the tool answered an error) is counted too and says so; one refused before it went is not.
- **`c` Agents may call**: opens the server at the cursor to agents' calls, or closes it. Every server starts closed. A column "Calls" says "on"; details say "Calls: on" or "off". `mcp_servers` gives `calls`, `mcp_tools` gives `callable`.
- **You are asked before a tool that may destroy**: every tool MCP counts as possibly changing or deleting things (no hints, or `destructiveHint`) asks you in your agent's own window, with the server, the tool and the arguments (shortened to fit the 500 characters UnifyTerm shows). No answer in 2 minutes is no. A tool its server marks read-only or harmless asks nothing.
- **Calls speak both eras**, over stdio and Streamable HTTP. Over HTTP in the 2026-07-28 era with the headers the specification asks for (`Mcp-Name`, `Mcp-Param-…` from `x-mcp-header`, Base64 when a value is not plain ASCII).
- **A call that takes too long is cancelled** (stdio: `notifications/cancelled`; HTTP: the request closed), its server ended, and the answer says it may have been done.

## Changed

- A server that changes after you opened it is closed again: what you opened was that command or address. One that changed since its last probe is probed again before it can be called.
- On Windows a server's process tree is ended once, not twice: a call's end takes less time.
- The bounds on a server's words (2 MiB of tools, 4 MiB of an answer) count the bytes they take in the line to UnifyTerm: a server's control characters (a terminal's colours) take six bytes each there, and could have made the line too long for UnifyTerm (8 MiB). (Since 0.1.0, for tools.)
- A server on this machine (`localhost`, `127.0.0.1`, `::1`) is reached directly, never through UnifyTerm's proxy or the environment's (`ALL_PROXY`): through one, the plugin could not reach it. (Since 0.1.0.)
- A legacy HTTP server that never answers the end of its session (`DELETE`) no longer holds a probe (the row stayed "probing") or a call: the end is given 1 s, and no request to a server goes without a time limit. (Since 0.1.0.)
- A server named in another case than its id, when two servers answer to that name ("DOCS" for "Docs" and "docs"), is refused with their ids, for `mcp_tools` as for `mcp_call`; 0.1.0's `mcp_tools` took the first found.
- The refusal of a run for agents now reads "A run for agents never probes or changes your list" (it may call, it never probes).

## Not in this version

- A tool that asks for more input (`resultType: "input_required"`) is not followed; the answer says so.
- Requests a server makes during a call (sampling, its own questions) are not answered.
- No server is kept running between calls: each call starts or connects anew.

## Needs

- UnifyTerm 0.15.0 or later; 0.21.0 for your own servers; 0.25.0 for the numbers.
- For calls: UnifyTerm 0.30.0 or later (a tool's `waitSeconds`, `person/confirm`, `maybeSent`). With an older one a call has 6 s, a tool that may destroy is not called (nobody can be asked), and a call that may have been done is not counted.
- For the question: an agent whose MCP client declares and shows elicitation (MCP's questions to the person, in form mode).

## Install

With UnifyTerm 0.15.0 or later: `ut plugin install mcp` (or `ut plugin update mcp`).

By hand: download the program for your system and check it against `SHA256SUMS.txt`. On macOS and Linux, make it runnable (`chmod +x`); on macOS, remove the quarantine mark first: `xattr -d com.apple.quarantine <the program>`. Then:

```
ut plugin check -- /path/to/unifyterm-mcp-0.2.0-<target>
ut plugin add mcp -- /path/to/unifyterm-mcp-0.2.0-<target>
```

Acceptance record: [`docs/acceptance-mcp-0.2.0.md`](https://github.com/newdee/ut-plugins/blob/mcp-v0.2.0/docs/acceptance-mcp-0.2.0.md).
