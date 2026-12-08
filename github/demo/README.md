# Demo: the plugin with a made-up GitHub

Use this to show or record the plugin without a GitHub account. The plugin runs as usual, but
its `gh` setting names `fake_gh` (the pretend gh of the tests) in place of gh. Nothing goes to
GitHub.

- [`world.json`](world.json) is one made-up repository, `acme/shop` (and `acme/docs`), with
  people `lin`, `wang` and `sun`; you are `me`. All names are made up.
- Notifications: a review asked of you (#214, with a comment, 3 passing checks and its diff), a
  mention (#209), an assigned issue (#205), a release. 3 are unread.
- My PRs: #216 (checks pass, approved) and #212 (checks fail, changes asked).
- The Actions timeline of #212 (`A` on its row): CI run again (ubuntu passed, macOS waited for a
  runner and failed), Lint running, Release waiting.
- Workflow runs: CI failed on `main`, CI running on `two-step-pay`, Release queued, Pages passed.
- The times are 2026-12-09, 07:00 to 09:40 UTC. To show them as recent on a later day, change
  the date in `world.json` (one search and replace of `2026-12-09`).
- An action you confirm (comment, approve, rerun) is written to the folder's `calls.jsonl`; the
  world does not change.

Warning: while the setting names `fake_gh`, the plugin shows nothing of your GitHub. Remove the
setting to go back.

1. Build the pretend gh: `cargo build --example fake_gh -p unifyterm-github`.
   It is `target/debug/examples/fake_gh` (`fake_gh.exe` on Windows).
2. Copy `github/demo/world.json` to a new, empty folder, for example `~/github-demo/`.
3. Set the plugin's settings in UnifyTerm's settings:

   ```toml
   [plugins.github.settings]
   gh = ["/path/to/target/debug/examples/fake_gh", "--fake-dir", "/home/you/github-demo"]
   mark_read = false   # opening a notification then changes nothing in the copy either
   ```

4. Restart the plugin (or UnifyTerm). Open it with Ctrl-Alt-G: the notifications first; `Tab`
   or `[` `]` for My PRs and the runs; `A` on #212 for its Actions timeline.
5. To start again, copy `world.json` over the folder's copy and delete its `calls.jsonl`.

The plugin keeps which notifications you opened in its data folder. The demo's ids (`201` to
`204`) are its own; remove the plugin's data folder after the demo if you want none kept.
