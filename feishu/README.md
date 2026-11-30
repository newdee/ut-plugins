# unifyterm-feishu

Feishu (Lark) messages in [UnifyTerm](https://github.com/newdee/unifyterm): your chats as an
inbox view, a count on the tab row, a line at the window's foot for each new message, and replies
that UnifyTerm asks you to confirm before they go.

The plugin does all its Feishu work through [lark-cli](https://www.npmjs.com/package/@larksuite/cli),
as the user lark-cli is signed in as. It keeps no token of its own.

## Needs

- UnifyTerm 0.10.0 or later (plugin protocol 1).
- lark-cli 1.0 or later, signed in as a user: `lark-cli auth login`. The user token needs these
  scopes. `lark-cli auth status` lists the scopes you have.
  - To read: `im:chat:read`, `im:message:readonly`, `search:message`.
  - To reply: `im:message.send_as_user`. Without it, a reply fails and says the command that
    adds it: `lark-cli auth login --scope "im:message.send_as_user"`.

## Install

1. Build it: `cargo build --release -p unifyterm-feishu`. The program is
   `target/release/unifyterm-feishu` (`.exe` on Windows).
2. Check it: `ut plugin check -- /path/to/unifyterm-feishu`. The output must show the `chats`
   view and the `reply` and `refresh` actions, and nothing left out.
3. Add it: `ut plugin add feishu -- /path/to/unifyterm-feishu`.
4. Open it with the key you give it, or with its button (飞) on the tab row.

The settings, all optional:

```toml
[plugins.feishu]
command = ["/path/to/unifyterm-feishu"]
background = true            # start with the window, so new messages are told
keys = ["ctrl-shift-f"]

[plugins.feishu.settings]
poll_seconds = 30            # how often to look for new messages (default 30)
chats = 50                   # how many recent chats to show (1 to 100, default 50)
locale = "zh-CN"             # the plugin's language; UnifyTerm 0.10 always says "en"
# lark_cli = "C:/path/to/lark-cli.exe"   # or ["program", "argument", ...]; default: found on PATH
```

## What it does

| In UnifyTerm | What the plugin does |
|---|---|
| The list | Your recent chats (groups and one-to-one), newest message first. Filters: All, Unread, Groups, Direct. Search looks in chat names and newest messages. |
| Open a chat | Reads the newest 30 messages from Feishu, and marks the chat read in UnifyTerm. |
| `r` Reply | Sends what you wrote to that chat, as you, after you confirm. If lark-cli gives no clear answer in 8 seconds, the plugin says the reply may have gone: look in the chat before you send it again. |
| `R` Refresh | Looks for new messages now. |
| Tab-row count | The number of unread chats. |
| A line at the foot | Each new message from someone else. |

A chat is unread when its newest message is someone else's, Feishu does not say that you read it,
and you have not opened it in UnifyTerm since. Feishu has no call that marks a chat read, so
opening a chat in UnifyTerm does not change it in the Feishu app.

## How it finds new messages

Every `poll_seconds`, the plugin runs three lark-cli commands: the chat list, a search for the
messages since the last look (all chats in one call), and the read state of each chat's newest
message. Each lark-cli command takes 2 to 6 seconds. When more messages came than one search
gives (150), the plugin reads each chat's newest message instead.

It does not run `lark-cli event consume`. keepane listens on the same Feishu app, and Feishu
gives each event to only one listener, so keepane would miss messages.

## Not yet

- Files and images in messages show as their markers (`![Image](img_…)`); `file/get` is not
  supported.
- Tools for agents (`ut mcp`), `secret/*` and `host/open` wait for UnifyTerm's protocol phase 2.
- Only the user identity. A bot cannot list one-to-one chats.

## Tests

```
cargo test                              # with a pretend lark-cli (examples/fake_lark.rs)
cargo test -- --ignored live --nocapture   # read only, against your real Feishu
```

The tests drive the plugin with UnifyTerm's own protocol client (`unifyterm-plugin`, tag v0.10.0).
