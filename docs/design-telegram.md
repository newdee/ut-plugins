# telegram: a design for the Telegram plugin (the person's own account)

## 1. What it solves

The person reads and answers Telegram while working in the terminal: which chats have new
messages, what they say, and a short reply, without leaving UnifyTerm. With the person's own
account (not a bot), so it is the person's chats. It reads and replies; it never sends on its own,
in bulk, or to someone the person did not open.

## 2. Client

grammers (`grammers-client` 0.12, pure Rust, MIT/Apache; moved from GitHub to Codeberg, five
releases in 2026, the last 2026-11-08). It does MTProto, signing in (code, cloud password), the
updates and media downloads; it builds for every target the release builds, the static Linux
one (musl) included, as a program of a few MB.

TDLib (through tdlib-rs, as first planned) was checked on 2026-12-10 and set aside:
- Its prebuilt Linux library is built with clang and libc++ against glibc: it references
  glibc-only symbols (`__isoc23_strtol`, which needs glibc 2.38 or later, and `__*_chk`), so it
  cannot be linked into the release's static musl program; a glibc build would run only where
  glibc is 2.38 or later and libc++ is installed (or linked in).
- Statically linked, it makes a program of 40 MB or more (`libtdcore` alone is 83 MB on Linux,
  532 MB on Windows before linking); the release workflow would need a Linux target for one
  plugin.
- The design's reason to leave grammers ("its repository was archived") was wrong: it moved.

The session: grammers keeps its state in a `SessionData` (`home_dc`, `dc_options` with the
authorization keys, peers, update state). The plugin keeps the home data center and the data
centers' keys as one UnifyTerm secret (`secret/set`, the plugin's own, at most 64 KiB), never in
a file; peers and update state live in memory and are read again from the dialogs at start.
Signing out deletes the secret and logs the session out at Telegram.

Build check (2026-12-10): a program with grammers 0.12 (a memory session, no sqlite) and the kept
data as JSON (496 bytes) builds and runs on Windows (1.7 MB) and as `x86_64-unknown-linux-musl`
(static-pie, 1.8 MB).

- An app's `api_id` and `api_hash` are needed. Telegram gives them to a person at
  my.telegram.org ("API development tools"). The person enters them once, in the sign-in form;
  `api_hash` is a secret.
- The session: see above (a UnifyTerm secret).


## 3. Signing in

- View `account` (a sources view with one entry): `a` signs in with a form: `api_id`, `api_hash`
  (secret), phone number. Telegram sends a code to the person's other Telegram apps; the form asks
  for it; then the cloud password when the account has one (asked, used, never kept).
- The entry shows the phone (the middle digits as dots), the state (signed in as whom, waiting for
  the code or the password, signed out), when the chats were read and how many. `x` signs out
  (asks). (The devices count was left out: it is another call, account.getAuthorizations, for a
  number the person sees in Telegram.)
- Only one account in this version.

## 4. The window

- **View `chats`**: a list with a detail and a writing box (as feishu's chats).
  - List: one line a chat: title, the last message (one line, from whom), time, unread count,
    muted and pinned marks. Order: Telegram's (pinned first, then by last message).
  - Filters: Unread (default), All, People, Groups, Channels, Archived. (No counts beside them:
    an inbox view has none in the protocol; the tab's count is the unread chats not muted and
    not archived.)
  - Detail: the chat's messages, newest at the bottom, the last 50 (setting `messages`, at most
    100). (Not older ones on scrolling up: `thread/get` has no pages in the protocol.) Each: who,
    when, the text (Telegram's formatting as Markdown), a reply's quote, and for media a line
    `[photo 118 KB]`, `[file report.pdf 2.1 MB]`, `[voice 0:14]` (a photo by its size: its width
    and height are in its sizes' list, not worth a line); a contact, poll, place or dice by its
    kind, in the person's language.
  - Writing box: a reply to the open chat. Enter sends after the person wrote it (the person
    sends); a draft kept per chat until sent: `r`. Answering one message: `a` on it in the detail
    (`r` stays the chat's, as in the other inboxes).
  - Keys: `m` mark read (opening a chat does not mark it read: setting `mark_read_on_open`, off
    by default), `p` preview the media at the cursor (downloaded to the plugin's folder, shown by
    UnifyTerm's preview, UnifyTerm 0.40), `R` read again. UnifyTerm's own in the conversation:
    `y` copies a message, `o` shows quoted text, `v` selects.
- New messages arrive by grammers' updates while the window is open; the status line says a new
  message in a chat not muted and not archived (once a chat until it is opened).

## 5. Agents

- The plugin's own read tools `telegram_chats` and `telegram_messages`. The person is asked
  (`person/confirm`, UnifyTerm 0.30) before an agent's first call in a run of `ut mcp`; yes holds
  for the run. (First planned as UnifyTerm's made read tool over the view, on the belief that
  UnifyTerm asks before an agent's first read. It does not: `agents: read` gives the view to every
  agent, and a made tool cannot ask. So the view does not offer it.)
- `telegram_draft {chat, text}`: puts a reply in the chat's writing box; the person reads it and
  sends it, or not. No tool sends.

## 6. Safety

- No sending without the person's Enter in the writing box; no forwarding, no adding contacts,
  no joining or leaving chats, no messages to a chat the person did not open.
- Nothing about the account (phone, code, password, session) is printed, logged or given to agents.
- Media are downloaded only on `p`, or when the person opens or copies a message's file (`t`),
  at most 50 MB each, into the plugin's folder (cleared of files older than 7 days).

## 7. How it is built and checked

- Crate `telegram` (`unifyterm-telegram`): `client.rs` (the trait the views are made from),
  `real.rs` (grammers: sign-in, updates, chats, messages, send, download), `fake.rs` (a made-up
  account for the tests, on only when started with `--made-up-account`), `kept.rs`, `tools.rs`, `words.rs`,
  `main.rs`.
- Tests: the views and keys against a fake client behind the same trait (no network).
- Acceptance: the person's account on Windows and macOS (the person enters the code), reading,
  replying to "Saved Messages" only, then signing out.
