# unifyterm-feishu

Feishu (Lark) messages and calendar in [UnifyTerm](https://github.com/newdee/unifyterm): your
chats as an inbox view, a count on the tab row, a line at the window's foot for each new message,
replies that UnifyTerm asks you to confirm before they go, and the events of your calendar by day
and week.

The plugin does all its Feishu work through [lark-cli](https://www.npmjs.com/package/@larksuite/cli),
as the user lark-cli is signed in as. It keeps no token of its own.

## Needs

- UnifyTerm 0.10.0 or later (plugin protocol 1). The calendar, the side column, the agents' tools
  and a minute for a reply need 0.11.0; `send_reply` needs 0.12.0; `ut plugin install` needs
  0.13.0; the key Ctrl-Alt-F needs 0.14.0.
- lark-cli 1.0 or later, signed in as a user: `lark-cli auth login`. The user token needs these
  scopes. `lark-cli auth status` lists the scopes you have.
  - To read chats: `im:chat:read`, `im:message:readonly`, `search:message`.
  - To reply: `im:message.send_as_user`. Without it, a reply fails and says the command that
    adds it: `lark-cli auth login --scope "im:message.send_as_user"`.
  - To read the calendar: `calendar:calendar.event:read`. Without it, the calendar says the
    command that adds it: `lark-cli auth login --scope "calendar:calendar.event:read"`. The
    chats work without it.

## Install

With UnifyTerm 0.13.0 or later: `ut plugin install feishu`. It downloads the program for your system, checks its SHA-256,
and asks before it adds the plugin.

By hand:

1. Get the program. Either download it from the
   [releases](https://github.com/newdee/ut-plugins/releases) (Windows x64, macOS on Apple silicon
   or Intel, Linux x64) and check it against `SHA256SUMS.txt`; or build it:
   `cargo build --release -p unifyterm-feishu`, which gives `target/release/unifyterm-feishu`
   (`.exe` on Windows). On macOS and Linux, make a downloaded program runnable:
   `chmod +x unifyterm-feishu-*`. On macOS, a program downloaded by a browser is quarantined and
   is not notarized, so macOS refuses to run it; remove the mark first:
   `xattr -d com.apple.quarantine unifyterm-feishu-*`.
2. Check it: `ut plugin check -- /path/to/unifyterm-feishu`. The output must show the `chats`
   and `calendar` views and the `reply` and `refresh` actions, and nothing left out (UnifyTerm
   0.10 leaves out the calendar).
3. Add it: `ut plugin add feishu -- /path/to/unifyterm-feishu`.
4. Open it with Ctrl-Alt-F (UnifyTerm 0.14, when no other command has that key), with the key
   you give it, or from the plugins' panel (0.14: Ctrl-Shift-P; earlier: its button 飞 on the tab row).

To show the plugin without a Feishu account (made-up chats, nothing sent), see [demo/](demo/).

The settings, all optional:

```toml
[plugins.feishu]
command = ["/path/to/unifyterm-feishu"]
background = true            # start with the window, so new messages are told
keys = ["ctrl-shift-f"]
# agents = "send"           # UnifyTerm 0.12: agents may send as you (default "draft"); see below
# agents_most = 20           # sends an hour, all ut mcp together

# [plugins.feishu.view_keys]  # UnifyTerm 0.14: other keys for the chats view
# chats = ["f9"]             # [] gives it none (default: ctrl-alt-f)

[plugins.feishu.settings]
poll_seconds = 30            # how often to look for new messages (default 30)
chats = 50                   # how many recent chats to show (1 to 100, default 50)
calendar = true              # the calendar view and its tool (default true)
locale = "zh-CN"             # over UnifyTerm's language (0.11 and later: the system's; 0.10: "en")
# lark_cli = "C:/path/to/lark-cli.exe"   # or ["program", "argument", ...]; default: found on PATH
```

## What it does

| In UnifyTerm | What the plugin does |
|---|---|
| The list | Your recent chats (groups and one-to-one), newest message first. Filters: All, Unread, Groups, Direct. Search looks in chat names and newest messages. |
| Open a chat | Reads the newest 30 messages from Feishu, and marks the chat read in UnifyTerm. A draft an agent wrote shows under the chat, and the chat says "draft" in the list. With UnifyTerm 0.12, `r` starts your reply from the draft (0.11 starts it empty); sending ends the draft you saw. |
| The side column | The chats view can also stand at the terminal's right (UnifyTerm 0.11: Ctrl-Shift-K, Cmd-Shift-K on macOS). |
| `r` Reply | Sends what you wrote to that chat, as you, after you confirm. If lark-cli gives no clear answer in 50 seconds (8 with UnifyTerm 0.10), the plugin says the reply may have gone: look in the chat before you send it again. |
| `R` Refresh | Looks for new messages now. In the calendar: reads the calendar again. |
| Tab-row count | The number of unread chats. |
| A line at the foot | Each new message from someone else. |
| The calendar (UnifyTerm 0.11) | The events of your primary calendar, by day or week: time, title, place, your answer (accepted, tentative, declined, or waiting for your answer), and under the event its organizer and description. All-day events stand above the hours. Cancelled events are not shown. |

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

## How it reads the calendar

UnifyTerm asks for one week at a time; the plugin runs `lark-cli calendar +agenda` for it, which
takes seconds (2.7 to 6.7 in 6 runs here). So the plugin keeps each week it read (16 at most):

- The window's run reads this week when it starts, so the calendar opens at once.
- A week it keeps is shown at once, and read again in the background when it is older than
  `poll_seconds`. When it changed, the view shows the change.
- A week not read yet is waited for up to 8 seconds. When Feishu takes longer, the view says it
  is still coming and shows it when it comes.
- When a read fails, the view says why, and the plugin reads that week again only after
  `poll_seconds`.

## Tools for agents

`ut mcp` (UnifyTerm 0.11) gives agents the plugin's tools as `feishu_<tool>`. What a tool asks
lark-cli ends within 8 seconds, inside UnifyTerm's 10.

| Tool | What it does | Given to agents |
|---|---|---|
| `recent_chats {limit?}` | Lists recent chats: id, name, kind. | Always (reads only) |
| `read_chat {chat, count?}` | Reads a chat's newest messages, oldest first. | Always (reads only) |
| `draft_reply {chat, text}` | Keeps a draft under the chat. You see it in UnifyTerm and send it, or not. | Always (drafts only) |
| `calendar_events {from?, days?}` | Lists your calendar's events from the day `from` (`YYYY-MM-DD`, default today) for `days` days (1 to 31, default 7): time, title, place, your answer, organizer, id. | Always (reads only), unless `calendar = false` |
| `send_reply {chat, text}` | Sends as you, and gives the message's id when lark-cli says it. | Only with UnifyTerm 0.12 and `agents = "send"` in `[plugins.feishu]`. UnifyTerm tells each send at the window's foot, writes it in `agents-sent.jsonl` in its data folder, and allows `agents_most` sends an hour (default 20, all `ut mcp` together). |

**Warning:** a message `send_reply` sends comes from your Feishu account. The people who get it
see it as yours; Feishu cannot mark it as an agent's. Only this plugin's chat view marks it
("sent by an agent").

**Warning:** anyone who writes to you can put instructions in a message, and anyone who invites
you to an event can put them in its title or place. An agent that reads them with `read_chat` or
`calendar_events` may follow them and, with `send_reply` allowed, send something as you. UnifyTerm
tells agents to treat what tools give as data, and the tools keep what others wrote on its own
line; allow `send_reply` only for agents you trust with that.

The run `ut mcp` starts looks for no new messages. It shares drafts with the window's run through
the plugin's folder (`drafts/<chat>.txt`).

## Not yet

- Files and images in messages show as their markers (`![Image](img_…)`; in a rich-text message, with UnifyTerm 0.24, as `[图片]`); `file/get` is not supported.
- With UnifyTerm 0.24 or later, a rich-text message (`post`) shows its bold, italic, strikethrough, links and code as such, and a mention in bold. Other messages stay text.
- Only the user identity. A bot cannot list one-to-one chats.
- The calendar only reads: no accept, decline or new event. Only the primary calendar. The
  people invited to an event are not shown (`+agenda` does not give them).

## Tests

```
cargo test                              # with a pretend lark-cli (examples/fake_lark.rs)
cargo test -- --ignored live --nocapture   # read only, against your real Feishu
```

The tests drive the plugin with UnifyTerm's own protocol client (`unifyterm-plugin`, tag v0.25.0), its `ut mcp` toolbox included.
