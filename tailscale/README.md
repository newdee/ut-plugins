# unifyterm-tailscale

Tailscale in [UnifyTerm](https://github.com/newdee/unifyterm): the machines of your tailnet as a
table: which are online, how each is reached (directly or through a relay), its address, system and
owner, and when an offline one was last seen. A note comes when a machine goes online or offline.
From a row: ping it, SSH to it in a tab, or open its page in the admin console.

The plugin does its work through the `tailscale` command. It changes nothing in your tailnet.

## Needs

- UnifyTerm 0.15.0 or later (tables, tabs); 0.22.0 for agents to read the table; 0.25.0 for the
  numbers above it. `ut plugin install` needs 0.13.0.
- Tailscale, running and logged in. The `tailscale` command is looked for on PATH, then where
  Tailscale puts it (`C:\Program Files\Tailscale\tailscale.exe` on Windows,
  `/Applications/Tailscale.app/Contents/MacOS/Tailscale` on macOS).

## Install

With UnifyTerm 0.15.0 or later: `ut plugin install tailscale`.

By hand: download the program for your system from the
[releases](https://github.com/newdee/ut-plugins/releases) and check it against `SHA256SUMS.txt`,
or build it (`cargo build --release -p unifyterm-tailscale`); on macOS and Linux `chmod +x` it, and
on macOS remove the quarantine mark (`xattr -d com.apple.quarantine unifyterm-tailscale-*`). Then:

```
ut plugin check -- /path/to/unifyterm-tailscale
ut plugin add tailscale -- /path/to/unifyterm-tailscale
```

The settings, all optional:

```toml
[plugins.tailscale]
command = ["/path/to/unifyterm-tailscale"]

[plugins.tailscale.settings]
refresh_seconds = 10                 # how often the status is read (5 to 3600, default 10)
notify = true                        # a note when a machine goes online or offline
notify_machines = ["birch", "cedar"] # only these (by name, MagicDNS name or host name)
ssh = ["ssh"]                        # the command a tab runs, before the machine's name
                                     # (["tailscale", "ssh"] for Tailscale SSH)
locale = "zh-CN"                     # over UnifyTerm's language
# tailscale = "/usr/local/bin/tailscale"   # the tailscale command
```

To show the plugin without your tailnet (made-up machines, nothing asked of Tailscale), see
[demo/](demo/).

## What it does

| In UnifyTerm | What the plugin does |
|---|---|
| Machines | A table: machine (its MagicDNS name), state, system, address (its first Tailscale address), connection, owner (or its tags), last seen. This machine first, then those online by name, then those offline, the last seen first. Filters: All, Online, Offline. A search finds a machine by name, MagicDNS name, system, any of its addresses, owner or tag. It also stands in the side column. With UnifyTerm 0.32, the number of machines beside each filter too. |
| States | this machine (blue), online (green), offline (the row faint), key expired (red, the row red: it cannot connect until it logs in again). |
| Connection | `direct`, or `relay fra` (through Tailscale's relay in that region) for a machine online; empty for this machine and those offline. |
| Numbers (UnifyTerm 0.25) | Above the table: online, offline, direct, relayed, keys expired; of every machine but this one (keys expired: of every one), whatever the filter. |
| Details | State, MagicDNS name, every address, system, owner, tags, connection (with the address it is reached at), last seen, added, key expires, exit node (offered, or in use), subnet routes, bytes received and sent. What is not known is left out. |
| Notes | A machine that went online or offline, once two reads in a row agree (a moment's change is not news): "birch is offline". More than three going the same way at once: one note, "5 machines are offline", naming them. The first read after the plugin starts is taken as it is, and so is a machine new to the tailnet; this machine is never told. Nothing is told while Tailscale is stopped or cannot be read. |
| `p` Ping | `tailscale ping` the machine once (through a relay too), within 5 seconds: the answer, such as `pong from cedar (100.64.0.3) via DERP(fra) in 31ms`, or "No answer". |
| `c` SSH | Opens a tab running `ssh -- <its MagicDNS name>` (the `ssh` setting's command; the name after `--`, never read as an option); UnifyTerm asks first. |
| `w` Admin console | Opens the machine's page in Tailscale's admin console. |
| `R` Read again | Reads the status now. |
| The line at the top | "Connected · your tailnet"; or why it could not read: "Tailscale is stopped: run tailscale up", "Tailscale needs you to log in: run tailscale up", or what `tailscale` said. |
| Agents (UnifyTerm 0.22) | `ut mcp` gives agents a tool to read the table (names, states, systems, addresses, owners), made by UnifyTerm. |

## How it reads Tailscale

`tailscale status --json` is read every 10 seconds (`refresh_seconds`) while UnifyTerm's window
runs; it asks the local Tailscale service, which answers at once (50 milliseconds here for 35
machines). The table is answered from the last read, and UnifyTerm is told to read it again only
when something it shows changed (the bytes sent and received change at every read and do not count).
A read that takes more than 5 seconds is given up on and said. When a read fails or Tailscale is
stopped, UnifyTerm keeps showing the rows and says why; `p`, `c` and `w` still act on them. In a run
for agents (`ut mcp`) the status is read when asked, at most every `refresh_seconds`.

## Tests

`cargo test -p unifyterm-tailscale` runs the plugin as UnifyTerm 0.26, 0.25, 0.22, 0.15 and `ut mcp`
start it, with UnifyTerm's own client (`unifyterm-plugin` v0.26.2) and a pretend tailscale
(`examples/fake_tailscale.rs`) over a made-up tailnet: every machine, address and person in the
tests is made up.
