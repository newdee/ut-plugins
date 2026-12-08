# unifyterm-ssh

SSH in [UnifyTerm](https://github.com/newdee/unifyterm): the hosts of your `~/.ssh/config` (and
the files it includes), grouped by the file they are written in; whether each answers; a
connection in a UnifyTerm tab running your system's `ssh`; the tunnels your config declares,
started and stopped from the window; and your public keys, with which ones the agent holds. Agents
read the hosts and the tunnels through two tools.

The plugin never writes your SSH files and never opens a private key file. It makes no terminal
of its own: a connection is a UnifyTerm tab, so host keys, passwords and passphrases are asked by
`ssh` there, and the plugin never sees them. A probe (`p`) opens a TCP connection and reads the
server's first line (its SSH banner); it sends nothing and logs in to nothing.

## Needs

- UnifyTerm 0.15.0 or later (tables, actions that open tabs); 0.25.0 for the tree and the numbers
  above the table. `ut plugin install` needs 0.13.0.
- The OpenSSH client (`ssh`, `ssh-add`): Windows 10 and 11, macOS and Linux have it. Without it
  the hosts, probes and keys still work; connecting, tunnels, OpenSSH's reading in the details and
  the agent's keys do not.

## Install

With UnifyTerm 0.15.0 or later: `ut plugin install ssh`.

By hand: download the program for your system from the
[releases](https://github.com/newdee/ut-plugins/releases) and check it against `SHA256SUMS.txt`,
or build it (`cargo build --release -p unifyterm-ssh`); on macOS and Linux `chmod +x` it, and on
macOS remove the quarantine mark (`xattr -d com.apple.quarantine unifyterm-ssh-*`). Then:

```
ut plugin check -- /path/to/unifyterm-ssh
ut plugin add ssh -- /path/to/unifyterm-ssh
```

The settings, all optional:

```toml
[plugins.ssh.settings]
folder = "~/.ssh"      # where your config and keys are (default ~/.ssh); when set, ssh is run with -F FOLDER/config
probe_seconds = 5      # how long a probe may take (1 to 30, default 5)
ssh = "/usr/bin/ssh"   # else found on PATH; or ["program", "first", "arguments"]
ssh_add = "/usr/bin/ssh-add"
locale = "zh-CN"       # over UnifyTerm's language
```

To show the plugin without your own SSH config and keys (a made-up folder, a pretend `ssh`),
see [demo/](demo/).

## What it does

| In UnifyTerm | What the plugin does |
|---|---|
| Hosts | A tree: each file of your config (`config`, or an included file's name) with its hosts under it. A host is an alias of a `Host` line with no pattern in it. Columns: name, address (`user@hostname:port`), via (the `ProxyJump` host), reachable (the last probe: the server's SSH software, "refused", "no answer", "unknown name", "not SSH"; "via jump host" for a host reached through another), when probed. Filters: All, Reachable, Unreachable, Not probed. A search finds a host by alias, address, jump host or group. |
| Details | A host: its group, address, jump host, the file and line it is written at, its identity files (and whether the agent holds each), its forwards, the last probe; every setting that applies to it, in the order OpenSSH takes them; and OpenSSH's own reading (`ssh -G`), which also takes `Match` blocks into account. |
| Numbers (UnifyTerm 0.25) | Hosts, reachable, unreachable, tunnels running, keys in the agent. With UnifyTerm 0.32, the number of hosts beside each filter too. |
| `c` Connect | A UnifyTerm tab running `ssh -- ALIAS`; UnifyTerm asks you first. |
| `p` Probe | On a host: probes it. On a group: probes its hosts. On marked rows: probes them. Eight at a time, in the background. |
| `P` Probe all | Probes every host. |
| `o` Quick connect | A form: `user@host:port` (user and port may be left out); a tab running `ssh -p PORT -l USER -- HOST`. Not kept. |
| Tunnels | Each host with `LocalForward`, `RemoteForward` or `DynamicForward`: its forwards, its state (stopped, starting, running, ended with what `ssh` said last), since when. |
| `s` Start, `x` Stop | Starts `ssh -N -o BatchMode=yes -o ExitOnForwardFailure=yes -- ALIAS`, or ends it. Keys and the agent only: a tunnel that needs a password ends at once, and says so; start that one from a tab. A forward that cannot bind ends it at once too. |
| Keys | Each `*.pub` in your SSH folder: type, bits, the SHA256 fingerprint (computed from the public key, as `ssh-keygen -l` shows it), comment, whether the agent holds it (`ssh-add -l`), and the hosts whose `IdentityFile` it is. |
| `R` Read again | Reads the config, the keys and the agent now; otherwise every 10 s. |

The tunnels belong to the window's run of the plugin: when UnifyTerm stops the plugin, it ends
every tunnel it started; none outlives it.

## Agents

With `ut mcp`, agents get two tools that only read:

- `ssh_hosts {filter?, query?, limit?}`: the hosts with their group, address, jump host, forwards
  and last probe. `filter`: `all`, `reachable`, `unreachable`, `not_probed`.
- `ssh_tunnels {}`: the tunnels the config declares and their states in UnifyTerm's window.

A run for agents reads the config itself and what the window's run kept (`probes.json`,
`tunnels.json` in the plugin's folder). It probes nothing, starts nothing, connects to nothing and
writes no file (only a damaged kept file is set aside). When no window's run has written the tunnels in the last 30 s, the agents are told
no tunnel runs.

## Safe by default

- Your SSH files are read only, and a private key file is never opened (only the `.pub` beside
  it).
- An alias is written by someone, in a config file or an included one: it reaches `ssh` after
  `--` (in a tab, a tunnel and `ssh -G`), so an alias like `-oProxyCommand=…` is a host's name,
  never an option. The config's path goes only as the value of `-F` (to every `ssh` the plugin runs, when the setting `folder` is given); fingerprints are computed by
  the plugin, so no key path goes to any program.
  A host typed in quick connect that starts with `-`, or holds a space, is refused.
- A probe sends nothing: it reads the server's first line and closes.
- What servers and `ssh` say is put on one line without control characters and cut. What is read
  has bounds: 1 MiB a file, 64 file reads, 2,000 hosts, 200 keys.

## How it reads your config

As OpenSSH does: `Include` with `~`, relative paths under the SSH folder and globs (`*`, `?`) in
name order, nested up to 16 deep, a file that includes itself read once; a file included inside a
`Host` block applies only where that block does; every `Host` block in order whose patterns match
the alias (with `!` negation, in any case); the first value of each keyword wins, except
`IdentityFile`, `CertificateFile` and the forwards, which add up. `Match` blocks are not evaluated
in the table (their conditions need the connection): the details say when one is in the config,
and show OpenSSH's own reading.

Windows' OpenSSH refuses a config file that another user may change ("Bad owner or
permissions"): the details show what `ssh -G` said.
