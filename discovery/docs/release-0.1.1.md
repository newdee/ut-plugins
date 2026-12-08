The service discovery plugin for [UnifyTerm](https://github.com/newdee/unifyterm) ("服务发现"), 0.1.1: a fix to 0.1.0, and a demo registry.

## Changed

- One is one: "Nacos 3.x · 1 service" and "Probing 1 instance" (were "1 services", "1 instances").
- **A demo** in the repository: [`discovery/demo/`](https://github.com/newdee/ut-plugins/tree/main/discovery/demo) shows the plugin with a pretend Nacos on 127.0.0.1 and the pretend `grpcurl` of the tests.
- Text from outside (names, titles, messages) shown on one line now shows a control character or a direction override as `�` instead of keeping it (from the shared plugin kit): such a character could move the terminal's cursor or turn the text around.
- A file the plugin keeps is written through a temporary file named for the process and the write, so two runs at once (the window's and `ut mcp`'s) never write over each other's half-written file (from the shared plugin kit).

## Needs

- UnifyTerm 0.15.0 or later; 0.21.0 for registries added in the window; 0.25.0 for the tree and the numbers.
- For probing: `grpcurl` on PATH or named in the setting `grpcurl`.

## Install

With UnifyTerm 0.15.0 or later: `ut plugin install discovery`.

By hand: download the program for your system and check it against `SHA256SUMS.txt`. On macOS and Linux, make it runnable (`chmod +x`); on macOS, remove the quarantine mark first: `xattr -d com.apple.quarantine <the program>`. Then:

```
ut plugin check -- /path/to/unifyterm-discovery-0.1.1-<target>
ut plugin add discovery -- /path/to/unifyterm-discovery-0.1.1-<target>
```

Acceptance record: [`docs/acceptance-batch-2026-12-09.md`](https://github.com/newdee/ut-plugins/blob/discovery-v0.1.1/docs/acceptance-batch-2026-12-09.md).
