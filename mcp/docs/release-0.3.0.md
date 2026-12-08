The MCP servers plugin for [UnifyTerm](https://github.com/newdee/unifyterm) ("MCP 服务管理"), 0.3.0: the number of servers beside each filter, and a demo.

## Changed

- **Counts beside the filters** (UnifyTerm 0.32): All, Ready, Needs you and Not probed show how many rows they keep, of those a search finds (an agent's file that cannot be read is in All and Needs you).
- "Probing 1 server…", not "1 servers", when `P` has one server to probe.
- **A demo** in the repository: [`mcp/demo/`](https://github.com/newdee/ut-plugins/tree/main/mcp/demo) shows the plugin with made-up agents' files that start the pretend MCP server of the tests.
- Text from outside (names, titles, messages) shown on one line now shows a control character or a direction override as `�` instead of keeping it (from the shared plugin kit): such a character could move the terminal's cursor or turn the text around.
- A file the plugin keeps is written through a temporary file named for the process and the write, so two runs at once (the window's and `ut mcp`'s) never write over each other's half-written file (from the shared plugin kit).
- Tests only: the tests that count the plugin's time take turns with the other tests of their file instead of running beside them, so a busy machine no longer fails them now and then.

## Needs

- UnifyTerm 0.15.0 or later; 0.21.0 for your own servers; 0.25.0 for the numbers; 0.32.0 for the counts beside the filters.
- For calls: UnifyTerm 0.30.0 or later (a tool's `waitSeconds`, `person/confirm`, `maybeSent`). With an older one a call has 6 s, a tool that may destroy is not called (nobody can be asked), and a call that may have been done is not counted.
- For the question: an agent whose MCP client declares and shows elicitation (MCP's questions to the person, in form mode).

## Install

With UnifyTerm 0.15.0 or later: `ut plugin install mcp` (or `ut plugin update mcp`).

By hand: download the program for your system and check it against `SHA256SUMS.txt`. On macOS and Linux, make it runnable (`chmod +x`); on macOS, remove the quarantine mark first: `xattr -d com.apple.quarantine <the program>`. Then:

```
ut plugin check -- /path/to/unifyterm-mcp-0.3.0-<target>
ut plugin add mcp -- /path/to/unifyterm-mcp-0.3.0-<target>
```

Acceptance record: [`docs/acceptance-batch-2026-12-09.md`](https://github.com/newdee/ut-plugins/blob/mcp-v0.3.0/docs/acceptance-batch-2026-12-09.md).
