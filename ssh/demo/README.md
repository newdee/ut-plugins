# Demo: the plugin with a made-up SSH folder

Use this to show or record the plugin without your own SSH config and keys. The plugin runs as
usual, but its `folder` setting names a made-up SSH folder, and its `ssh` and `ssh_add` settings
name `fake_ssh` (the pretend `ssh` and `ssh-add` of the tests). Nothing logs in anywhere.

- [`ssh/`](ssh/) is the made-up folder: `config` includes `conf.d/work` and `conf.d/home`, so the
  Hosts tree has 3 groups (`work`, `home`, `config`) and 8 hosts. `db-1` is reached through the
  jump host `bastion`; `db-tunnel` has a forward (`L 15432`), shown in Tunnels.
- 3 public keys (`*.pub`), made for this demo only (their private halves were thrown away):
  their comments are `lin@example.com`, `deploy@example.com` and `backup@example.com`. The Keys
  view shows which hosts use each.
- [`agent.txt`](agent.txt) is what the pretend `ssh-add -l` answers: the agent holds 2 of the 3
  keys.
- [`banners.ps1`](banners.ps1) answers on 127.0.0.1 ports 2201 to 2203 with an SSH server's
  first line, so `bastion`, `web-1`, `web-2` and `db-tunnel` probe as reachable. `nas`, `pi` and
  `git` (192.0.2.x and `git.example.com`, kept for examples) give "no answer".

Warning: while the settings name the made-up folder and `fake_ssh`, the plugin shows nothing of
your own hosts. Remove the settings to go back. The details of a host show the path of the file
it is written in: put the copy at a path that shows nothing of you, for example `C:/demo/ssh` or
`/tmp/ssh-demo/ssh`. `c` (Connect) and `o` (Quick connect) open a tab running `fake_ssh`, which
only says "nothing to do".

1. Build the pretend ssh: `cargo build --example fake_ssh -p unifyterm-ssh`.
   It is `target/debug/examples/fake_ssh` (`fake_ssh.exe` on Windows).
2. Copy the folder `ssh/demo/ssh` and the file `ssh/demo/agent.txt` to a new, empty folder, for
   example `/tmp/ssh-demo/`.
3. Start the banners in a terminal of their own (PowerShell 7, `pwsh`, on any system); they end
   after 10 minutes:

   ```sh
   pwsh ssh/demo/banners.ps1
   ```

4. Set the plugin's settings in UnifyTerm's settings:

   ```toml
   [plugins.ssh.settings]
   folder = "/tmp/ssh-demo/ssh"
   ssh = ["/path/to/target/debug/examples/fake_ssh", "--as", "ssh", "--log", "/tmp/ssh-demo/calls.log"]
   ssh_add = ["/path/to/target/debug/examples/fake_ssh", "--as", "ssh-add", "--log", "/tmp/ssh-demo/calls.log", "--agent", "/tmp/ssh-demo/agent.txt"]
   ```

5. Restart the plugin (or UnifyTerm). `P` probes every host (a few seconds; the 192.0.2.x ones
   last). In Tunnels, `s` on `db-tunnel` starts it (running, green) and `x` stops it. Keys shows
   the fingerprints and which keys the agent holds.
6. To start again, remove the plugin's `probes.json` and `tunnels.json` (in its data folder).
