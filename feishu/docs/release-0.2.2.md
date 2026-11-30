The Feishu plugin for [UnifyTerm](https://github.com/newdee/unifyterm), with a key of its own for UnifyTerm 0.14, and a demo with made-up chats.

## New

- **Ctrl-Alt-F opens the chats.** The chats view gives itself the key `ctrl-alt-f`. UnifyTerm 0.14 uses it when no other command has that key, and lists it in the plugins' panel (Ctrl-Shift-P). Change it or take it away with `[plugins.feishu.view_keys]` (`chats = ["f9"]`, or `chats = []`). UnifyTerm 0.13 and earlier skip it.
- **A demo without a Feishu account** ([`feishu/demo/`](https://github.com/newdee/ut-plugins/tree/main/feishu/demo)): five made-up chats in Chinese. The `lark_cli` setting names the pretend lark-cli of the tests (built from the repository), so nothing goes to Feishu: a reply is kept in a local file. For showing or recording the plugin.

## Changed

- The README tells how to open the plugin with UnifyTerm 0.14 (the key, the plugins' panel) and the `view_keys` setting.

Nothing else changed: reading, replies and the agents' tools work as in 0.2.1.

## Warning

With `agents = "send"`, a message `send_reply` sends comes from your Feishu account. Anyone who writes to you can put instructions in a message, and an agent that reads it may follow them. Allow it only for agents you trust with that.

## Needs

- UnifyTerm 0.10.0 or later; 0.11.0 for the agents' tools, the side column and the longer reply wait; 0.12.0 for `send_reply`; 0.13.0 for `ut plugin install`; 0.14.0 for the key.
- lark-cli 1.0 or later, signed in as a user. Scopes: `im:chat:read`, `im:message:readonly`, `search:message` to read; `im:message.send_as_user` to reply.

## Install

With UnifyTerm 0.13.0 or later: `ut plugin install feishu`, or `ut plugin update feishu` from 0.2.1.

By hand: download the program for your system and check it against `SHA256SUMS.txt`. On macOS and Linux, make it runnable (`chmod +x`). On macOS, a program downloaded by a browser is quarantined and is not notarized, so remove the mark first: `xattr -d com.apple.quarantine <the program>`. Then:

```
ut plugin check -- /path/to/unifyterm-feishu-0.2.2-<target>
ut plugin add feishu -- /path/to/unifyterm-feishu-0.2.2-<target>
```

Tested: the tests pass on Windows 11 x64 here and on Windows, macOS and Linux on GitHub Actions; they now hold the plugin to UnifyTerm 0.14's own reading of the protocol. With UnifyTerm 0.14, `ut plugin check` shows the key on the chats view and gives it; with 0.13 it shows the view as before, with nothing left out. All four release programs answered UnifyTerm's greeting on GitHub Actions; the macOS program for Intel did so under Rosetta, and has not run on an Intel Mac.

Acceptance record: [`feishu/docs/acceptance-0.2.2.md`](https://github.com/newdee/ut-plugins/blob/feishu-v0.2.2/feishu/docs/acceptance-0.2.2.md).
