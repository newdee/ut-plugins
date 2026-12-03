The Feishu plugin for [UnifyTerm](https://github.com/newdee/unifyterm): a rich-text message shows its bold, links and code.

## New (UnifyTerm 0.24 or later)

- **A rich-text message (`post`) shows as Markdown.** Its bold, italic, strikethrough, links and code blocks (with their language) show as such (`format: "markdown"`). A mention shows in bold (`**@Lin**`). An image shows as `[图片]` (`[image]` in English): Feishu's images need a signed-in client, so UnifyTerm cannot fetch them.

## Not changed

- Other messages (text, cards, system messages) stay text, so a `*` or `_` someone typed is not read as a mark.
- Agents read messages as before.
- With UnifyTerm 0.23 or older, every message shows as its text, as before.

## Needs

- UnifyTerm 0.10.0 or later; 0.11.0 for the calendar, the agents' tools, the side column and the longer reply wait; 0.12.0 for `send_reply`; 0.13.0 for `ut plugin install`; 0.14.0 for the key Ctrl-Alt-F; 0.24.0 for rich-text messages as Markdown.
- lark-cli 1.0 or later, signed in as a user. Scopes: `im:chat:read`, `im:message:readonly`, `search:message` to read chats; `im:message.send_as_user` to reply; `calendar:calendar.event:read` for the calendar.

## Install

With UnifyTerm 0.13.0 or later: `ut plugin update feishu`, or `ut plugin install feishu`.

By hand: download the program for your system and check it against `SHA256SUMS.txt`. On macOS and Linux, make it runnable (`chmod +x`); on macOS, remove the quarantine mark first: `xattr -d com.apple.quarantine <the program>`. Then:

```
ut plugin check -- /path/to/unifyterm-feishu-0.4.0-<target>
ut plugin add feishu -- /path/to/unifyterm-feishu-0.4.0-<target>
```

Tested: the tests pass on Windows 11 x64 here and on Windows, macOS and Linux on GitHub Actions, with UnifyTerm 0.24's own client and a pretend lark-cli; as UnifyTerm 0.24, 0.23, 0.14 and 0.11 start it. lark-cli's rendering of a rich-text message as Markdown was seen on two messages sent for it.

Acceptance record: [`docs/acceptance-formats-0.24.md`](https://github.com/newdee/ut-plugins/blob/feishu-v0.4.0/docs/acceptance-formats-0.24.md).
