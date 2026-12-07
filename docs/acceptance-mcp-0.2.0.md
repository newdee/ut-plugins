# Acceptance: mcp 0.2.0 (calls)

## Why

0.1.0 told agents which MCP servers this machine has and what they say they do. 0.2.0 lets an
agent call a tool of one of them, where the person allows it: three gates (the plugin may send,
the server is open, a tool that may destroy asks the person each time). Decided by the user on
2026-12-07; the design is `docs/design-mcp.md` section 9.

## What it waits on

Three changes asked of UnifyTerm on 2026-12-07 (design 9.5): a tool's `waitSeconds`,
`person/confirm` passed to the agent as MCP elicitation, and the send lock held only while
counting. Until UnifyTerm releases them, the plugin is built against the shapes asked for:
`WAITS_FROM` in `main.rs` is a guess (0.29) to be set to UnifyTerm's release, and the release notes
name that version. The rounds that count start once the plugin is tested against that release.

## Before the count

Built and tested on Windows (rounds not counted yet):

- **Found by the tests, a fault of the code: a call's deadline left no time to end the server.**
  With a UnifyTerm that waits 10 s, the plugin cut the request at 8 s, then ended the server
  (Windows: `taskkill` twice; macOS and Linux: up to 2 s for it to end by itself). Under the load
  of 16 tests at once the answer came after 10 s: the client gave up (and UnifyTerm would restart
  the plugin). Classified: structural (the time budget counted the request, not what follows it);
  only calls are bound by UnifyTerm's wait (probes run in the background). Fixed at the root: the
  request has the wait less the time to end the server (3 s) and to answer (1 s): 6 s; and on
  Windows the tree is ended once, not twice (the second `taskkill` found nothing to end). Risk:
  a server gets 6 s, not 8, with an older UnifyTerm; with one that reads `waitSeconds`, 285 s.
- **Found by the tests, not the plugin's code: `failures_say_why…` failed 2 runs of 4** ("No answer
  in 5 s" where the crash was expected). Evidence: alone it passed 3 of 3; the crash happens at the
  first request, so it shows only if the pretend server starts within the probe's 5 s, which 16
  tests starting servers at once did not always allow. Hardened: that test gives probes 12 s (its
  slow server waits 20).
- **Found by the tests, a fault of the tests: a test could kill another test's plugin.** `Reaper`
  ends, when dropped, the process whose id a file holds, if one with that id runs. After a test
  had seen that process gone, Windows could give the id to another process: once
  `the_person_is_asked…` failed with "the plugin ended". Three tests had it (two from 0.1.0).
  Fixed in one place: a `Reaper` that has seen its process gone ends nothing. The raw driver now
  keeps the plugin's errors and shows them, should it end.
- **Found by review:** a refusal for a server turned off or not approved said "is reached in a way
  this plugin does not speak"; it now gives the real reason. Servers gone from every file stayed
  open in `calls.json` (the same configuration coming back would be open without the person):
  `c` now drops them.
- After the fixes: the mcp tests 20 times in a row, 31 + 16 passed each; no `fake_mcp` left.
