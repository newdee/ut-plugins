# Demo: the plugin with made-up agents and MCP servers

Use this to show or record the plugin without your agents' real MCP servers. The plugin runs as
usual, but its `home` setting names a made-up home folder, whose agents' files start
`fake_mcp` (the pretend MCP server of the tests). Nothing real is started.

- [`home/`](home/) holds 4 agents' files: Claude Code (`.claude.json`), Cursor
  (`.cursor/mcp.json`), Codex (`.codex/config.toml`) and Gemini CLI (`.gemini/settings.json`).
- 5 servers, all names made up:
  - `pages`: set up in 3 agents (one row, "used by" all 3); answers in MCP's 2026 era, 2 tools.
  - `notes`: in Codex and Gemini CLI; an older server (2025 era), 2 tools.
  - `tasks`: in Claude Code; 7 tools, among them some to call (`c` opens it to agents' calls).
  - `slow-wiki`: in Cursor; answers after 60 s, so its probe fails on time (red).
  - `broken-db`: in Codex; ends at the first question (red, with why).
- The files name the pretend server as `@FAKE_MCP@`: step 3 puts its path in.

Warning: the details of a server show the path of the file it was found in. Put the copy at a
path that shows nothing of you, for example `C:/demo/mcp-home` or `/tmp/mcp-home`, not under
your own home folder.

1. Build the pretend server: `cargo build --example fake_mcp -p unifyterm-mcp`.
   It is `target/debug/examples/fake_mcp` (`fake_mcp.exe` on Windows).
2. Copy the folder `mcp/demo/home` (with its hidden files) to a new place, for example
   `/tmp/mcp-home`.
3. In the copy's 4 files, replace each `@FAKE_MCP@` with the pretend server's full path (on
   Windows with `/`, as `C:/src/ut-plugins/target/debug/examples/fake_mcp.exe`). For example:

   ```sh
   # macOS and Linux
   grep -rl @FAKE_MCP@ /tmp/mcp-home | xargs sed -i.bak "s|@FAKE_MCP@|$PWD/target/debug/examples/fake_mcp|g"
   ```

   ```powershell
   # Windows
   $fake = ("$PWD\target\debug\examples\fake_mcp.exe") -replace '\\', '/'
   Get-ChildItem -Recurse -Force -File C:\demo\mcp-home | ForEach-Object {
       (Get-Content -Raw $_.FullName).Replace('@FAKE_MCP@', $fake) | Set-Content -NoNewline $_.FullName }
   ```

4. Set the plugin's settings in UnifyTerm's settings:

   ```toml
   [plugins.mcp.settings]
   home = "/tmp/mcp-home"
   app_data = "/tmp/mcp-home"   # Windows: else Claude Desktop's and VS Code's real files are read
   probe_seconds = 5            # slow-wiki fails sooner
   ```

5. Restart the plugin (or UnifyTerm). The table lists the 5 servers as "not probed": `P` probes
   them all (a few seconds; slow-wiki at the end). On `pages`, the details show its instructions
   and tools; on `tasks`, `c` opens it to agents' calls.
6. To start again, remove the plugin's `probes.json` (in its data folder) or press `P` again.
