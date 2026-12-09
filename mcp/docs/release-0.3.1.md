The MCP servers plugin for [UnifyTerm](https://github.com/newdee/unifyterm) ("MCP 服务管理"), 0.3.1: a fix to 0.3.0.

## Fixed

- The details of a server that was probed but never answered (its probe failed, or needed sign-in) no longer say "Never probed. Press p …" under the time of that probe. They now say that no probe has brought back what the server is and what tools it has yet.

## Needs

- UnifyTerm 0.15.0 or later; 0.21.0 for your own servers; 0.25.0 for the numbers; 0.32.0 for the counts beside the filters.
- For calls: UnifyTerm 0.30.0 or later (a tool's `waitSeconds`, `person/confirm`, `maybeSent`). With an older one a call has 6 s, a tool that may destroy is not called (nobody can be asked), and a call that may have been done is not counted.
- For the question: an agent whose MCP client declares and shows elicitation (MCP's questions to the person, in form mode).
## Install

With UnifyTerm 0.15.0 or later: `ut plugin install mcp` (or `ut plugin update mcp`).

By hand: download the program for your system and check it against `SHA256SUMS.txt`. On macOS and Linux, make it runnable (`chmod +x`); on macOS, remove the quarantine mark first: `xattr -d com.apple.quarantine <the program>`. Then:

```
ut plugin check -- /path/to/unifyterm-mcp-0.3.1-<target>
ut plugin add mcp -- /path/to/unifyterm-mcp-0.3.1-<target>
```

Acceptance record: [`docs/acceptance-keys-2026-12-09.md`](https://github.com/newdee/ut-plugins/blob/mcp-v0.3.1/docs/acceptance-keys-2026-12-09.md).
