# feishu 0.2.0: acceptance record

Rule: each round is one review plus the full tests. A round that finds a problem does not count.
Acceptance needs three clean rounds in a row, each from a different side.

Environment: Windows 11, Rust 1.100.1, lark-cli 1.0.100, UnifyTerm 0.11.0 (`ut` built from tag
v0.11.0). The tests drive the plugin with UnifyTerm's own client and its `ut mcp` toolbox
(`unifyterm-plugin`, v0.11.0).

| Round | Side | Found | Counts |
|---|---|---|---|
| 1 | Independent review of the change; mutations (9, all caught) | 2 bugs: `read_chat`'s first call ran two lark-cli commands of up to 8 s each, past UnifyTerm's 10 s; the README said `r` edits a draft (UnifyTerm 0.11 does not put it in the reply box). 6 risks: a draft's view/changed changed nothing visible; a reply cleared a newer draft the person had not seen; `send_reply` left the agent's own draft; two runs shared a temporary file name; two runs could give the same idempotency key; a message's further lines could pass for a message of the person's. Nits: Windows device names as chat ids, time 0 shown as 1970, a failed draft removal unsaid, README gaps (prompt injection, macOS key, id only when given) | No |
| 2 | Mechanisms alive, invariants | None. 26 mutations, 26 caught (one run of the mutation script failed on a missing line break in the script; fixed, run again). `+messages-send` call sites: 1; `Plugin::send` callers: 2 (confirmed reply, `send_reply`); badge sent from 1 place; protocol output outside `Out`: 0; every tool's lark-cli call bounded by 8 s | Yes (1) |
| 3 | Reproducibility, real host | None. Release build; `ut plugin check` (0.11) twice: same 14 lines, nothing left out, `send_reply` "not given to agents". 3 full runs, 26 + 21 tests each, all pass (21.0 to 21.2 s) | Yes (2) |
| 4 | Edge inputs | None. 14 odd tool calls (limit 0, a string, 100000; no chat, a number, `COM1`, `../oc_lin`; no text, blank text, 10001 characters; no tool, no name, arguments that are no object; count -3): each answered with why, nothing sent, no draft kept, no code changed | Yes (3) |

Live, read only, against the real Feishu: the window's first round done; a chat of 30 messages in
2.2 s; through `ut mcp`'s toolbox, `recent_chats` in 6.3 s (with the plugin's start) and the first
`read_chat` in 2.9 s.

## Left as they are

- `send_reply` relies on UnifyTerm to give it only when the person allows it (`agents = "send"`,
  0.12); the plugin itself does not check.
- Two runs refreshing lark-cli's token at once: not checked (lark-cli's own matter).
- Not tested against UnifyTerm 0.12 when released (done later, below).

## Later: UnifyTerm 0.12.0

The plugin's code did not change; the tests moved to `unifyterm-plugin` v0.12.0 (`493f5ee`).

- `ut plugin check` (0.12): `feishu_send_reply` is shown "sends: given to agents only with agents = \"send\"".
- Through 0.12's `ut mcp` toolbox with `agents = "send"` and 1 send an hour: `send_reply` listed;
  the first call sent (the words on standard input) and UnifyTerm's journal `agents-sent.jsonl`
  holds one line naming the agent and the message id; the second call refused, nothing sent.
  With the default `agents = "draft"`: refused, nothing sent.
- One fault found in the tests, not the plugin: the pretend lark-cli of two plugin runs at once
  wrote its call log and its world in more than one write each, and a test read a broken line (2
  failures in 4 full runs). Each is now written whole. After: 6 full runs, 26 + 23 tests each, all
  pass.
