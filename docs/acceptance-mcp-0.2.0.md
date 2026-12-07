# Acceptance: mcp 0.2.0 (calls)

## Why

0.1.0 told agents which MCP servers this machine has and what they say they do. 0.2.0 lets an
agent call a tool of one of them, where the person allows it: three gates (the plugin may send,
the server is open, a tool that may destroy asks the person each time). Decided by the user on
2026-12-07; the design is `docs/design-mcp.md` section 9.

## What it waits on

Changes asked of UnifyTerm on 2026-12-07 (design 9.5): a tool's `waitSeconds`, `person/confirm`
passed to the agent as MCP elicitation, the send lock held only while counting; UnifyTerm agreed
the same day, for 0.30.0, with the shapes now in 9.5. A fourth, `maybeSent`, was asked after
(below). `WAITS_FROM` is 0.30. The rounds that count start once the plugin is tested against
UnifyTerm's 0.30.0 tag.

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
  in `calls.json` for ever: `c` now drops them (housekeeping; see round 2 for what this does and
  does not do).
- After the fixes: the mcp tests 20 times in a row, 31 + 16 passed each; no `fake_mcp` left.
- **Found by reading UnifyTerm's answer (design gap, structural): a call that may have been done
  was not counted.** UnifyTerm drops a send's reservation on any error answer and tells the agent
  "did not send". The plugin answers its own no-answer at 285 s (before UnifyTerm's timeout), and
  a tool that ran and answered `isError`, as errors: neither would count, and both would read
  "did not send". The root: the `sends` contract has two outcomes, and a call has three. Common
  to every path after the request goes (stdio and HTTP, both eras). Fixed at the root on both
  sides: `client::call` notes when `tools/call` was tried and returns `Called::Unsure` for what
  may have run (`may_have_run`: not a JSON-RPC error, HTTP 4xx or `input_required`); the tool's
  answer then carries `maybeSent: true`; UnifyTerm was asked to count it (message #251).
  Risk: a call refused by the plugin's gates, or by the server before it ran, must stay
  uncounted. Tests: `needs_input` and an unknown tool carry no `maybeSent`; `fails` and the
  cancelled call carry it; unit test of `may_have_run` (6 may, 5 may not).
- **Found by reading UnifyTerm's answer: the question was up to 2,000 characters of arguments;
  UnifyTerm cuts the message at 500.** Fixed: `question_of` shortens the arguments (compact JSON)
  to the room the frame leaves. Its edge test then found a fault: the room kept for `…` cut
  arguments that fit exactly (500 characters became 499 + `…`); fixed, shortened only when they
  do not fit.
- After these: unit 33, plugin 17, all passed; clippy clean; no `fake_mcp` left.
- UnifyTerm agreed to `maybeSent` (message #252) and corrected two assumptions: past
  `waitSeconds` 0.30 drops the late answer and does not restart the plugin (a comment and the
  design said it restarts: fixed); a UnifyTerm before 0.30 answers `person/confirm` with -32601,
  which the plugin already took as "cannot". **Found by review:** the refusal then said "your
  agent cannot show a question", wrong when UnifyTerm is the one that cannot ask: it now names
  both. The driver now also answers -32601 and "cannot": both refuse, ask once, call nothing,
  carry no `maybeSent`. Unit 33, plugin 17, all passed.
- UnifyTerm v0.30.0 out (message #254, tag on ef9142d). The test crates moved to v0.30.0 (the
  lock: ef9142d0). `NEW` is 0.30.0; the cancel test runs as 0.28 (`OLD`), the 6 s path. Two tests
  added through `ut mcp`'s own `Toolbox`: no / yes / `maybeSent` / not counted / 12 s wait, and
  listing only with `agents = "send"` plus no way to ask. One expectation of the test was wrong
  (3 calls reach the server; 4 do: `needs_input` reaches it and does nothing): fixed in the test.
  Unit 33, plugin 19, all passed.

## Rounds

### Round 1 (2026-12-07): static consistency. Found problems: not counted

- Words: 107 declared, each set in both languages, none unused. Constants: 37, none used only
  where declared. Workspace clippy 0 errors, fmt 0 diffs.
- Claims of README, release notes and design checked against the code one by one. Held: the
  three gates, `calls` / `callable`, 4 MiB, the question's 500, server requests answered -32601
  (unit test `client.rs`), 285 s / 6 s. Not proven: the HTTP cancel. Test added
  (`a_call_over_http_with_no_answer_in_time_is_closed_and_answered_in_time`): both eras answer
  within 10 s as an old host, with `maybeSent`. Passed.
- **Found: a legacy session's end (`DELETE`) had no time limit** (the agent had none; only
  `post` set one). A server that never answers it held a probe for ever (the row "probing") and
  a call (no answer; the run's next calls behind it). Common: the one `end_session` of probe and
  call, since 0.1.0. Structural: "no request without an end" was kept by each request, not by
  the agent. Fixed at the root: the agent's own limit is the context's time (no request can go
  without one), and the `DELETE` has 1 s (within the 3 s a call leaves for ending its server).
  Proved: test `a_session_end_that_never_answers_holds_neither_a_probe_nor_a_call` (pretend
  server `--delete-hangs`) with the fix 2.29 s, passed; the fix taken back: "still probing" after
  30 s, failed. A slip on the way: the first failing run was the pretend server not starting
  (`--test plugin` does not build the examples), not the hang; caught before it was taken as the
  proof.
- **Found: two claims without a source**: "Claude Desktop" cannot show a question (README) and
  "(Claude Code, Codex)" show it (release notes). Both taken out; the release notes say what is
  needed (a client that declares and shows elicitation).
- Not the code: `unifyterm-github` `no_runs_a_failed_read_and_a_slow_one_are_said` failed once in
  the workspace run ("Reading this pull request's Actions… (1)", a timing message). Evidence: this
  branch changes nothing in `github/` (last commit there d7f069c); alone it passed 3 of 3
  (15.4–15.9 s). Inference: the load of the workspace's tests at once. Left for github.
- After the fixes: mcp unit 33, plugin 21, all passed; clippy clean; no `fake_mcp` left.

### Round 2 (2026-12-07): mechanism alive (mutations). Found problems: not counted

16 mutations, each one change, the whole mcp suite run on each (script
`Mutate-Mcp-0-2.ps1`, outside the repository). 13 killed:

| Mutation | Killed by |
|---|---|
| M1 `open()` always true | kept unit test |
| M2 never "may destroy" | tools unit test |
| M3 no answer without `maybeSent` | the stdio and HTTP no-answer tests |
| M4 tool error without `maybeSent` | the two 0.30 tests |
| M5 never `Unsure` | the stdio and HTTP no-answer tests |
| M6 host version ignored (always 6 s) | the 7 s and 12 s tests |
| M7 no cancel sent | the stdio cancel test |
| M8 no `Mcp-Param-*` header | client unit test |
| M10 session end without limit | the hanging-`DELETE` test |
| M12 `input_required` counted | client unit test |
| M13 fingerprint not checked | kept unit test |
| M14 open gate skipped in the call | two plugin tests |
| M15 "no" taken as yes | two plugin tests |

Survived, 3:

- **M9 (the question's arguments not shortened): found, redundant code.** The arguments come
  last in the question, so shortening them to the room the frame leaves gave what cutting the
  whole at 500 gives: the first step changed nothing. Simplified to one cut; the assumption (the
  template ends with `{arguments}`, both languages) is now a unit test. M9 against the new code
  (no cut): killed by the unit test.
- **M11 (servers gone not dropped): found, no test, and a comment and this record overstated it.**
  The drop happens at the next `c`, not when a server goes. Until then one that comes back
  unchanged at the same place is what the person opened: still open. Dropping it on every
  reading would close the servers of a file read while the person edits it. Comment and record
  now say so; test `servers_gone_from_every_file_leave_the_open_list_at_the_next_c` added. M11
  again: killed by it.
- M16 (the agent's own time limit removed): survives by design. Every request sets its own
  limit, so none reaches the agent's; the agent's is the guard for a request added later
  without one (round 1's root fix). Not testable without such a request. Kept.

After: mcp unit 33, plugin 22, all passed; clippy clean; fmt clean; no `fake_mcp` left; tree
put back after each mutation (`git status`: only the fixes).
### Round 3 (2026-12-07): logic and invariants on every way in. Found a problem: not counted

Invariants checked on every path of `mcp_call`, probe and the tools:

- No key in an answer: every path of `call_tool` that carries a server's words goes through
  `hidden` (done, tool error, no answer, unsure, failed); refusals are the plugin's words and the
  agent's own input. Holds.
- No request without an end: round 1's fix (the agent's own limit; each request its own). Holds.
- Every command ended: `call_stdio` ends it on every path, a failed greeting included. Holds.
- **A plugin's line within UnifyTerm's 8 MiB: did not hold.** The bounds on a server's words
  counted UTF-8 bytes, and the line is JSON: a control character is six bytes there (`\u001b`, a
  terminal's colours), `"` and `\` two. `answer_of`'s 4 MiB could reach 24 MiB; `add_tools`'
  2 MiB of tools (0.1.0, its names, titles and descriptions; schemas were measured written)
  12 MiB, in `mcp_tools` and in details. Common in mcp (the two bounds near 8 MiB); the other
  plugins checked: their bounds on outside text are 512 KiB (git, github diffs: 3 MiB at worst)
  and 128 KiB (rss): within. Structural: the bound was on a size that is not the line's. Fixed
  at the root: `client::json_size` (serde_json's escapes), used by both bounds. Tests:
  `json_size` equals serde_json's output for every ASCII character and a mixed text; an answer
  of 4 Mi ESC characters is at most 4 MiB + 100 written; 100 tools of ESC descriptions stay
  within 2 MiB written. Each mutated back to UTF-8 bytes (3 mutations): killed.
- After: mcp unit 35, plugin 22, all passed; clippy and fmt clean; no `fake_mcp` left.
### Round 4 (2026-12-07): edges and damaged input. Clean: count 1

- A damaged `calls.json` (half a file): read as empty (the kit moves it aside), so nothing is
  open; the call is refused "not open". Test `a_damaged_list_of_open_servers_opens_none`:
  passed (one call before the damage reached the server, none after).
- An unreadable `calls.json` (held by another program): the kit starts without it: nothing open.
  The kit's own tests cover both (`kit/src/state.rs`, 4 tests).
- A person's answer that is neither yes nor no (`"maybe"`): "cannot", nothing called; added to
  the driver's loop with "cannot" and -32601: passed.
- A header value with a line break (`a\r\nX-Injected: 1`, a header injection): sent as
  `=?base64?…?=` (only space and printable ASCII go as they are); unit test line added: passed.
- Already covered, rechecked: arguments not an object (refused, before any ask); a question
  over 500 characters (cut, unit tests at 499/500/501 and a frame over 500); a host version of
  exactly 0.30.0 (`NEW` in the tests: 285 s); calls to a server of 1000 tools (the tool found by
  name).
- Tests: mcp unit 35, plugin 23; workspace 21 suites, 398 passed, 0 failed; clippy 0 errors; no
  `fake_mcp` left. No problem found in the code: the new tests passed at their first run.
### Round 5 (2026-12-07): another system (macOS) and the same bytes. Found a problem: not counted

- The same bytes: test `the_same_world_gives_agents_the_same_bytes` (one probe, then three runs
  for agents: `mcp_servers`, `mcp_tools`, a call to each of three servers): equal each time. The
  probe's time is given as a time (`probed_at`), not "N s ago". Passed.
- **The Mac (Rust 1.100.1, a temporary folder of its own, a pane of its own): found, 6 HTTP
  tests failed** ("failed" where "ready"). The Mac's environment names a proxy (`all_proxy`; the
  names only were read, not the values), and ureq takes it: requests to `127.0.0.1` went to the
  proxy, whose `127.0.0.1` is its own machine. Not the tests' world alone: a person with a proxy
  set and an MCP server on this machine (common for HTTP servers) could not probe or call it.
  Common: mcp's HTTP client and the kit's fetcher (rss) take the proxy the same way, since 0.1.0
  (the 0.1.0 rounds on the Mac passed: inference, that pane's environment had no proxy then).
  Structural: the proxy rule did not hold what is always true, that this machine is reached
  directly. Fixed at the root in the kit: `address::is_loopback` (`localhost` and names under
  it, `127.0.0.0/8`, `::1`, `::ffff:127.0.0.1`; not `0.0.0.0`, not a host after `@`), and no proxy,
  UnifyTerm's or the environment's, for such an address: mcp's agent for that server; the kit's
  fetcher per request. Tests: kit unit test (9 addresses that are, 10 that are not), kit
  `this_machine_is_fetched_past_the_proxy` (a proxy that answers nothing), mcp
  `a_server_on_this_machine_is_reached_past_any_proxy`; each with the rule taken out: failed.
- **Found with it: rss's `the_proxy_given_is_the_way_out` failed on the Mac**, then on Windows.
  It asked for local feeds through a dead proxy and expected them unread: the old rule. A slip of
  mine: the kit changed and only mcp's and the kit's tests ran before the commit. The test's aim
  holds for a feed elsewhere: rewritten with the pretend server as the proxy and a feed at
  `feeds.example` (asked of the proxy, or not at all: it does not resolve), and a new test that a
  local feed is read past a dead proxy (old rule: failed; new: passed). rss's README says so.
  rss changes when it is next built and released: noted for its next version.
- After: Windows workspace fmt 0, clippy (all features) 0, 21 suites 403 passed, 0 failed. The
  Mac (16a7671): clippy (workspace, all features) 0 errors; mcp, kit, rss twice: 35 + 25, 32,
  8 + 21 passed each; no `fake_mcp` left.
### Round 6 (2026-12-07): code correctness: error paths, resources, runs side by side. Clean: count 1

- **Two window runs saving `calls.json` from stale memory** (one could open a server the person
  closed in the other): suspected, asked of UnifyTerm (message #261). Answer (#262): one window
  run of a plugin at a time (the machine lock `plugin-NAME`; a second window says "runs in
  another UnifyTerm window" and takes over only when the first run ended, reading the files
  fresh); two data directories give two `calls.json`. The premise does not hold: no change.
- What does run beside the window: runs for agents (one `ut mcp` an agent session, for the whole
  session). They must read `calls.json` at each call: they do (`kept_calls` loads the file in a
  tools run). Not tested with one run kept alive: test
  `a_server_closed_while_an_agents_run_lives_is_closed_to_it_at_once` (open, call, close in the
  window, call refused, open, call) passed; with the run reading the file once at its start
  (mutation): failed.
- **The cancel names the call**: the pretend server now logs a cancel only when its `requestId` is
  the slow call's id; the test runs both eras (the legacy greeting takes id 1 first): passed both;
  the cancel naming the next id (mutation): failed ("no cancel of the call").
- Error paths read: a failed start leaves no process (`Running::start` fails before one); a failed
  greeting still ends the command, and over HTTP ends no session (none was given); a server
  streaming notifications without an answer is held by the request's limit and the 16 MiB answer
  bound; an ask of the person blocks the run's next request only, and `ut mcp` calls a plugin's
  tools one at a time anyway.
- Tests: Windows workspace fmt 0, clippy (all features) 0, 21 suites, 404 passed, 0 failed; no
  `fake_mcp` left. No problem in the code found; two tests made stronger.
### Round 7 (2026-12-07): static consistency (docs against code, settings, privacy). Found: not counted

- **A picture's size was short for base64 without padding**: `content_text` gave
  `len / 4 * 3 - padding`, so "AA" (1 byte) was "0 bytes" and "AAA" (2) was "0 bytes". One place
  (no other base64 size in the workspace: `git grep`), an edge left out. Fixed to
  `(len - padding) * 3 / 4`; test `a_pictures_size_is_its_bytes_padded_or_not` (9 cases, padded,
  unpadded, empty, around spaces) passed; with the old sum: failed ("AA": 0 bytes).
- **The design said what the code does not**: section 9.4 named a picture "41 KiB" (the code
  says bytes, as the README) and gave structured content "when given" (the code: when no text
  gives it already, as the README and the code's comment). The design now says what the code does.
- Checked and the same: every constant the README and the design name (1000 tools, 64 KiB a
  schema, 200 characters, 32 KiB, 2 MiB of tools, 4 MiB of an answer and of `mcp_servers`, 500
  characters, 300 s, 15 s, 6 s, 1 s, 5 to 50 for `probe_seconds`) against `mcp/src`; the one
  setting (`probe_seconds`) is read; the four keys (`p`, `P`, `R`, `c`) and the three tools as the
  README lists them.
- Privacy scan of the 18 files the branch changes and its commit messages: the name of the tool
  that carried messages to UnifyTerm stood in 4 lines of this record. It is already in records on
  main the same way, so nothing new was out; still, named "message #" here, and the scan now looks
  for it. After: 0 hits.
- After: Windows workspace fmt 0, clippy (all features) 0, 21 suites, 405 passed, 0 failed.
### Round 8 (2026-12-07): bounds and odd inputs (others' text in the plugin's own words). Found: not counted

- **Placeholders were filled one after another**, so text others wrote that holds a placeholder
  was filled again: a tool named `{arguments}` or titled `{server}` changed the question the
  person reads before a call that may destroy (the arguments shown twice, the server's name in the
  title); a feed titled `My {count} notes` was added as "My 1 notes". Common: every chain of
  `.replace("{…}", …)` where an earlier value is others' text: mcp's call question, its
  answers (`{tool}` then `{server}`, `{server}` then `{n}`), rss's "added" and "already a feed"
  notes (searched: 23 `replace("{` in the workspace; the other 19 fill one placeholder, which is
  safe). Structural (the way of filling), so fixed at the root: `kit::text::fill(template,
  values)` fills every `{name}` in one pass and never reads what it put in; mcp and rss use it for
  every template with more than one placeholder.
- Tests: kit unit test (a value holding another name, a name not given, a lone `{`, the empty
  template, the same name twice, text around it in Chinese) passed; mcp's question test with a
  tool named `{arguments}` and titled `{server}`: passed, with names filled first (mutation):
  failed; rss's add test now names the feed `My {count} notes {place}`: passed, with either rss
  chain put back (two mutations): failed ("My 1 notes", and the "already" note).
- `mcp_call` with `"arguments": null` is refused ("arguments must be an object"), as with any
  value not an object; left so (a schema with `"type": "object"`; the agent is told why).
- Also: `call_tool` passed clippy's 100 lines with this change; what came of the call is now its own
  function (`answer_of_call`), the same branches.
- rss changes (as the proxy one, round 5) when it is next built and released.
- After: Windows workspace clippy (all features) 0, 21 suites, 406 passed, 0 failed (fmt: the
  test edit was not formatted; formatted, rss plugin suite again 21 passed).
### Round 9 (2026-12-07): each mechanism alive (mutations). Clean: count 1

- 21 mutations, each breaking one mechanism, the whole mcp suite (unit and plugin) run on each,
  the file put back after each (`git diff` after: empty). The 16 of before, M15 retargeted to the
  call as it now reads, and 5 new for what rounds 5 to 8 added: a server on this machine through
  the proxy (M17), a run for agents reading the open list once (M18), the cancel naming the next
  id (M19), the question filled in two passes (M20), the old picture sum (M21).
- Killed: 20 of 21, each by the test meant for it (and often more). M16 (the agent's own time
  limit removed) survives, as before: it is a guard behind the request's own limit, which every
  path sets; recorded in round 2.
- After: mcp 36 + 26, kit 33 passed; no `fake_mcp` left. No problem found.
### Round 10 (2026-12-07): another system (macOS) and the same results run after run. Clean: count 2

- The Mac (5d9eefa, Rust 1.100.1, its own temporary folder and pane): fmt 0; clippy (workspace,
  all features) 0 errors; workspace tests 21 suites, 407 passed, 0 suites with a failure, 0
  `FAILED` or `panicked` lines. One more than Windows (406): procs' unit suite has 26 on macOS, 25
  on Windows, its macOS-only test (`procs/src/kinfo.rs`, `the_kernels_table_is_read_whole_…`);
  procs is not changed on this branch. The other 20 suites: the same counts on both.
- A slip in my check, not in the code: the first summary line on the Mac said "failed-suites 21"
  because the `awk` read the wrong field (`$6` is "0", compared with "0;"). Counted again with
  `grep`: 21 suites with " 0 failed", 0 without. Only that count was redone.
- The same results: mcp's suites 3 times on the Mac and 3 times on Windows: 36 + 26 passed each
  time, on both; `the_same_world_gives_agents_the_same_bytes` in each (three runs for agents,
  each its own process, equal bytes). No `fake_mcp` left on either.
- No problem found.
### Round 11 (2026-12-07): invariants at every entry. Found: not counted

- Entries to `tools/call`: one (`call_tool`, then `Plugin::call_server`, then `client::call`); the
  gates come first in it (a run for agents, the server found and probeable, opened with the same
  fingerprint, its probe ready with the same fingerprint, the tool in it, arguments an object, the
  person's yes for a tool that may destroy). Asking: one entry (`ask_person`, only from
  `call_tool`, after the run-for-agents gate). Keys: every failure text goes through `hidden`;
  `reach_of`'s errors name no value.
- **A server the person added could not be called by a run for agents started before the add**
  ("Did not start: No such server: mine"); one removed stayed reachable to it by its old secret
  names. `reach_of` looked in the list held in memory since the run started, where the list
  shown to agents (`servers()`) read `added.json` fresh. A run for agents lives as long as the
  agent's session, so this is the usual case, not a corner: add a server, open it, ask the agent.
  Common: the assumption of round 6 (a run for agents reads the window's files at each use);
  `calls.json` and `probes.json` had a reader each (`kept_calls`, `kept_probes`), the person's
  list had its reading written inside `servers()`, and `reach_of` went around it. Structural:
  now one reader, `kept_added`, used by both. Every other use of the lists in memory is in the
  window's run only (actions, adds, removes, keeping a probe): read, listed. Never released: 0.1.0
  made no calls from a run for agents. No test called a server the person added: new test
  `a_server_you_add_is_called_by_an_agents_run_started_before` (add, probe, open in the window;
  the earlier run calls it, no key in the answer; removed in the window: refused to the same
  run) passed; with `reach_of` on the list in memory (M22): failed.
- Window's run unchanged (`kept_added` gives it the list in memory, as before).
- After: Windows workspace fmt 0, clippy (all features) 0. The first test run stopped at
  git's `a_round_the_time_runs_out_on_is_made_up_by_the_next` (8 of 16 slow repositories
  "unreadable"). Not this code, with evidence: git is not changed on this branch and uses none of
  the kit's changed parts (`git grep` for `address::`, `text::fill`, `Fetcher` in git/src: none);
  the test's own comment says how many are read depends on the machine's load, and it ran beside
  the other 20 suites right after 22 mutation builds; alone 3 times: passed. The inference is
  that load made the 5 s statuses late. Again with `--no-fail-fast`: 21 suites, 407 passed, 0
  failed; no `fake_mcp` left.
### Round 12 (2026-12-07): code correctness (time and resources). Found: not counted

- **The person's secrets were read outside a call's time.** `call_server` read a server of the
  person's (its address and token, `secret/get`, up to 5 s each) and then gave the request its
  whole time. With UnifyTerm 0.30: 285 + 10 + 3 = 298 s, inside 300. With an older UnifyTerm
  (10 s): 6 + 10 + 3 = 19 s, past it, against what `call_within` says ("the plugin's answer
  arrives while UnifyTerm still waits"). One place, an edge (slow secrets): fixed there.
  `reach_of` takes how long its secrets may take in all (each still at most 5 s); a call gives it
  its own time and the request what is left; a probe gives it 10 s, as before. New test
  `reading_your_servers_secrets_is_in_a_calls_time` (the raw driver now answers `secret/get`
  itself, here after 2.5 s each; a UnifyTerm of 10 s; a slow tool): answered in 7.4 s; with the
  request given its whole time after the secrets (M23): 11.0 s, failed. The design says so (9.4).
- Read and unchanged: a stdio server is ended and its children with it on every path (the
  tests' `Reaper`); an HTTP session is ended with 1 s; the person's answer has 130 s, outside the
  call's time, as UnifyTerm stops its clock while it asks (agreed, message #250).
- After: Windows workspace fmt 0, clippy (all features) 0, 21 suites, 408 passed, 0 failed; no
  `fake_mcp` left.
### Round 13 (2026-12-07): bounds and odd inputs (saved state, names). Found: not counted

- Damaged saved state: `kit::state::load` moves a damaged file aside (kept, never overwritten)
  and starts without it, in any run; a run for agents that meets a damaged `added.json` lists
  none of the person's servers and calls none, the same in both (one reader, round 11). Read,
  unchanged.
- **A name two servers answer to picked the first found.** `find_server` takes an id exactly,
  else the first server whose id or name is the name in any case. Two servers "Docs" and "docs"
  (two agents' files, or one file) and a request for "DOCS": the first in the order found, for a
  call too (a send to a server the agent did not mean, if both are open). One place: the other
  sends (Feishu's by a chat id, GitHub's on the row at the cursor) take no names (`git grep`).
  An edge, fixed there: more than one alike is refused, "More than one server answers to "DOCS":
  give one of their ids: Docs, docs" (Chinese too). New test
  `a_name_two_servers_answer_to_is_refused_not_guessed` (the exact id answered; `mcp_tools` and
  `mcp_call` with "DOCS" refused; nothing called) passed; first alike taken (M24): failed.
- First workspace run: 21 suites, 408 passed, 1 failed:
  `a_session_end_that_never_answers_holds_neither_a_probe_nor_a_call` ("the call: 5.84 s", bound
  5 s). The test's bound, not the code, with evidence: alone 3 times the whole test took 3.27,
  2.29 and 2.21 s; what it tells apart is the plugin's 1 s for a session end against the pretend
  server's 60 s hang, and the run had every suite at once. Inference: load. Hardened: 20 s for
  the probe and the call (still killing M10, the end unbounded: checked).
- After: Windows workspace fmt 0, clippy (all features) 0; the failed test again: passed (2.30 s).
### Round 14 (2026-12-07): each mechanism alive, and another system. Found: not counted

- 24 mutations (the 21 of round 9, and M22 to M24 for rounds 11 to 13), the whole mcp suite on
  each: 23 killed, each by the test meant for it; M16 survives as before (a guard). `git diff`
  after: empty.
- The Mac (483543a): fmt 0, clippy (workspace, all features) 0, 21 suites, 0 with a failure, 0
  `FAILED` or `panicked` lines; the same counts as Windows but procs' macOS-only test.
- **Found while reading the catalog entries (for UnifyTerm 0.31's translations, message #267):
  what 0.2.0 tells of itself said agents only read.** mcp's catalog description ("agents read the
  same through two tools", shown on UnifyTerm's plugins page), the repository README's row, and
  `main.rs`'s own comments ("through two tools that only read", "A run for agents never starts a
  server"; and at the refusal of actions in a run for agents, "it never starts a server") were
  0.1.0's. Not a word on calls, the thing 0.2.0 adds. Common to every place that describes the
  plugin: searched (`git grep` for "two tools", "only read", "never starts a server" in mcp, the
  design, the README): the rest is right (mcp's README; the design's section 8 is about the two
  tools that read; 0.1.0's notes are 0.1.0's). Fixed: the description, the README's row and the
  three comments now name `mcp_call`, the person's opening of a server, and the question before a
  tool that may change things. A slip of the docs, not of a test: no code changed.
### Round 15 (2026-12-07): static consistency after the rebase onto main. Found: not counted

- The branch was put on main (ec648e3: every plugin's catalog entry in Chinese, `cargo xtask check`
  now needs it; `docs/acceptance-zh-catalog.md`); no conflict. mcp's Chinese description was
  0.1.0's ("agent 通过两个工具读到同样的内容"): now it tells of calls, as the English (round 14).
  `cargo xtask check --tag mcp-v0.2.0`: passed.
- **Found: the release notes and the design did not say that a name two servers answer to is now
  refused** (round 13). `mcp_tools` is 0.1.0's, and took the first found: a change a person or an
  agent can see. The notes ("Changed") and the design (section 9, the arguments of `mcp_call`)
  now say it. The notes' other words read against the code: the column "Calls", "on"/"off", the
  key's title, `calls`, `callable`: as the code gives them.
- Privacy scan of the 21 files the branch changes from main and its commit messages: 0 hits.
- Tests: fmt 0; clippy (workspace, all features) 0; the workspace 21 suites, 411 passed, 1
  failed: git's `a_round_the_time_runs_out_on_is_made_up_by_the_next` (1 of 16 slow repositories
  "unreadable"), as in round 11. Not this code: git is not changed on this branch (0 files from
  main); alone 3 times it passed (18.5, 18.5, 18.3 s); the test says itself that it depends on the
  machine's load, and it ran beside the other 20 suites. Twice now under the whole workspace: to
  be made steady in git's next version (its time per repository against a busy machine), noted
  there, not changed here.
### Round 16 (2026-12-07): code correctness of what rounds 11 to 15 changed. Clean: count 1

- Read, line by line: `kept_added` (the window's run: the list in memory, as before; a run for
  agents: the file), `reach_of` (each secret at most 5 s and all within what it is given: a probe
  10 s as before, a call its own time), `call_server` (the request gets what the secrets left; at
  0 the request ends at once with no answer, before anything is sent), `find_server` (the id
  exactly first; one alike taken; more refused, the name quoted as JSON and put in once by
  `fill`, so a name holding `{ids}` stays), the Chinese words. Two reads of `added.json` in one
  call (the list, then the reach): a person removing the server between them gets "No such
  server", which is right.
- A comment of round 14 was one line of 135 characters; the workspace has no bound on comment
  lines (79 lines over 100 in mcp, kit, rss and xtask, `kit/src/http.rs:2` among them), so not a
  problem; wrapped anyway, being mine.
- Tests: fmt 0; mcp 36 + 29, rss 8 + 21, kit 33, xtask 13 passed; no `fake_mcp` left. No problem
  found.
### Round 17 (2026-12-07): another system (macOS), on main as it now is. Clean: count 2

- The Mac (c2c1376, the branch on main; its own clone in a temporary folder, put on the branch):
  fmt 0; clippy (workspace, all features) 0 errors; the workspace 21 suites, 413 passed, 0 with a
  failure, 0 `FAILED` or `panicked` lines (Windows has 412 tests: procs' macOS-only test is the
  one more); git's slow test passed there; mcp's suites twice more: 36 + 29 each;
  `cargo xtask check --tag mcp-v0.2.0` passed (the Chinese entry found); no `fake_mcp` left.
- Windows: mcp's suites twice more, 36 + 29 each; no `fake_mcp` left.
- No problem found.
### Round 18 (2026-12-07): each mechanism alive, on main as it now is. Clean: count 3, accepted

- The 24 mutations on 768010f, the whole mcp suite on each: 23 killed, each by the test meant for
  it; M16 (the agent's own time limit removed) survives, a guard behind every request's own limit
  (round 2). `git diff` after: empty.
- No problem found. Three clean rounds in a row (16, 17, 18): accepted.

## Accepted

18 rounds; counted from round 16. Each problem found in rounds 5, 7, 8, 11, 12, 13, 14 and 15 was
fixed at its cause, with a test that fails without the fix (mutations M17 to M24). Known and left:
M16 (a guard); git's slow test under the whole workspace (load; for git's next version); rss
takes the kit's proxy and template fixes at its next release.