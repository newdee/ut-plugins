# Design: the SSH plugin (ssh 0.1.0)

## 1. What it solves

UnifyTerm is a terminal; what it lacks is a place for the machines you reach over SSH: which ones
your `~/.ssh/config` names, whether each answers, which tunnels run, which keys you have and which
are loaded. The plugin is that place. It does not make a terminal of its own: a connection opens
in a UnifyTerm tab running the system's `ssh`, so history, splits and themes are UnifyTerm's.

Ideas taken from RemoteFlow (a host tree with groups, quick connect, jump hosts and tunnels, a
key list) and left out (its own terminal, a password vault, RDP, SFTP for now). Approved by the
user with the demo on 2026-12-07.

## 2. Decided

- Hosts come from `~/.ssh/config` and the files it includes, read only. The plugin never writes
  the person's SSH files.
- A connection is a UnifyTerm tab running `ssh` (an action's answer `tab`); UnifyTerm asks the
  person first. Host keys, passwords and key passphrases are asked by `ssh` in that tab; the plugin
  never sees them.
- Reachability only on `p`: a TCP connection and the server's SSH banner, no login.
- Tunnels the config declares (`LocalForward`, `RemoteForward`, `DynamicForward`) are started and
  stopped by the person; the plugin owns the `ssh -N` it starts and ends it with its run.
- Keys: the public halves only (`*.pub`) and `ssh-add -l`. A private key file's content is never
  read.
- Agents: read-only tools (hosts, reachability, tunnels). No tool runs anything on a remote host.
- Needs the system's OpenSSH client (Windows 10/11, macOS and Linux have it).

## 3. Words

- **Host**: a `Host` alias of the config with no pattern characters (`*`, `?`, `!`).
- **Group**: the file a host is written in: `config` for `~/.ssh/config` itself, else the
  included file's name (`config.d/work` is `work`).
- **Quick connect**: `user@host:port` typed in, connected once, not kept.

## 4. Reading the config

- Files: the setting `config` (default `~/.ssh/config`), and every `Include` in it, as OpenSSH
  reads them: relative paths under `~/.ssh`, `~` expanded, globs (`*`, `?`) matched in name order,
  nested up to 16 deep, each file once.
- A host's settings as OpenSSH takes them: every `Host` block in file order whose patterns match
  the alias (with `!` negation), the first value of each keyword winning. `Match` blocks are not
  evaluated (their conditions need the connection): the host's details say a `Match` block may
  change it, and show `ssh -G ALIAS` (OpenSSH's own reading) when the person opens them.
- Kept per host: alias, group, `HostName` (else the alias), `User`, `Port` (else 22),
  `ProxyJump`, `IdentityFile`s, forwards, and the file and line it is written at.
- Read on start, on `R`, and when a file's time changes (looked at every 10 s).
- Bounds: 1 MiB a file, 64 files, 2,000 hosts.

## 5. The window

- **View `hosts`**: a table, `tree: true` (UnifyTerm 0.25): groups, their hosts under them.
  - Columns: name, address (`user@hostname:port`), via (the jump host), reachable (the last
    probe: the banner's software, "refused", "no answer", or "via jump host"), when probed.
  - Filters: All, Reachable, Unreachable, Not probed.
  - Details: every setting as read, the file and line, the identity files (and whether each is in
    the agent), the forwards, `ssh -G`'s reading (run when the details are asked, 5 s).
  - Keys: `Enter` connect (a `tab` running `ssh ALIAS`), `p` probe, `P` probe all (8 at a time),
    `o` quick connect (a form: `user@host:port`; a tab running `ssh -p PORT user@host`), `R`
    read the config again.
- **View `tunnels`**: each host with forwards: the forwards (`L 5432 → db:5432`, `D 1080`), the
  state (stopped, starting, running, ended with what `ssh` said), since when.
  - Keys: `s` start (`ssh -N -o BatchMode=yes -o ExitOnForwardFailure=yes ALIAS`: keys and the
    agent only, a forward that cannot bind ends it at once), `x` stop.
  - The plugin's run ending ends every tunnel it started; none outlives it.
- **View `keys`**: each `~/.ssh/*.pub`: type, bits, the SHA256 fingerprint (computed from the
  public key), comment, whether the agent has it (`ssh-add -l`), the hosts that name it.
- Numbers (0.25): hosts, reachable, unreachable, tunnels running, keys in the agent.

## 6. Agents

- `ssh_hosts {filter?, query?}`: the hosts with group, address, jump host, last probe.
- `ssh_tunnels {}`: the tunnels and their states.
- Read only; a run for agents probes nothing, starts nothing, and reads the window's kept files
  (`probes.json`, `tunnels.json`) and the config itself.

## 7. How it is built

- Crate `ssh` (`unifyterm-ssh`): `config.rs` (OpenSSH's config, its includes and patterns),
  `probe.rs` (TCP and banner), `tunnels.rs` (the `ssh -N` children), `keys.rs` (`*.pub`,
  fingerprints, `ssh-add -l`), `tools.rs`, `words.rs`, `main.rs`.
- Tests: config files written by the test (includes, globs, patterns, negation, first value wins),
  a pretend SSH server (a TCP listener that writes a banner, and one that writes nothing), a
  pretend `ssh` and `ssh-add` (examples) for tunnels and keys.
- Acceptance: the real OpenSSH client on Windows and macOS, against a real
  `sshd` the test starts where one is at hand.

## 8. Risks

- `Match` blocks are not evaluated in the list: `ssh -G` in the details shows the truth.
- A tunnel that needs a password cannot start (BatchMode): the state says so; the person starts
  it from a tab instead.
- Windows' OpenSSH agent is a service: `ssh-add -l` says when it is not running.
- A host alias, a hostname or a key path is written by someone (a config file, an `Include`): it
  goes to `ssh`, `ssh -G` and `ssh-keygen` after `--`, never where it could be read as an option
  (an alias `-oProxyCommand=…` would run a command). Same lesson as discovery 0.1.0, round 7.
