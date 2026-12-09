The SSH plugin for [UnifyTerm](https://github.com/newdee/unifyterm), 0.1.2: two keys that UnifyTerm 0.37 took first now work again.

## Changed (keys)

- **Start a tunnel is `u`** (was `s`), as Start in the Docker plugin; Stop stays `x`. Since UnifyTerm 0.37, `s` in a table sorts it, so `s` in Tunnels sorted the table and started nothing.
- **Quick connect is `C`** (was `o`). In Hosts, which is a tree, `o` folds or opens a row, so Quick connect never ran by its key there.

## Needs

- UnifyTerm 0.15.0 or later; 0.25.0 for the tree and the numbers.
- The OpenSSH client (`ssh`, `ssh-add`), which Windows 10 and 11, macOS and Linux have.
## Install

With UnifyTerm 0.15.0 or later: `ut plugin install ssh`.

By hand: download the program for your system and check it against `SHA256SUMS.txt`. On macOS and Linux, make it runnable (`chmod +x`); on macOS, remove the quarantine mark first: `xattr -d com.apple.quarantine <the program>`. Then:

```
ut plugin check -- /path/to/unifyterm-ssh-0.1.2-<target>
ut plugin add ssh -- /path/to/unifyterm-ssh-0.1.2-<target>
```

Acceptance record: [`docs/acceptance-keys-2026-12-09.md`](https://github.com/newdee/ut-plugins/blob/ssh-v0.1.2/docs/acceptance-keys-2026-12-09.md).
