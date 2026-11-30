# feishu, after 0.2.1: acceptance record

Not released yet. Two changes for the next release:

- The chats view gives itself the key `ctrl-alt-f` (`views[].keys`, UnifyTerm 0.14.0, its
  commit de08a8e). UnifyTerm 0.14 opens the view with it when no other command has the key;
  older UnifyTerm skips the field.
- A demo with made-up chats (`demo/`): the `lark_cli` setting names `fake_lark`, the pretend
  lark-cli of the tests. For a public video of UnifyTerm 0.14 with no Feishu account.
  `fake_lark` now dates `today HH:MM` times today, gives a sent message the time of the send
  (it was a fixed time) and the world's `me_name` ("Me" when none).

The tests now hold the plugin to `unifyterm-plugin` 0.14.0 (was 0.12.0), UnifyTerm's own reading
of the protocol. That crate is a dev dependency only: the released programs do not change by it.

Rule: each round is one review plus the full tests. A round that finds a problem does not count.
Acceptance needs three clean rounds in a row, each from a different side.

Environment: Windows 11 x64, Rust 1.100.1, UnifyTerm 0.13.0.

| Round | Side | Found | Counts |
|---|---|---|---|
| 1 | Review of the diff and the docs | 2: a reply sent in the demo was by "Me" while the demo's own messages are by "我" (`fake_lark` had the name fixed); the demo's times run to 10:20, so a video made before then shows messages from later, and the docs did not say so. Fixed (`me_name`; the README says it). Full tests 26 + 24 + 9 pass | No |
| 2 | Mechanisms alive | None. 6 mutations, 6 caught: a key UnifyTerm does not take (`ctrl-r`; 19 tests fail, the host leaves it out), no key, `today` not dated, `me_name` not read, a sent message at a fixed time, a chat of the demo not read. A first sixth mutation (one more unread message in a chat with one already) was not caught: it changes nothing a person sees, so the check was wrong, not the code; it was replaced | Yes (1) |
| 3 | Edge inputs | None. `fake_lark` with `today`, `today 25:99`, `Today 09:00`, milliseconds, a number, no time: only `today HH:MM` is changed, the rest given as they are; the world's file keeps `today` after a send. No `me_name`: "Me". UnifyTerm 0.13.0 `ut plugin check`: the view, nothing left out (it skips `keys`). Full tests pass | Yes (2) |
| 4 | Static consistency, the same again | None. Each claim of `demo/README.md` against the code or a test (5 chats, 3 unread, 07:58 to 10:20, "我", the program's path, `calls.jsonl`); the demo test 3 times, 3 passes; clippy, fmt clean; no name, address or phone number of a real person in the diff | Yes (3) |

## UnifyTerm 0.14

The unifyterm pane built a221e0f from a fresh clone and ran UnifyTerm 0.14's `ut`:
`ut plugin check -- unifyterm-feishu` shows the chats view with `keys: ctrl-alt-f` and nothing
left out; with the demo's settings (`lark_cli` on fake_lark), `ut plugin check feishu` shows
`chats  ctrl-alt-f  opens it (the plugin's)`: the key is given. It found only made-up names in
the demo, no phone numbers or mail addresses.

## Left as they are

- A time UnifyTerm cannot read (`today 25:99`) shows as 1970, as any such time from lark-cli.
