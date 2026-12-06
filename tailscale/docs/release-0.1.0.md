The Tailscale plugin for [UnifyTerm](https://github.com/newdee/unifyterm), its first release: the machines of your tailnet, and a note when one goes online or offline.

## New

- **Machines**: a table of the machines of your tailnet: name, state, system, address, connection, owner (or tags), last seen. This machine first, then those online by name, then those offline, the last seen first. Filters: All, Online, Offline; search by name, system, address, owner or tag. It also stands in the side column.
- **States**: this machine, online, offline (faint), key expired (red).
- **Connection**: `direct`, or `relay fra` when a machine is reached through Tailscale's relay.
- **Details**: every address, MagicDNS name, owner, tags, connection, last seen, added, key expiry, exit node, subnet routes, bytes received and sent.
- **Notes**: a machine that went online or offline, once two reads in a row agree. More than three at once going the same way: one note naming them. `notify = false` turns them off; `notify_machines` keeps them to the machines it names.
- **`p` ping** a machine (through a relay too), **`c` SSH** to it in a tab (UnifyTerm asks first; `ssh = ["tailscale", "ssh"]` for Tailscale SSH), **`w`** its page in the admin console, **`R`** read again.
- With UnifyTerm 0.25: numbers above the table (online, offline, direct, relayed, keys expired). With UnifyTerm 0.22: agents can read the table through `ut mcp`.

## How it reads

`tailscale status --json`, every 10 seconds (`refresh_seconds`, 5 to 3600) while the window runs; here it answered in 50 milliseconds for 35 machines. UnifyTerm is told only when something the table shows changed. When Tailscale is stopped, needs a login, or cannot be read, the line at the top says so and how to fix it; UnifyTerm keeps showing the rows, and their actions still work.

## Needs

- UnifyTerm 0.15.0 or later; 0.22.0 for agents; 0.25.0 for the numbers.
- Tailscale, running and logged in. The `tailscale` command on PATH, or where Tailscale installs it on Windows and macOS, or named in the settings.

## Install

With UnifyTerm 0.15.0 or later: `ut plugin install tailscale`.

By hand: download the program for your system and check it against `SHA256SUMS.txt`. On macOS and Linux, make it runnable (`chmod +x`); on macOS, remove the quarantine mark first: `xattr -d com.apple.quarantine <the program>`. Then:

```
ut plugin check -- /path/to/unifyterm-tailscale-0.1.0-<target>
ut plugin add tailscale -- /path/to/unifyterm-tailscale-0.1.0-<target>
```

Tested: the tests pass on Windows 11 x64 and macOS on Apple silicon here, and on Windows, macOS and Linux on GitHub Actions, with UnifyTerm 0.26.2's own client and a pretend tailscale over a made-up tailnet; as UnifyTerm 0.26, 0.25, 0.22, 0.15 and `ut mcp` start it. Read against a real tailnet of 35 machines on Windows: the counts matched `tailscale status`, and 21 of 21 machines online answered a ping (12 through a relay).

Acceptance record: [`docs/acceptance-tailscale-0.1.0.md`](https://github.com/newdee/ut-plugins/blob/tailscale-v0.1.0/docs/acceptance-tailscale-0.1.0.md).
