The SSH plugin for [UnifyTerm](https://github.com/newdee/unifyterm), its first release: the hosts of your `~/.ssh/config` grouped by file, whether each answers, connections in UnifyTerm tabs, the tunnels your config declares, and your keys, for you and for agents.

## New

- **Hosts**: a tree of the files of your config (`config`, and each included file by its name) with their hosts under them. Columns: name, address (`user@hostname:port`), via (the jump host), reachable (the last probe), when probed. Filters: All, Reachable, Unreachable, Not probed. A search finds a host by alias, address, jump host or group.
- **Your config read as OpenSSH reads it**: `Include` with `~`, relative paths and globs in name order (a file included inside a `Host` block applies only where that block does); `Host` patterns with `!` negation; the first value of a keyword wins. `Match` blocks are not evaluated in the table; the details say when one is there and show OpenSSH's own reading (`ssh -G`).
- **`c` Connect**: a UnifyTerm tab running `ssh -- ALIAS` (UnifyTerm asks first). **`o` Quick connect**: `user@host:port` typed in, connected once, not kept.
- **`p` Probe** a host, a group or the marked rows; **`P` Probe all**: a TCP connection and the server's SSH banner (its software, or refused, no answer, unknown name, not SSH), eight at a time. A host reached through a jump host is shown as such, not probed alone. Probes are kept over restarts, and one made at an address the host no longer has is not shown.
- **Tunnels**: each host with `LocalForward`, `RemoteForward` or `DynamicForward`, and its state: stopped, starting, running, or ended with what `ssh` said last. **`s` Start** runs `ssh -N` with keys and the agent only; **`x` Stop** ends it. When UnifyTerm stops the plugin, every tunnel it started ends with it.
- **Keys**: each `*.pub` in your SSH folder with its type, bits, SHA256 fingerprint (as `ssh-keygen -l` shows it), comment, whether the agent holds it, and the hosts that name it as `IdentityFile`.
- **Details**: a host's group, address, the file and line it is written at, its identity files (and whether the agent holds each), forwards, last probe, every setting that applies to it, and `ssh -G`'s reading.
- **`R` Read again** reads the config, keys and agent now; otherwise every 10 s.
- **Agents**: `ut mcp` gives `ssh_hosts` (hosts, groups, addresses, jump hosts, forwards, last probes) and `ssh_tunnels` (the tunnels and their states).
- With UnifyTerm 0.25: numbers above the table (hosts, reachable, unreachable, tunnels running, keys in the agent). With UnifyTerm 0.32: the number of hosts beside each filter.

## Safe by default

- Your SSH files are read only; a private key file is never opened. Host keys, passwords and passphrases are asked by `ssh` in the tab; the plugin never sees them.
- A probe sends nothing: it reads the server's first line and closes.
- An alias from your config reaches `ssh` after `--` (in a tab, a tunnel and `ssh -G`), so an alias like `-oProxyCommand=…` is never read as an option; the config's path goes only as the value of `-F`. A quick-connect host that starts with `-` or holds a space is refused.
- A run for agents only reads: it probes nothing, starts nothing, connects to nothing and writes no file (only a damaged kept file is set aside).
- What servers and `ssh` say is put on one line without control characters and cut; what is read has bounds (1 MiB a file, 64 file reads, 2,000 hosts, 200 keys).

## Needs

- UnifyTerm 0.15.0 or later; 0.25.0 for the tree and the numbers.
- The OpenSSH client (`ssh`, `ssh-add`), which Windows 10 and 11, macOS and Linux have.

## Install

With UnifyTerm 0.15.0 or later: `ut plugin install ssh`.

By hand: download the program for your system and check it against `SHA256SUMS.txt`. On macOS and Linux, make it runnable (`chmod +x`); on macOS, remove the quarantine mark first: `xattr -d com.apple.quarantine <the program>`. Then:

```
ut plugin check -- /path/to/unifyterm-ssh-0.1.0-<target>
ut plugin add ssh -- /path/to/unifyterm-ssh-0.1.0-<target>
```
