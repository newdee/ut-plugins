The Tailscale plugin for [UnifyTerm](https://github.com/newdee/unifyterm), 0.2.0: the number of machines beside each filter, a name after `--`, and a demo tailnet.

## Changed

- **Counts beside the filters** (UnifyTerm 0.32): All, Online and Offline show how many machines they keep, of those a search finds.
- `c` (SSH) and `p` (Ping) put the machine's name after `--`: `ssh -- <name>`, `tailscale ping … -- <address>`. A name is never read as an option of `ssh` or `tailscale`.
- **A demo** in the repository: [`tailscale/demo/`](https://github.com/newdee/ut-plugins/tree/main/tailscale/demo) shows the plugin with a made-up tailnet through the pretend `tailscale` of the tests.
- Text from outside (names, titles, messages) shown on one line now shows a control character or a direction override as `�` instead of keeping it (from the shared plugin kit): such a character could move the terminal's cursor or turn the text around.

## Needs

- UnifyTerm 0.15.0 or later; 0.22.0 for agents; 0.25.0 for the numbers; 0.32.0 for the counts beside the filters.
- Tailscale, running and logged in. The `tailscale` command on PATH, or where Tailscale installs it on Windows and macOS, or named in the settings.

## Install

With UnifyTerm 0.15.0 or later: `ut plugin install tailscale`.

By hand: download the program for your system and check it against `SHA256SUMS.txt`. On macOS and Linux, make it runnable (`chmod +x`); on macOS, remove the quarantine mark first: `xattr -d com.apple.quarantine <the program>`. Then:

```
ut plugin check -- /path/to/unifyterm-tailscale-0.2.0-<target>
ut plugin add tailscale -- /path/to/unifyterm-tailscale-0.2.0-<target>
```

Acceptance record: [`docs/acceptance-batch-2026-12-09.md`](https://github.com/newdee/ut-plugins/blob/tailscale-v0.2.0/docs/acceptance-batch-2026-12-09.md).
