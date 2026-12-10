The Telegram plugin for [UnifyTerm](https://github.com/newdee/unifyterm), 0.1.0: Telegram with your own account, in one window. New.

## What it does

- **Chats**: your chats in Telegram's order (pinned first), the last message on one line, the unread count, group, channel, bot, pinned and muted marks. Filters: Unread, All, People, Groups, Channels, Archived. The tab's count: unread chats that are not muted or archived.
- **A chat**: its newest 50 messages (`messages`, up to 100) with Telegram's formatting, what each answers, and a line for each photo, file, voice, video or sticker. Opening a chat does not mark it read (`mark_read_on_open` does; `m` marks it read).
- **`r` Reply** to the chat and **`a` Answer** the message at the cursor: you write, confirm, and it is sent as you, as written (at most 4,096 characters).
- **`p` Preview** a photo or file (downloaded into the plugin's folder, at most 50 MB, removed after 7 days; UnifyTerm 0.40); `t` lists a message's files to open or copy.
- **New messages** arrive while the window is open: the chats are read again, and a new message in a chat that is not muted or archived is told at the window's foot, once a chat until you open it.
- **Signing in** in the view Account: phone, `api_id` and `api_hash` (from my.telegram.org), then the code Telegram sends to your apps (`c`) and the cloud password when there is one (`p`). The session is kept by UnifyTerm as a secret; `x` signs out at Telegram and removes the account, its drafts and the files downloaded.
- **Agents** read the chats (`telegram_chats`) and a chat's messages (`telegram_messages`) only after you say yes, asked before an agent's first call in a run of `ut mcp` (UnifyTerm 0.30); they leave drafts with `telegram_draft` in a chat's writing box. No tool sends.

## Things to know

- The plugin speaks Telegram's own protocol through grammers (pure Rust), so it is one small program on every system, the static Linux one included.
- Where Telegram is blocked, set a SOCKS5 `proxy`; an HTTP proxy is not one Telegram's connection can use. When Telegram is not reached and no SOCKS5 proxy is in use, the account's state says how to set one.
- One account. The plugin never forwards, edits, deletes, joins, leaves or adds anyone.
- How it was checked: against Telegram's servers on Windows, Linux and macOS (connecting, directly and through a SOCKS5 proxy, and a session refused), and every view, key and tool against a made-up account. Signing in, reading and sending with a real account were not run before this release: if one of them fails for you, please open an issue.

## Needs

- UnifyTerm 0.22.0 or later; 0.24.0 for Telegram's formatting, 0.30.0 for agents (they are asked about first), 0.40.0 for the preview.
- An app's `api_id` and `api_hash` from my.telegram.org › API development tools.

## Install

With UnifyTerm 0.22.0 or later: `ut plugin install telegram`.

By hand: download the program for your system and check it against `SHA256SUMS.txt`. On macOS and Linux, make it runnable (`chmod +x`); on macOS, remove the quarantine mark first: `xattr -d com.apple.quarantine <the program>`. Then:

```
ut plugin check -- /path/to/unifyterm-telegram-0.1.0-<target>
ut plugin add telegram -- /path/to/unifyterm-telegram-0.1.0-<target>
```

Acceptance record: [`docs/acceptance-batch-1210.md`](https://github.com/newdee/ut-plugins/blob/telegram-v0.1.0/docs/acceptance-batch-1210.md).
