# feishu 0.3.0: acceptance record

0.3.0 adds the calendar: a second view, of the kind `agenda` (UnifyTerm 0.11), with the events
of the person's primary Feishu calendar, read with `lark-cli calendar +agenda` (scope
`calendar:calendar.event:read`); a tool for agents, `calendar_events`; the setting
`calendar = false`; and made-up events in the demo.

`+agenda` took 2.7 to 6.7 seconds here (6 runs), near the 8 seconds UnifyTerm's 10-second wait
leaves. So the plugin keeps the weeks it read (16 at most), reads this week when the window
starts, answers a kept week at once and reads it again in the background after `poll_seconds`,
waits up to 8 seconds for a week not read yet, and tells `view/changed` when one comes later. A
failed read is answered until `poll_seconds` has passed, never read again in a loop.

Rule: each round is one review plus the full tests. A round that finds a problem does not count.
Acceptance needs three clean rounds in a row, each from a different side. A failure that is not
the code's (the check's own) does not stop the count, with the evidence written down.

Environment: Windows 11 x64, Rust 1.100.1, UnifyTerm 0.13.0, lark-cli 1.0.100 signed in with the
calendar scope; the real calendar has no events in 2026.

| Round | Side | Found | Counts |
|---|---|---|---|
| 1 | Code: error paths, threads | 2: `check` took `to - from` as it is, so `from` near `i64::MIN` and `to` near `i64::MAX` overflowed (a panic in a debug build; in a release build a long time passed the check); `read_this_week` marked a read as under way with no lark-cli, and started none. Fixed (`saturating_sub`; no lark-cli, nothing marked), each with a test. Full tests 31 + 31 + 9 pass | No |
| 2 | Mechanisms alive | 3 of 14 mutations not caught, all of them gaps in the tests: a kept week waited for its read again (the pretend lark-cli was fast); the old failure answered while a new read was under way (no test gave the scope later); the tool under `calendar = false` (`ut mcp` leaves it out before the plugin is asked). 3 tests added or made stricter; the 3 then caught | No |
| 3 | Real systems, edge inputs | None. `ut plugin check` (0.13.0): both views and the tool, nothing left out. The live test against the real calendar: this week (read before it was asked) answered in 143 µs, again in 60 µs, next week (not read before) in 3.3 s. Through the plugin with the real lark-cli: `events/list` with no `from`, the same `from` and `to`, backwards, 32 days, text, `i64::MIN` to `i64::MAX`: each refused with why; the tool with `2026-02-30`, a number, `days` 0, `"x"`, `null`, a day in spaces: refused with why, or 1 day, 7 days, today, the day | Yes (1) |
| 4 | Logic and invariants | None in the code. One week is read by one thread at a time: with lark-cli 3 s slow, a request at once after the hello waited for the read begun before it (1 `+agenda`, 3.08 s), and the next was answered from what is kept. Each place a read starts or ends checked (`reading` set under the lock before the thread, cleared only by it). The full tests failed once: `a_week_lark_cli_is_slow…` at "not read again". Not the code: on a busy machine the day's read ended up to a second after this week's, so it was still fresh when asked again, and the plugin rightly read nothing (the line can only be reached that way; the busy machine is inferred). The test now waits for the day's own read; then 3 full runs, 32 of 32 each; the mutations it catches (C3, C14) still caught | Yes (2) |
| 5 | Static consistency, the same again | 1: the README and a comment said `+agenda` takes 4 to 7 seconds; measured 3.3 to 6.7. Fixed (3 to 7). The same request 3 times: the same 2291 bytes (SHA-256 the same) | No |
| 6 | Mechanisms alive, again | None. The 14 mutations against the code as it now is: 14 caught (each answer, the all-day end, a late read not told, kept weeks always stale, a failure not timed, this week not read before, the end second, the view and the tool under `calendar = false`, no cap on kept weeks, the old failure while reading again, `removed`, a kept week not answered at once). Full tests 32 + 32 + 9 pass | Yes (1) |
| 7 | Other systems | None. CI on 7e1a3a8 (Rust 1.100.1): fmt, clippy, tests pass on Windows and Ubuntu (their runners in UTC, here UTC+8); the macOS job was not taken by any runner ("not acquired by Runner … after multiple attempts", GitHub's capacity notice for macOS arm64, no step ran): not the code; run again, it passed | Yes (2) |
| 8 | Code read again from the start | 2: what the agents' tools give put names others wrote on a line as they were, so a line break in an event's organizer (and, before this version, in a chat's name or a message's author, `recent_chats`, `read_chat`) made a line that reads as another event or message, and a tab in a chat's name another column; the README's warning named messages only, not events. Fixed for all of them at once (`one_line`: no line break of any kind, no tab; a message's own lone carriage return set in as its other lines), with a unit test and a test through `ut mcp`; the warning names events | No |
| 9 | Mechanisms alive, for the fix | None. 6 mutations, 6 caught: `one_line` changes nothing, keeps tabs, not used for a chat's name, an author, an organizer; a lone carriage return in a message not set in. Full tests 33 + 33 + 9 pass | Yes (1) |
| 10 | Real systems | None. CI on 8652ea5: Windows and Ubuntu pass; macOS again not taken by a runner (no step ran), run again, passed. The live calendar test: this week 204 µs, again 55 µs, next week 2.7 s. The live tools test (`recent_chats`, `read_chat` with `one_line`, against the real Feishu) passes. `ut plugin check` (0.13.0): hello 30 ms, both views and the tool, nothing left out | Yes (2) |
| 11 | Static consistency | 1: the README, a comment and the notes said `+agenda` takes 3 to 7 seconds; round 10 measured 2.7. They now give the runs measured (2.7 to 6.7 in 6 runs) instead of a range that a new run can leave. Every new word and setting is read (`settings.calendar` in 5 places: view, tool list, `events/list`, the read before, the tool) | No |
| 12 | The same again | None. The full tests 3 times: 33 + 33 + 9 each time. The demo's week through the plugin 3 times: the same 2291 bytes | Yes (1) |
| 13 | Edge inputs from lark-cli | None in the code. 1002 events (1000 at one time, a time in UTC, an all-day event from 3 days before to 10 after): all answered in 181 ms (136 KB), earliest first; the UTC time exact (1796090400000); the long event before and after the week. A row with no end made the pretend lark-cli itself panic (it needs the end to choose rows): its limit, not the plugin's, which said "lark-cli failed" and went on; a row with no time is in the unit tests. Full tests pass | Yes (2) |
| 14 | Real systems, again | None. CI on 5a6a153: fmt, clippy, tests pass on Windows, macOS and Ubuntu (each job's 10 steps, at the first try). The live calendar test: this week 214 µs, again 98 µs, next week 2.4 s | Yes (3) |

Rounds 12, 13 and 14 found nothing, one after another: accepted.

## Left as they are

- No real event was read: the real calendar has none in 2026. The rows' shape is taken from
  lark-cli's source (`shortcuts/calendar/calendar_agenda.go`, 1.0.100) and the API's schema
  (`lark-cli schema calendar.events.instance_view`).
- `+agenda` does not give the people invited; the view shows none.
- Only reading: no accept, decline or new event.
