# Demo: the plugin with a made-up tailnet

Use this to show or record the plugin without your tailnet. The plugin runs as usual, but its
`tailscale` setting names `fake_tailscale` (the pretend tailscale of the tests) in place of
tailscale. Nothing is asked of Tailscale.

- [`status.json`](status.json) is a made-up tailnet, `example.com`: this machine (`atlas`) and 8
  others. birch, ember and grove-nas are reached directly, cedar and harbor-ci through a relay;
  dune-phone, fjord (its key expired) and iris-laptop are offline. Owners are `lin@example.com`,
  `kai@example.com` and tagged devices. Every address is in 100.64.0.0/10 or 192.0.2.0/24 (kept
  for examples); every name is made up.
- [`ping.json`](ping.json) answers `p` (Ping) for the 5 online machines; an offline one gives "No
  answer".
- Offline machines were last seen on 2026-12-08 and 2026-12-09. To show them as recent on a
  later day, change those dates in `status.json`.
- To show a machine going offline or online (the note at the window's foot), change its
  `"Online"` in the folder's `status.json` while the plugin runs.

Warning: while the setting names `fake_tailscale`, the plugin shows nothing of your tailnet.
Remove the setting to go back. Do not press `w` (Admin console) in a recording: it opens
Tailscale's real admin console in your browser. `c` (SSH) runs the `ssh` setting's command on a
made-up name; point `ssh` at a harmless command for the demo, as below.

1. Build the pretend tailscale: `cargo build --example fake_tailscale -p unifyterm-tailscale`.
   It is `target/debug/examples/fake_tailscale` (`fake_tailscale.exe` on Windows).
2. Copy `tailscale/demo/status.json` and `ping.json` to a new, empty folder, for example
   `~/tailscale-demo/`.
3. Set the plugin's settings in UnifyTerm's settings:

   ```toml
   [plugins.tailscale.settings]
   tailscale = ["/path/to/target/debug/examples/fake_tailscale", "--fake-dir", "/home/you/tailscale-demo"]
   ssh = ["echo", "ssh"]   # a tab that only prints the command (Windows: ["cmd", "/c", "echo", "ssh"])
   ```

4. Restart the plugin (or UnifyTerm) and open its Machines view: `p` on cedar shows a ping
   through the relay, on birch a direct one.
5. To start again, copy the two files over the folder's copies and delete its `calls.jsonl`.
