# unifyterm-telegram

Telegram in [UnifyTerm](https://github.com/newdee/unifyterm) with your own account (not a bot):
your chats (it opens on the unread ones); a chat's messages with what they answer and a line for
each photo, file, voice or video; a photo or file previewed; and replies you write and send
yourself. Agents read your chats only after you say yes (once a run of `ut mcp`) and leave drafts
in a chat's writing box; they never send.

The plugin reads, and sends only what you write and confirm. It never forwards, deletes, edits,
joins, leaves or adds anyone.

## Needs

- UnifyTerm 0.22.0 or later (the account view and its secrets); 0.24.0 shows Telegram's formatting
  (bold, links, code); 0.30.0 lets agents read, after asking you (`person/confirm`); 0.40.0
  previews a photo or file (`p`). `ut plugin install` needs 0.13.0.
- A Telegram account, made in Telegram's own app (an account is not made here).
- An app's `api_id` and `api_hash`, which Telegram gives you at
  [my.telegram.org](https://my.telegram.org) › API development tools. They are yours: the plugin
  signs in as an app you made.
- Where Telegram is blocked: a SOCKS5 proxy (the setting `proxy`, or UnifyTerm's proxy when it is
  `socks5://`). An HTTP proxy is not one Telegram's connection can use. When Telegram is not
  reached and no SOCKS5 proxy is set, the account's state says how to set one.

## Install

With UnifyTerm 0.22.0 or later: `ut plugin install telegram`.

By hand: download the program for your system from the
[releases](https://github.com/newdee/ut-plugins/releases) and check it against `SHA256SUMS.txt`,
or build it (`cargo build --release -p unifyterm-telegram`); on macOS and Linux `chmod +x` it, and
on macOS remove the quarantine mark (`xattr -d com.apple.quarantine unifyterm-telegram-*`). Then:

```
ut plugin check -- /path/to/unifyterm-telegram
ut plugin add telegram -- /path/to/unifyterm-telegram
```

The settings, all optional:

```toml
[plugins.telegram.settings]
messages = 50                 # the newest messages of a chat shown (1 to 100)
chats = 300                   # the chats read (1 to 1000), in Telegram's order
mark_read_on_open = false     # opening an unread chat marks it read at Telegram
proxy = "socks5://127.0.0.1:1080"
locale = "zh-CN"              # over UnifyTerm's language
```

## Signing in

1. In the view Account, press `a`: your phone (as Telegram knows it), `api_id` and `api_hash`.
2. Telegram sends a code to your other Telegram apps. Press `c` and enter it.
3. When the account has a cloud password (two-step verification), press `p` and enter it. It is
   used once and kept nowhere.

The account row then shows your name. The session (its keys) is kept by UnifyTerm as a secret,
so the next run signs in by itself. A code entered after UnifyTerm was closed is no longer known:
`c` then has a new code sent. `x` signs out at Telegram and removes the account, with its drafts
and the files downloaded.

## What it does

| In UnifyTerm | What the plugin does |
|---|---|
| Account | Your account: phone (the middle digits as dots), `api_id`, `api_hash` (UnifyTerm keeps it as a secret). The state: signed in as whom, waiting for the code or the password, signed out, or why it fails; when the chats were read and how many. One account. |
| Chats | Your chats in Telegram's order (pinned first, then by the last message): the title, the last message on one line (who wrote it, in a group), when; tags for the unread count, group, channel or bot, pinned, muted, and an agent's draft. Filters: Unread (not muted ones too), All, People, Groups, Channels, Archived. Archived chats are in Archived only. The count in the row of tabs: unread chats not muted and not archived. |
| A chat | Its newest `messages`, the oldest at the top: who, when, the words (Telegram's formatting as Markdown), what a message answers (folded under it), and a line for media: `[photo 118 KB]`, `[file menu.pdf 2.1 MB]`, `[voice 0:14]`, `[video 1:15 57.2 MB]`, `[sticker 👍]`. Opening a chat does not mark it read (the setting `mark_read_on_open` does). |
| `r` Reply | Writes to the open chat. You confirm, and it is sent as you, as written (no formatting read into it). At most 4,096 characters, as Telegram takes. An agent's draft for the chat is in the writing box. |
| `a` Answer | Answers the message at the cursor (Telegram shows it as a reply to that message). |
| `p` Preview | Downloads the photo or file at the cursor into the plugin's folder (at most 50 MB) and shows it in UnifyTerm (UnifyTerm 0.40). `t` lists a message's files to open or copy. Files downloaded are removed after 7 days. |
| `m` Mark read | Marks the chat read at Telegram. |
| `R` Read again | Reads the chats again (in Account: tries the session again). |
| New messages | Come by Telegram's updates while the window is open: the chats are read again, and a new message in a chat that is not muted or archived is told at the window's foot, once a chat until you open it. |
| Agents | `ut mcp` gives agents three tools: `telegram_chats` (the chats, with a filter, words to find and a number), `telegram_messages` (a chat's newest messages) and `telegram_draft` (a reply in a chat's writing box: you send it, or not). Before an agent's first call in a run of `ut mcp` you are asked whether it may read your chats; yes holds until that `ut mcp` ends. No, or an agent's program that cannot ask you, and nothing is read. No tool sends. UnifyTerm's own read tool is not offered for the chats (it asks no one). |

## Safe by default

- Nothing is sent without your Enter and confirm in the writing box. No tool sends.
- The phone, the code, the cloud password and the session are not printed, logged or given to
  agents. The session is a UnifyTerm secret; the plugin's folder holds the phone, `api_id`, the
  name of the `api_hash` secret, drafts and media downloaded.
- Agents read nothing until you say yes, once a run of `ut mcp`. A run for agents only reads and
  keeps drafts: it refuses actions and changes to the account.
- Names and messages come from others: every name is put on one line where it is read, and in a
  name every control or direction character (which could move the terminal's cursor) becomes `�`.
  A file's name is cut to its last part, with letters, digits and `.-_ ` kept and others as `_`,
  at most 120 bytes (its extension kept).
- Each read waits at most 8 s, and connecting at most 30 s (through a proxy it takes longer); a
  send, a download or a sign-in step as long as UnifyTerm waits for an action.

## Not in this version

- More than one account; making an account; a bot's account.
- Older messages than the newest 100 of a chat; searching in a chat; sending files, stickers or
  reactions; editing or deleting messages; forwarding; joining or leaving chats; secret chats.
- Telegram's folders other than the archive; topics of a forum group as threads of their own.
