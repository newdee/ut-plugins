The Feishu plugin for [UnifyTerm](https://github.com/newdee/unifyterm). A small release: two fixes in what agents read, and the plugin now shares its protocol code with this repository's other plugins.

## Fixed

- **A message with Windows line breaks** read by an agent (`feishu_read_chat`) no longer has an empty line between each of its lines: a `\r\n` is now one line break, not two.
- **A name with a vertical tab or a form feed** in it (a chat's, an author's, an event's) now stays on its line in what agents read, as one with a line break already did.

## Changed

- The plugin speaks UnifyTerm's protocol through `kit/`, the code this repository's plugins share (github, rss and ics use it since their 0.1.0), not a copy of its own. It reads what UnifyTerm sends on a thread of its own. What the window shows and does is unchanged.
- `shutdown` sent before the hello is now answered (before, it was refused).
- When lark-cli takes too long, the message names the program run (`lark-cli … took more than 8s`, as before for the real lark-cli).

## Needs

- UnifyTerm 0.10.0 or later; 0.11.0 for the calendar, the agents' tools, the side column and the longer reply wait; 0.12.0 for `send_reply`; 0.13.0 for `ut plugin install`; 0.14.0 for the key Ctrl-Alt-F.
- lark-cli 1.0 or later, signed in as a user. Scopes: `im:chat:read`, `im:message:readonly`, `search:message` to read chats; `im:message.send_as_user` to reply; `calendar:calendar.event:read` for the calendar.

## Install

With UnifyTerm 0.13.0 or later: `ut plugin update feishu`, or `ut plugin install feishu`.

By hand: download the program for your system and check it against `SHA256SUMS.txt`. On macOS and Linux, make it runnable (`chmod +x`). On macOS, remove the quarantine mark first: `xattr -d com.apple.quarantine <the program>`. Then:

```
ut plugin check -- /path/to/unifyterm-feishu-0.3.1-<target>
ut plugin add feishu -- /path/to/unifyterm-feishu-0.3.1-<target>
```

Tested: the tests pass on Windows 11 x64 here and on Windows, macOS and Linux on GitHub Actions, with UnifyTerm 0.14's own reading of the protocol and a pretend lark-cli.

Acceptance record: [`feishu/docs/acceptance-0.3.1.md`](https://github.com/newdee/ut-plugins/blob/feishu-v0.3.1/feishu/docs/acceptance-0.3.1.md).
