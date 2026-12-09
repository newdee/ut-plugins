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

- Files: `config` in the setting `folder` (default `~/.ssh`; when set, `ssh` gets `-F` with it),
  and every `Include` in it, as OpenSSH reads them: relative paths under the folder, `~` expanded,
  globs (`*`, `?`) matched in name order, nested up to 16 deep, a file that includes itself not
  read again. A file included inside a `Host` block applies only where that block does (OpenSSH's
  `SSHCONF_NEVERMATCH`): a `Host x` written there is no host unless that block takes `x` too
  (checked against OpenSSH 9.5's `ssh -G`).
- A host's settings as OpenSSH takes them: every `Host` block in file order whose patterns match
  the alias (with `!` negation), the first value of each keyword winning. `Match` blocks are not
  evaluated (their conditions need the connection): the host's details say a `Match` block may
  change it, and show `ssh -G -- ALIAS` (OpenSSH's own reading) when the person opens them.
- Kept per host: alias, group, `HostName` (else the alias), `User`, `Port` (else 22),
  `ProxyJump`, `IdentityFile`s, forwards, and the file and line it is written at.
- Read on start, on `R`, and again every 10 s (a few small files: read whole, compared with the
  last read; a file newly matched by an `Include` glob is found too).
- Bounds: 1 MiB a file, 64 file reads, 2,000 hosts.

## 5. The window

- **View `hosts`**: a table, `tree: true` (UnifyTerm 0.25): groups, their hosts under them.
  - Columns: name, address (`user@hostname:port`), via (the jump host), reachable (the last
    probe: the banner's software, "refused", "no answer", or "via jump host"), when probed.
  - Filters: All, Reachable, Unreachable, Not probed.
  - Details: every setting as read, the file and line, the identity files (and whether each is in
    the agent), the forwards, `ssh -G`'s reading (run when the details are asked, 5 s).
  - Keys: `c` connect (a `tab` running `ssh -- ALIAS`; an action's key is a typed character, so
    not `Enter`, which opens the details), `p` probe (a host, a group, or the marked rows), `P`
    probe all (8 at a time),
    `C` quick connect (0.1.2; `o` before, the tree's fold) (a form: `user@host:port`; a tab running `ssh -p PORT -l USER -- HOST`,
    with `-F` as every `ssh` the plugin runs when the setting `folder` is given), `R`
    read the config again.
- **View `tunnels`**: each host with forwards: the forwards (`L 5432 → db:5432`, `D 1080`), the
  state (stopped, starting, running, ended with what `ssh` said), since when.
  - Keys: `u` start (0.1.2; `s` before, a table's sort since UnifyTerm 0.37) (`ssh -N -o BatchMode=yes -o ExitOnForwardFailure=yes -- ALIAS`: keys and the
    agent only, a forward that cannot bind ends it at once), `x` stop.
  - The plugin's run ending ends every tunnel it started; none outlives it. UnifyTerm's
    `shutdown`: the plugin ends each `ssh -N` and writes them stopped. A plugin that ends with no
    word: UnifyTerm ends its process tree (`taskkill /T`; a signal to its process group), the
    tunnels with it.
  - Running: alive 3 s (`ssh -N` says nothing when its forwards are up); a forward that cannot bind
    or a refused login ends it before.
- **View `keys`**: each `~/.ssh/*.pub`: type, bits, the SHA256 fingerprint (computed from the
  public key), comment, whether the agent has it (`ssh-add -l`), the hosts that name it.
- Numbers (0.25): hosts, reachable, unreachable, tunnels running, keys in the agent.

## 6. Agents

- `ssh_hosts {filter?, query?, limit?}`: the hosts with group, address, jump host, last probe.
- `ssh_tunnels {}`: the tunnels and their states.
- Read only; a run for agents probes nothing, starts nothing, and reads the window's kept files
  (`probes.json`, `tunnels.json`) and the config itself. The window's run writes `tunnels.json`
  every 10 s: one older than 30 s is of no run, and the agents are told no tunnel runs.
- A probe is kept with the address it was made at (`hostname:port`): when the config gives the
  host another address, that probe is not shown (same lesson as discovery 0.1.0's kept reads).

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
- Windows' OpenSSH agent is a service: `ssh-add -l` says when it is not running ("Error connecting
  to agent"), shown as "no agent", not as an agent holding none.
- Windows' OpenSSH refuses a config file another user may change ("Bad owner or permissions"):
  the plugin reads the file all the same; `ssh -G` in the details shows OpenSSH's refusal.
- A host alias is written by someone (a config file, an `Include`): it goes to `ssh` (tab, tunnel,
  `ssh -G`) after `--`, never where it could be read as an option (an alias `-oProxyCommand=…`
  would run a command). Same lesson as discovery 0.1.0, round 7. Hostnames and key paths go to no
  program: probes connect themselves, fingerprints are computed here (no `ssh-keygen`). The quick
  connect host goes after `--`, its user after `-l`, its port after `-p`.
