The Feishu plugin for [UnifyTerm](https://github.com/newdee/unifyterm), now for macOS and Linux too, and in UnifyTerm's plugin source. The plugin's code is the same as 0.2.0.

## New

- **Programs for four systems**, each one file to run as it is: Windows x64, macOS on Apple silicon, macOS on Intel, Linux x64 (static, for any distribution). GitHub Actions builds all four from this tag, after the tests pass on Windows, macOS and Linux.
- **In UnifyTerm's plugin source.** The repository's `plugins.json` lists this version with each program's address and SHA-256. A UnifyTerm with plugin sources (a version after 0.12.0) installs it with `ut plugin install feishu` and updates it with `ut plugin update`.

## Changed

- The README tells what UnifyTerm 0.12 adds: the reply box starts with an agent's draft, and with `agents = "send"` agents may send as you; each such message is told at the window's foot and written in UnifyTerm's `agents-sent.jsonl`.

## Warning

With `agents = "send"`, a message `send_reply` sends comes from your Feishu account. Anyone who writes to you can put instructions in a message, and an agent that reads it may follow them. Allow it only for agents you trust with that.

## Needs

- UnifyTerm 0.10.0 or later; 0.11.0 for the agents' tools, the side column and the longer reply wait; 0.12.0 for `send_reply`.
- lark-cli 1.0 or later, signed in as a user. Scopes: `im:chat:read`, `im:message:readonly`, `search:message` to read; `im:message.send_as_user` to reply.

## Install

With plugin sources (a UnifyTerm after 0.12.0): `ut plugin install feishu`.

By hand: download the program for your system and check it against `SHA256SUMS.txt`. On macOS and Linux, make it runnable (`chmod +x`). On macOS, a program downloaded by a browser is quarantined and is not notarized, so remove the mark first: `xattr -d com.apple.quarantine <the program>`. Then:

```
ut plugin check -- /path/to/unifyterm-feishu-0.2.1-<target>
ut plugin add feishu -- /path/to/unifyterm-feishu-0.2.1-<target>
```

Tested: the tests pass on Windows 11 x64 and macOS on Apple silicon, here and on GitHub Actions, and on Linux x64 on GitHub Actions. All four release programs answered UnifyTerm's greeting on GitHub Actions; the macOS program for Intel did so under Rosetta, and has not run on an Intel Mac. `ut plugin check` (UnifyTerm 0.12.0) shows the same view, actions and tools with the downloaded Windows x64 and macOS Apple silicon programs. On macOS the first run of a new program took 3 seconds while macOS checked it; later runs took 4 ms.

Acceptance record: [`feishu/docs/acceptance-0.2.1.md`](https://github.com/newdee/ut-plugins/blob/feishu-v0.2.1/feishu/docs/acceptance-0.2.1.md).
