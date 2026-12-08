The SSH plugin for [UnifyTerm](https://github.com/newdee/unifyterm), 0.1.1: a fix to 0.1.0, and a demo SSH folder.

## Changed

- Agents read "1 host from …", not "1 hosts" (`ssh_hosts`).
- **A demo** in the repository: [`ssh/demo/`](https://github.com/newdee/ut-plugins/tree/main/ssh/demo) shows the plugin with a made-up SSH folder, the pretend `ssh` of the tests and local answers on 127.0.0.1.
- Text from outside (names, titles, messages) shown on one line now shows a control character or a direction override as `�` instead of keeping it (from the shared plugin kit): such a character could move the terminal's cursor or turn the text around.

## Needs

- UnifyTerm 0.15.0 or later; 0.25.0 for the tree and the numbers.
- The OpenSSH client (`ssh`, `ssh-add`), which Windows 10 and 11, macOS and Linux have.

## Install

With UnifyTerm 0.15.0 or later: `ut plugin install ssh`.

By hand: download the program for your system and check it against `SHA256SUMS.txt`. On macOS and Linux, make it runnable (`chmod +x`); on macOS, remove the quarantine mark first: `xattr -d com.apple.quarantine <the program>`. Then:

```
ut plugin check -- /path/to/unifyterm-ssh-0.1.1-<target>
ut plugin add ssh -- /path/to/unifyterm-ssh-0.1.1-<target>
```

Acceptance record: [`docs/acceptance-batch-2026-12-09.md`](https://github.com/newdee/ut-plugins/blob/ssh-v0.1.1/docs/acceptance-batch-2026-12-09.md).
