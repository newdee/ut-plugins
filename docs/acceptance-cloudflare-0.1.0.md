# Acceptance: cloudflare 0.1.0

The new plugin `cloudflare` (zones and DNS with their traffic, Workers and Pages, D1, KV and R2,
cloudflared tunnels, over Cloudflare's own `cf` CLI; read only). Design:
`docs/design-cloudflare.md` (decided 2026-12-12). Released after three clean rounds in a row.

Rules: each round reads the code from another angle and runs the tests; a fault in the code or
the docs restarts the count; a fault in a test's expectation, the test harness or the
environment does not, with the evidence written here. Machines: Windows 11 (this one, cf 1.1.0
through npx's cache, node 22+), Linux (WSL Ubuntu), the Mac (macOS, aarch64). Every account,
zone, name and token in tests and here is made up.

## The made-up Cloudflare

- `examples/fake_cf.rs`: a pretend `cf`, answering a made-up world (`world.json`) in the forms the
  real cf 1.1.0 printed against a pretend API (result JSON on stdout, `result_info: {…}` on
  stderr, errors in cf's box with `[code]`), its lists shaped as Cloudflare's API reference
  (OpenAPI) shows. It pages as asked (Pages at most 10 a page), logs each call with its account and
  telemetry setting, can be slow, and counts calls running at once.
- A pretend GraphQL Analytics API inside `tests/plugin.rs` (`--pretend-api <base>`): zone groups
  by hour, cache status and status code; Workers invocations; a wrong token refused in GraphQL's
  words.
- `tests/real.rs` (ignored): the **real cf** against a made-up Cloudflare REST API served by the
  test (`CLOUDFLARE_API_BASE_URL`, a made-up `CLOUDFLARE_API_TOKEN`, a temporary home so cf's own
  state stays out of the person's): 60 zones over two pages of 50, 12 Pages projects over two
  pages of 10, D1 refused with code 10000, the tunnels' query (`tun_types=cfd_tunnel`,
  `is_deleted=false`), and the live tail ending in cf's words.

## Before the rounds (found while building, fixed)

- The `l` key (sign in) was `on: view` in Accounts while `w` was `on: item` there: UnifyTerm's
  testkit said `l` was taken by the list of views. Now `on: item` (the signed-out row is an item).
- cf on Windows installed into a project (`node_modules/.bin/cf.cmd`) was not found, only the
  global npm layout. Now both; unit test `cf_is_found_as_npm_installs_it`.
- README claimed agents are told rows are data; UnifyTerm's views have no field for that. The claim
  is gone. The README's numbers line now lists what each view's numbers are.
- `docs/design-cloudflare.md` updated to the code: no `--quiet`; Pages bound 50; Worker details
  (Workers Logs on/off, no compatibility date); Pages details (latest and production deployments);
  numbers' columns empty without a token; token scopes cannot be checked; tokens cut to 4 chars;
  cf's notices in the log; `T` on accounts.
- Review before round 1 found, fixed, with tests:
  - Signed out, after `l` and a sign-in in the tab, the views stayed "signed out" up to
    `refresh_seconds` (300 s). Now cf is asked again every 10 s while signed out. The plugin test
    changes the world only after the read `l` woke, and the views fill in 10.7 s; with the wait
    set back to 300 s the same test fails ("not read in time", 32 s).
  - A log event without a message was shown as its whole JSON, unbounded. Now cut at 2,000
    characters (test: a 5,000-character event).
  - A tunnel's name went into the notice's title without being made one line. Now `one_line`.

## Round 1: static consistency (Windows)

Review: 130 of 130 words used in `main.rs`; the settings `profile`, `cf`, `refresh_seconds` read
(`locale` by the kit); the design's columns, filters, keys, bounds and colors compared with
`manifest_of`, the rows and `zone_status`.

Found, fixed: the README's example setting `cf = ".../npm/cf.cmd"` ran the `cmd` file, so a call
ended at its 30 s limit ended `cmd` and left node running (PATH's cf was already run with node
itself). Now a setting naming `cf.cmd` is found as on PATH; unit test
`cf_is_found_as_npm_installs_it` checks the setting gives node and the script. **Round 1 does not
count.**

Tests (Windows, the workspace at the code before the `cf.cmd` fix): 82 suites, 1,064 passed,
0 failed. The plugin's own after the fix: 16 unit, 15 plugin tests passed.

## Round 2: code correctness, error paths (Windows, Linux)

Review: `cli.rs` (paging ends: by `total_pages`, else `total_count`, else a full page; every loop
ends as items grow or a page is empty; `trouble_of`; `hide_tokens`), `graphql.rs` (errors with and
without data; a zone missing from the answer gets GraphQL's first error), `read_fresh`,
`read_account`, the log's thread, the token's add, update and remove.

Found, fixed:

- `cf auth whoami` answering `authenticated: true` with `tokenValid: false` (a login expired or
  revoked) was taken as signed in: every list then failed on its own. Now it is signed out, with
  `l` to sign in again. Fake: `token_invalid`; plugin test
  `a_token_cloudflare_no_longer_takes_is_signed_out` (only `auth whoami` is called). With the
  check taken out, the test fails (30.8 s, not read in time).
- `hide_tokens` missed Cloudflare's Global API Key (37 hexadecimal digits). Now cut too; unit test.
  Ids of 32 hex digits are still kept.

**Round 2 does not count.**

Tests: Linux (WSL, the workspace at c5727c9) stopped in the linker of another crate
(`ut-queuewin`: `ld terminated with signal 7 [Bus error]`): WSL's `/tmp`, 16 GB in memory, was
98% full, 16 GB of it this run's own `target`. Not the code (aws's acceptance saw the same, and the
next run at 53a9d39, on disk, passed). The Linux script now clones into the home folder on disk.

## Round 3: edges and degenerate input (Linux)

Tests: Linux (WSL, the workspace at 53a9d39, on disk): 82 suites, 1,064 passed, 0 failed, 369 s;
the plugin's 16 unit and 16 plugin tests among them.

Review: empty lists (a zone without records, an account without Workers), corrupt `hidden.json`
and `token.json` (the kit sets them aside and starts without), whoami without an e-mail (its
`authSource` shown), accounts listed only through their zones, the hidden list against the
accounts read.

Found, fixed:

- Every account read hidden (one hidden while another was shown, the other gone from the login
  since): every view was empty with nothing said, against "one always stays shown". Now all are
  shown then, and Accounts says so (not "hidden"). Plugin test
  `every_account_read_hidden_shows_them_all`; with the fallback taken out it fails (30.8 s).
- DNS records were read for zones without an account id, which no view shows. Now only the zones
  of the accounts shown are read, as the views show them.

**Round 3 does not count.**

## Round 4: does each mechanism change what comes out (Windows, the Mac)

Review: each setting and input against what changes because of it. `profile` (every call has
`--profile`, test), `refresh_seconds` (the wait of `watch`), the token (numbers appear and go,
test), hidden accounts (calls and rows, test), the proxy.

Found: the design said UnifyTerm's proxy is given to cf as `HTTPS_PROXY`, as if cf's calls went
through it. Checked with the real cf 1.1.0 (`cf-probe/proxy-probe.mjs` in the scratchpad: a local
listener as the proxy, an API host that never resolves, so nothing leaves the machine):
`cf zones list` sent no `CONNECT` and failed on the name ("fetch failed"), with and without
`NODE_USE_ENV_PROXY=1`; node's own `fetch` in the same setting sent one. cf's help says its
streaming connections (the live tail) use `HTTPS_PROXY`. The plugin cannot change cf, so the fault
is the docs': the design and the README now say the lists go direct and the tail and the numbers
go through the proxy. A plugin test (`an_http_proxy_is_given_to_cf_and_a_socks_one_is_not`) holds
what the plugin itself does; with the variable not set it fails. **Round 4 does not count.**

Tests: the Mac (13754b1): fmt 0, clippy `-D warnings` 0; the workspace 82 suites, 1,064 passed,
0 failed (540 s); the plugin's 16 unit and 17 plugin tests among them.

## Round 5: the same input, the same output (Windows, Linux, the Mac) — clean, 1 of 3

Review: what reaches the output from a clock or an unordered collection. The clock gives the read's
time, the 24 hours asked of GraphQL and the times of log lines; the one `HashMap` holds open log
streams and is never shown. Rows are in Cloudflare's order under accounts sorted by name, then
id; counts and the reads by account and zone are `BTreeMap`s.

New test `the_same_world_is_said_the_same_each_time`: two runs on one world, every view under each
filter, its numbers and each row's details, compared as one text (more than 10,000 characters).
With the clock put into the zones' plan cell, it fails ("two runs differ").

Tests:

| Machine | commit | fmt | clippy | workspace | the plugin's tests, 3 runs |
|---|---|---|---|---|---|
| Windows | 2407e9d | 0 | 0 | — | 34, 34, 34 passed |
| Windows | 2407e9d | | | `ut plugin check` (0.39) 3 runs, the timing line dropped: SHA-256 0be67456d402 ×3 | |
| Linux | fe5d8b7 | | | 82 suites, 1,067 passed, 0 failed, 372 s | |
| the Mac | 2407e9d | 0 | 0 (`-D warnings`) | 82 suites, 1,065 passed, 0 failed, 364 s | 34, 34, 34 passed |

Nothing found in the code. fe5d8b7 adds only the test.

## Round 6: the rules held at every way in (Windows)

Review: each rule against each method that reaches the plugin.

- Read only: the cf commands run are `auth whoami`, eight lists, `r2 buckets list`,
  `observability tail`, and `auth login` in a tab the person runs; GraphQL is asked queries only
  (no `mutation` in `graphql.rs`). Held.
- No token shown: errors of a list (`Part::of` through `said`), cf's own (`trouble_of`), GraphQL's
  (`said_of`), log lines and cf's notices all pass `hide_tokens`. Held.
- Agents change nothing: `answer` refuses `action/run`, `log/*` and `sources/add|update|remove`
  in a run for agents, before any of them. Held.

Found, fixed:

- A run for agents read Cloudflare only on `rows/list`: numbers (`stats/get`), details or a chart
  asked first said "not read". Now `answer` reads, when old, for any of the four. Test: the agents'
  test asks the numbers first (3 zones); with only `rows/list` reading, it fails.
- A hidden account's rows are in no view, but `row/get` still gave a zone's details (every zone
  comes in one list). Now details of a hidden account's row are refused as gone. Test: in the
  hidden test, agents asking the lab's zone are refused; with the check taken out, it fails.

**Round 6 does not count.**

A test's fault, not the code's (the count is not restarted for it): run beside the other tests,
`the_same_world_is_said_the_same_each_time` failed 3 times of 4 ("two runs differ"). Both runs
written out and compared field by field: only each account's "Read at" (10:31:36 against
10:31:37), the time each run read Cloudflare, as it should be. The test passed in round 5 only
when both reads fell in one second. Now it sets that one field aside and waits 1.1 s between the
runs, so every run checks it; 4 runs of the plugin's tests after: 35 passed each.

## Round 7: processes, threads, ending (Windows, Linux, the Mac) — clean, 1 of 3

Review: the kit's `Program::run` (a call past 30 s is killed and waited for), `follow` (a
`Stopper` kills the tail; dropping it does too), `close_log` (removes the stream first, so its end
is not told), `stop` (every open tail stopped), `watch` (ends when its channel is gone),
`kit::rpc::serve` (requests answered one after another, so two questions of agents never start
two reads), the gate of 4 (a pass let go when its thread ends). Nothing found.

Tests at 9ff495c:

| Machine | fmt | clippy | workspace | the plugin's tests, 3 runs |
|---|---|---|---|---|
| Windows | | | — | 35, 35, 35 passed |
| Linux | | | 82 suites, 1,067 passed, 0 failed, 372 s | |
| the Mac | 0 | 0 (`-D warnings`) | 82 suites, 1,066 passed, 0 failed, 364 s | 35, 35, 35 passed |

Left running: the real cf (`tests/real.rs`, against the test's made-up API) passed in 10.5 s; node
processes running cf before 0, after 0. The plugin's tests (whose fake tail prints until it is
killed) passed 19 of 19; `fake_cf` processes before 0, after 0.

## Round 8: extreme settings, an empty account (Windows)

Review: `refresh_seconds` out of range or not a number (the kit's `number` falls back and
clamps), `profile` empty (dropped), the setting `cf` missing, of a wrong type, or naming nothing.
New tests: `a_cf_that_is_not_there_or_a_wrong_setting_is_said` (a path to nothing; `42`; no setting
and no cf on PATH, as here and in CI) and `an_empty_account_and_odd_names_are_shown_plainly` (no
zones, no Workers, no storage: no empty groups, 0 counted; names with a line break and Chinese on
one line).

Found, fixed:

- Without a cf to run (not installed, or a setting naming nothing usable), `watch` stopped before
  reading and `rows` refused every view, Accounts too: the status line said why, the Accounts
  view (where the plugin sends the person) was empty. Now one read records why (`read_fresh`
  already did, it was never reached) and Accounts shows it; the other views refuse with it as
  before; the check in `rows` that bypassed it is gone. With the early return put back, the test
  fails (30.9 s).
- Any trouble finding cf was said as "cf is not on PATH: install it", also for a setting of the
  wrong type. Now that is said only without a setting; with one, the kit's words
  ("cf is neither a path nor a list of words: 42").

**Round 8 does not count.**

## Round 9: the docs against the code again, after rounds 1 to 8 (Windows)

Review: the README line by line against the code; every field `model.rs` reads against its uses
in `main.rs` (46 fields); every `title` a details answer gives.

Found, fixed:

- The README said tunnel details show each connection's origin IP; `model.rs` read `origin_ip` and
  nothing showed it (the design does not list it). The field is gone, and the README follows the
  design.
- `proxiable` was read and never used, while the design says DNS details show every field. Now a
  record neither proxied nor proxiable says "DNS only (cannot be proxied)"; test on the MX.
- The README's line on hidden tokens left out the Global API Key (round 2).
- Details titles (8) and their values were not made one line, unlike the rows: a name with a line
  break broke the details' title. Now `field` makes every value one line, and each title is too;
  test: a tunnel and an account named with a line break.

**Round 9 does not count.** (Linux and the Mac ran the workspace at 41a99c5, before these: their
results are written with round 10's.)

## Round 10: each mechanism, again (Windows, Linux, the Mac) — clean, 1 of 3

Review: what each input UnifyTerm sends changes. `series/list`'s `from`/`to` (the chart's 6 h)
and `sources/update` (replacing the token) worked but had no test; the logs view declares no
filters (UnifyTerm draws the volume from the levels sent). New tests, each failing with its
mechanism taken out: the 6 h asks only the hours since (6 or 7 points; ignoring `from`, the test
fails); a replaced token is tried first and a refused one leaves the old in place (without the
try, it fails). Nothing found in the code.

Tests:

| Machine | commit | fmt | clippy | workspace | the plugin's tests, 3 runs |
|---|---|---|---|---|---|
| Linux | 41a99c5 | | | 82 suites, 1,069 passed, 0 failed, 373 s | |
| the Mac | 41a99c5 | 0 | 0 | 82 suites, 1,068 passed, 0 failed, 367 s | 37, 37, 37 |
| Linux | 4295565 | | | 82 suites, 1,069 passed, 0 failed, 376 s | |
| the Mac | 4295565 | 0 | 0 | 82 suites, 1,068 passed, 0 failed, 361 s | 37, 37, 37 |
| Windows | d1770e6 (the two tests added) | | 0 (`-D warnings`) | — | 37, 37, 37 |

## Round 11: error paths in reading cf's answers (Windows)

Review: panics (every index is into a fixed array; `expect` and `unwrap` only in tests), answers
of the wrong shape (an object for a list is one item; a field missing or of another type is empty;
a size below 0 is 0), and what cf prints besides its JSON: its update banner is printed only with
`--help` (`src-*.mjs`), so lists stay JSON.

Found, fixed: `bin/cf` hands a call to a project's own cf found from its working folder
(`dist/delegate-*.mjs`, "Wrangler-2-style local-install delegation"), and the plugin's cf runs in
UnifyTerm's folder: started in a project with an older cf, the plugin would read with that one.
Checked with the real cf 1.1.0 copied out of npx's cache (cf does not hand on from npx's own),
in a made-up project whose `cf` prints `DELEGATED`: plain, `DELEGATED`; with `CF_DELEGATION=1`
(cf's own mark of a call handed on), `1.1.0`. The plugin now sets it; the fake logs it and the
test of each call's environment checks it (without it, the test fails); the real-cf test passes
with the copy outside npx (10.6 s). A working folder of the plugin's own for cf would not rest on
cf's mark, but needs a new argument in the kit, which every plugin uses; not now.
**Round 11 does not count.**

## Round 12: the same input, the same output, again (Windows, Linux, the Mac) — clean, 1 of 3

Review: the changes since round 5 (agents' reads, hidden details, one-line details, `proxiable`,
`CF_DELEGATION`, the read without a cf) against clocks and unordered collections in the output:
none adds one. `the_same_world_is_said_the_same_each_time` passed in every run below.

Tests at a5b2a8b:

| Machine | fmt | clippy | workspace | the plugin's tests, 3 runs |
|---|---|---|---|---|
| Windows | | | — | 37, 37, 37 |
| Windows | | | `ut plugin check` (0.39) 3 runs, the timing line dropped: SHA-256 0be67456d402 ×3, as in round 5 (the manifest has not changed since) | |
| Linux | | | 82 suites, 1,069 passed, 0 failed, 368 s | |
| the Mac | 0 | 0 (`-D warnings`) | 82 suites, 1,068 passed, 0 failed, 359 s | 37, 37, 37 |

Nothing found.

## Round 13: the user's documents against the behavior after rounds 9 to 11

Review: the release notes line by line, then the README and the design, against the code at
5dc6971: keys (6 in the manifest: `d`, `l` ×2, `w`, `T`, `R`, matching the notes), the views
agents read (the 5 built by `tree`, with `agents: "read"`; not Accounts), bounds, needs.

Found, fixed (documents only, d03f57e):

- "DNS only (cannot be proxied)" (round 9) was in no document: the README's DNS details, the
  design's and the release notes' DNS lines now say it.
- The release notes left out that cf 1.1.0 skips the proxy for all but the live tail (round 4's
  finding, in the README's "Behind a proxy"); "Things to know" now says it, in the README's words.

**Round 13 does not count.**

## Round 14: what others send reaching cf's arguments (Windows)

Review: every value put in a cf command line: the account goes in the environment; a zone's id
(from Cloudflare) in `dns records list`; a Worker's name (from the item UnifyTerm sends) in
`observability tail`; `auth login` takes none.

Found, fixed:

- `open_log` ran `cf observability tail --worker <name>` for any item sent: a Worker never read,
  or one of an account hidden (round 6 kept their rows and details out; their logs were not).
  Now it opens only a Worker read, of an account shown (`is_shown`, the check `row` uses, made
  one function for both).
- A value starting with `--` after its option is read by cf as an option: checked with the real
  cf 1.1.0, `dns records list --zone --json` says `--zone requires a non-empty value.`, and
  `--zone=abc123` binds it (`Invalid zone identifier: "abc123"`). Zones and Workers are now passed
  as `--zone=<id>` and `--worker=<name>`; the fake reads the `=` form as yargs does.

Tests: in the logs test, the tail is run as `["observability", "tail", "--worker=api"]`; a Worker
never read (`nobody`), one named `--help`, and `api` after its account is hidden are refused
("It is no longer there"), with no cf run for them. Mutations, each failing the test: the check
for the read Worker taken out; the shown check taken out; the old `--worker <name>`. Plugin's
tests 16 + 21 passed; clippy `-D warnings` 0; the real-cf test (cf 1.1.0 outside npx) passed in
10.5 s, its zone's 3 records read with `--zone=`. The design says the form.
**Round 14 does not count.** (Linux and the Mac ran the workspace at 44d9e42, before these:
Linux 82 suites, 1,069 passed, 0 failed, 361 s; the Mac fmt 0, clippy 0, 82 suites, 1,068 passed,
0 failed, 365 s, the plugin's tests 37 ×3.)

## Round 15: state shared between threads, and what happens in between (Windows)

Review: the plugin's shared state (`read`, `reading`, the 4-place gate, `hidden`, `token`,
`wake`, `shown_worker`, `streams`). A wake while reading is kept in the channel, so an account
shown or a token removed during a read is read again right after (`watch`: `recv_timeout`, then
the queue emptied). The gate's pass is given back on drop, panics included. A stream is put in
`streams` before its thread starts, so an at-once end finds it.

Found, fixed: lines gathered when UnifyTerm closes a log were still sent (`tell_lines` flushes on
the tail's end, which the close itself brings): `log/lines` for a stream already closed. The host
keeps lines of streams it does not know (at most 16 messages, `plan-plugins.md`, for lines that
come before `log/open`'s answer), so those took its places. Now lines are told only while the
stream is open. Test `a_log_closed_says_nothing_more`: the fake's `tail_flood` Worker is never
quiet (100 lines every 5 ms), so its lines come 1,000 at a time and only the end could tell fewer;
after the close, 800 ms more: every chunk 1,000. Passed 5 of 5; with the check taken out it
failed 5 of 5 (`[1000, 1000, 103]`, one `203`). The plugin's tests: 16 + 22, 3 runs, 38 passed
each; clippy `-D warnings` 0.

Test fault, not counted: the first runs of the new test used the fake of 11:14, because
`cargo test --test plugin` does not build the examples (the fake had failed clippy and was not
built since). Building the examples first fixed it; mutation runs since build them.
**Round 15 does not count.**

## Round 16: the numbers' path, GraphQL (Windows)

Review: `graphql.rs`: no data with errors (the first said, tokens cut); data with errors (a zone
without data gets the error, the others their numbers); not JSON; at most 32 MiB read; the proxy
skipped only for a loopback address; a Worker's CPU median as the most of its groups.

Found, fixed: a zone's groups are cut at 10,000 (GraphQL's limit, for each zone), and the design
said such a zone "is counted short", but nothing said so to the person: its numbers looked whole,
against the rule that a cut says so. Also the constant's comment said "of 10 zones fit", while
the limit is a zone's. Now a zone given 10,000 groups has `short`, and its details say
"Counted short: Cloudflare gave its most, 10000 groups of hour, cache and status" (and in
Chinese). The pretend GraphQL gives a zone named "full" as many groups as the query's limit.
Test `a_zone_given_graphql_s_most_groups_says_it_is_counted_short`: the lab zone, 10,000
requests, says it; the shop's does not. With `>` for `>=`, it fails. The plugin's tests 16 + 23
passed; clippy `-D warnings` 0. README, design and release notes say it.
**Round 16 does not count.** (Linux and the Mac ran the workspace at 233b638, before this:
Linux 82 suites, 1,070 passed, 0 failed, 381 s; the Mac clippy 0, 82 suites, 1,069 passed,
0 failed, 360 s, the plugin's tests 38 ×3.)

## Round 17: the words, in both languages (Windows)

Review: `words.rs`'s 132 entries: placeholders the same in both (0 differ); the 7 the same in
both (compared case and all) are names (Cloudflare, DNS, Workers, Pages, TTL, Workers Logs, `5xx`); the filter lists
are arrays of a fixed length, so both languages have each; every word is used (0 unused). Then
every sentence of the plugin's own outside `words.rs`: `main.rs`'s `bail!`s answer requests
UnifyTerm should not send (no view, no method), not the person.

Found, fixed: `graphql.rs` had 6 sentences of its own in English, shown to the person in either
language ("没有数字：no traffic data for this zone"): not JSON, no data, no traffic of a zone, no
Workers data, an error without words, the proxy. `Analytics` now keeps the plugin's `Words` and
says them in its language. Test: in `words_in_chinese`, with the token added, the blog zone (to
which the pretend GraphQL gives nothing) says "没有数字：这个域名没有流量数据"; with the English
sentence put back, it fails. The plugin's tests 16 + 23 passed; clippy `-D warnings` 0.
Left as is: the kit's own sentences (a `cf` setting of the wrong kind, for one) are English in
every plugin; the kit has no words of its own.
**Round 17 does not count.** (Linux and the Mac ran the workspace at 3140cbe, before this:
Linux 82 suites, 1,071 passed, 0 failed, 374 s; the Mac fmt 0, clippy 0, 82 suites, 1,070
passed, 0 failed, 360 s, the plugin's tests 39 ×3.)

## Round 18: the settings, and the design's views against the manifest (Windows)

Review: each setting in the README (`profile`, `refresh_seconds`, `cf`, `locale`) is read
(`locale` by the kit's `Hello`, over UnifyTerm's); each view's columns and keys in the design
against the manifest.

Found, fixed:

- The profile was passed as two words, `--profile <name>`: round 14's rule (a value bound to its
  option) was kept for zones and Workers but not here. The real cf 1.1.0: `auth whoami --profile
  --json` says `Not enough arguments following: profile`; `--profile=made-up-profile` binds it.
  Now `--profile=<name>`, in every call and in `l`'s tab. The test of the profile checks the bound
  form; with the two words put back, it fails.
- The design's Accounts columns were "account, id, profile, signed in as"; the manifest has
  account, shown, id, zones, signed in as (no profile column). The design follows the manifest.

The plugin's tests 16 + 23 passed; clippy `-D warnings` 0.
**Round 18 does not count.** The other pairs of an option and a value given to cf, listed after
it (`rg '"--[a-z-]+",'`), are 4, each with the plugin's own value: `--per-page`/`--page` (numbers),
`--tun-types cfd_tunnel`, `--is-deleted false`.

## Round 19: cf's answers read, and the paging (Windows)

Review: `Cf::list`'s loop: it ends on an empty page, on the pages or count cf says, or, when it
says neither, on a page not full; it stops at `most`, cut, so an API that always says "more" is
read at most `most / per_page` pages. Then every string literal outside the tests, of the four
files, one per line (`"…"` holding two words), since round 17's search took only lines where the
string and its macro met.

Found, fixed: two of cli.rs's own sentences were English in either language: "cf zones list:
the answer is not JSON" (the call's string was on the line after `format!`, which round 17's
search missed) and "the cf CLI failed". Round 17's record said every sentence was checked; it was
not. Same cause as round 17's: `Cf` had no `Words`. Now `Cf` keeps the plugin's words, and
`trouble_of` takes them. The fake's `not_json` answers a call with words that are not JSON; in
`words_in_chinese` the shop's Workers say "…cf workers list：回答不是 JSON"; with the English put
back, it fails. Left: "cf is not on PATH" (`program`) is never shown: without a setting, greeted
says `no_cli`; `main.rs`'s 6 `bail!`s answer requests UnifyTerm should not send.
The plugin's tests 16 + 23 passed; clippy `-D warnings` 0.
**Round 19 does not count.** (Linux and the Mac ran the workspace at 603a868, before this:
Linux 82 suites, 1,071 passed, 0 failed, 377 s; the Mac fmt 0, clippy 0, 82 suites, 1,070
passed, 0 failed, 363 s, the plugin's tests 39 ×3.)

## Round 20: what is kept, and what changes it (Windows)

Review: `hidden.json` and `token.json`: read by the kit's `state::load` (an unreadable file set
aside, the plugin starting without it), written whole by `state::save` (beside, then put in
place); the memory changed only after the file is written; each change wakes a read.

Found, fixed: removing the token did not wake a read, while adding, replacing and hiding do. A
read under way when the token was removed had taken it (after the zones), and put the numbers
back when it ended, for up to `refresh_seconds` (300 by default). Round 15's record says "a token
removed during a read is read again right after": that was not so. Now removing wakes a read.
Test `a_token_removed_while_a_read_runs_brings_no_numbers_back`: the fake slowed to 300 ms a call,
a read asked for, the token removed once that read lists DNS records (after it took the token),
then every read let end (no call for 1 s): the shop's requests are empty. Without the wake it
failed 3 of 3 ("numbers back after the token was removed"); with it, passed 5 of 5.
Test fault on the way: the first form of the test slept while waiting, and the test client
answers the plugin's asking for a secret only while it reads its notices, so the read never had
the token and the test passed without the fix. The waits now read the notices.

Added, no fault: `unreadable_kept_files_are_set_aside_and_an_unwritable_one_changes_nothing`:
both files `{not JSON`: the 3 zones of both accounts shown, no token, each file set aside as
`<file>.unreadable-…`; with a folder where `hidden.json` goes, `w` is refused and the account
stays shown (with the memory changed before the file, it fails).
The plugin's tests 16 + 25, 3 runs, 41 passed each; clippy `-D warnings` 0.
**Round 20 does not count.**

## Round 21: the actions' answers (Windows, Linux, the Mac) — clean, 1 of 3

Review: `act`: `d` only on a zone, `l` only on a Worker (and `log/open` only of one read and
shown, round 14), `w` only on an account read, the last one shown kept; `login` gives the tab
and wakes a read; `T`'s address only from ids of letters, digits, `-`, `_`, `.` (`plain_id`) and
names encoded; an action UnifyTerm should not send is refused. A run for agents refuses every
action, `log/*` and token change before any is looked at (`answer`). Nothing found.

Tests at a929f73:

| Machine | fmt | clippy | workspace | the plugin's tests, 3 runs | more |
|---|---|---|---|---|---|
| Windows | | 0 | — | 41, 41, 41 | `ut plugin check` ×3: 0be67456d402 (as rounds 5 and 12); the real cf 1.1.0 (outside npx): passed, 10.65 s; cf's node processes and fake_cf left: 0 and 0 |
| Linux | | | 82 suites, 1,073 passed, 0 failed, 381 s | | |
| the Mac | 0 | 0 (`-D warnings`) | 82 suites, 1,072 passed, 0 failed, 367 s | 41, 41, 41 | |

## Round 22: each value against the protocol's kinds (Windows, Linux, the Mac) — clean, 2 of 3

Review: the cells are free JSON in the protocol (`Row.cells`), read by their column's kind; a
row's tone is `faint` or one of 6 colors (`RowTone`); a number's kind is a column's. New test
`every_cell_and_number_is_of_its_column_s_kind`: with the token, every row of the 6 table views
and every number over them, against its column's kind (text: words; number: finite; share: 0 to
1; bytes: 0 or more; time: milliseconds of this century; tag: words, or `text` with one of the 6
colors), each cell of a column the view has, each tone of the 7; over 100 values checked. It
passed; with a zone's cached count sent for its share, it fails ("cached is no share: 700.0").
Nothing found in the code.

| Machine | commit | fmt | clippy | workspace | the plugin's tests, 3 runs |
|---|---|---|---|---|---|
| Linux | d5f3d9a | | | 82 suites, 1,073 passed, 0 failed, 378 s | |
| the Mac | d5f3d9a | | 0 | 82 suites, 1,072 passed, 0 failed, 360 s | 41, 41, 41 |
| Windows | 1fadd0b (the test added) | 0 | 0 (`-D warnings`) | — | 42, 42, 42 |
| Linux | 1fadd0b | | | 82 suites, 1,074 passed, 0 failed, 373 s | |
| the Mac | 1fadd0b | 0 | 0 | 82 suites, 1,073 passed, 0 failed, 366 s | 42, 42, 42 |

## Round 23: the bounds and limits the documents state, against the code

Review: the README's, the release notes' and the design's numbers against the constants:
`refresh_seconds` 300 (60 to 3,600); 50 accounts, 200 zones, 2,000 records a zone, 500 Workers,
50 projects, 500 of each storage kind, 200 tunnels; 30 s a call (`CALL_WITHIN`); 4 reads at once
(`READS_AT_ONCE`); 10,000 groups a zone.

Found, fixed (documents only, 4582793): the README and the release notes said "at most 4 cf
processes run at once, each ended after 30 seconds", and the design "at most 4 run at once"; a
followed log (`l`, `Cf::follow`) is a cf outside the 4-place gate, running until its view is
closed. All three now say so. The release notes' bounds also left out the 50 accounts.
**Round 23 does not count.** The count is 0.

## Round 24: the design, whole, against the code

Review: `design-cloudflare.md` section by section (rounds 9 and 13 took the README and the release
notes whole, the design in parts): the commands table, the status line (zones not active, tunnels
in trouble, Workers and projects failing: as `status_line`), agents, the views' columns, colors
and filters.

Found, fixed (documents only):

- Colors the code does not give: the design's zones "moved or deactivated grey" and tunnels
  "inactive grey" (and the README's "moved grey", "inactive grey"): the status is plain and the
  row faint; DNS "proxied (orange …)": the protocol has no orange, the tag is yellow; Pages "deployed,
  failed red, building yellow, canceled, skipped": success green, failure red, active or idle
  yellow, others plain.
- The tunnels' columns left out the data centres (`places`).
- Safety (§6) left out the Global API Key the filter cuts (round 2; the README has said it since
  round 9).

**Round 24 does not count.** Its tests, at 4a53411 (the code as at 1fadd0b): Linux 82 suites,
1,074 passed, 0 failed, 371 s; the Mac fmt 0, clippy 0, 82 suites, 1,073 passed, 0 failed,
358 s, the plugin's tests 42 ×3.

## Round 25: the README, whole, again (Windows, Linux, the Mac) — clean, 1 of 3

Review: the README line by line after rounds 9 to 24 changed it: needs, settings (each read,
round 18), each view's line against the manifest and the rows, the numbers over each view against
`stats` (zones, not active, requests, cached, 5xx; records, proxied, mail; Workers, projects,
failing, requests, errors; D1, KV, R2, D1's size; in trouble, healthy, never run), safety, the
proxy. Nothing found. The code is as at 1fadd0b (`git diff 1fadd0b..HEAD` of `src`, `tests`,
`examples`: 0 lines).

| Machine | commit | fmt | clippy | workspace | the plugin's tests, 3 runs |
|---|---|---|---|---|---|
| Windows | 0a70aae | | | — | 42, 42, 42 |
| Linux | 7e43f80 | | | 82 suites, 1,074 passed, 0 failed, 374 s | |
| the Mac | 7e43f80 | 0 | 0 (`-D warnings`) | 82 suites, 1,073 passed, 0 failed, 358 s | 42, 42, 42 |

## Round 26: the release notes, whole, again

Review: the release notes line by line, and the root README's row: nothing found.

Tests at 19161dc: Linux 82 suites, 1,074 passed, 0 failed, 381 s; the Mac fmt 0, clippy 0,
82 suites, 1,073 passed, 0 failed, 359 s, the plugin's tests 42 ×3; Windows `ut plugin check` ×3
0be67456d402, the real cf passed (11.6 s), fake_cf left 0; the plugin's tests 42, 42, and
**41 passed, 1 failed**. The failing test's name was not kept (the runs printed sums only).
It was run beside the Linux run in WSL, which the record of earlier work warns of; but that the
load failed it is inference: 62 runs since passed (4 and 20 of the closed log's test and 10
whole beside that Linux run; 8 and then 12 whole beside a WSL workspace run made as load,
`load-linux.log`; 10 whole after the change below). Not knowing it was not the code, **round 26
does not count**; the count is 0.

What could fail under load, from the tests' times (every other wait is up to 30 s for an outcome,
or a check that something did not happen):

- `a_log_closed_says_nothing_more` held every chunk to 1,000 lines; a stall of 100 ms anywhere in
  the flood tells a short one in between. Now the last chunk is held to 1,000: the fault it
  catches is a short chunk at the end (with the check taken out, it fails 5 of 5).
- `a_token_removed_while_a_read_runs_brings_no_numbers_back` took "no call for 1 s" for every
  read done; a late first call of the next read under load could end that early. Now it waits for
  a read begun after the removal (an `auth whoami` after it), then for the numbers empty; with
  the wake taken out, no read begins and it fails ("no read after the token was removed").

From now on the plugin's tests run through `cf-loop.ps1` (scratchpad), which keeps each failing
run's output and prints the failing tests' names.

## Round 27: the Workers & Pages view, read as code (Windows, Linux, the Mac) — clean, 1 of 3

Review: `worker_rows`, `worker_row`, `project_row`, `deployment_state` and their helpers, one
rule at a time against the other places that use it.

- Failing is one rule in four places: a Worker with errors over 0 (`worker_failing`), a project
  whose latest deployment's status is `failure`; the row (red tone, red "failing"), the filter's
  count, the status line and the numbers above the view all call the same two.
- The error rate is left out at 0 requests (`error_share`), so no division by 0; a Worker missing
  from a read GraphQL answer shows 0 requests and 0 errors, one never read shows nothing.
- CPU time: under 1,000 µs in µs, else ms with one decimal; GraphQL's quantile is in µs.
- A group with no rows under the filter still shows when its state says something (cut, or no
  numbers), so a cut list is said under "Failing" too.
- Deployment states as the design says since round 24: success green, failure red, active or
  idle yellow, others plain.

Nothing found. Tests at fb04307 (Windows, alone; then Linux; the Mac beside, another machine):

| Machine | fmt | clippy | workspace | the plugin's tests |
|---|---|---|---|---|
| Windows | 0 | 0 | — | 42, 42, 42 (`cf-loop.ps1`, 0 failed); `ut plugin check` ×3 0be67456d402 |
| Linux | | | 82 suites, 1,074 passed, 0 failed, 371 s | |
| the Mac | 0 | 0 (`-D warnings`) | 82 suites, 1,073 passed, 0 failed, 362 s | 42, 42, 42 |

## Round 28: Storage and Tunnels, read as code

Review: `store_rows`, `store_row`, `store_place`, `tunnel_rows`, `tunnel_row`, `tunnel_status`,
`tunnel_notices`, and each rule against its other uses (in trouble: `Tunnel::trouble` in the row,
filter, status line, numbers and notices; healthy and inactive likewise).

Found: `store_place` left out the jurisdiction `default` only beside a location. D1 databases and
KV namespaces have no location, so one of them in the default jurisdiction showed "default" in
the location column, where an R2 bucket in it showed nothing. No test had a jurisdiction.
One place: `default` is compared nowhere else; a missed edge, not the design. Fixed in
`store_place` alone (the details still say the jurisdiction). New unit test
`a_store_s_place_leaves_out_the_default_jurisdiction_with_or_without_a_location`, six cases; with
the old rule put back it fails (`left: "default"`, `right: ""`).

**Round 28 does not count.** The count is 0.

## Round 29: Zones and DNS, read as code

Review: `zone_rows`, `zone_row`, `zone_status`, `record_rows`, `record_row`, `Zone::active`,
`Record::mail`, `ttl_text`, each rule against its other uses.

Found: `Record::mail` took a TXT for DKIM or DMARC by its content starting `v=DKIM1` or
`v=DMARC1`. The DKIM version tag is optional (RFC 6376, 3.6.1), and keys without it are in use
(`k=rsa; p=…`); a DKIM key kept by the mail service is a CNAME under `_domainkey`, and so can be
DMARC under `_dmarc`. These were left out of the Mail filter and its count, against the design's
and the README's "DKIM". The root: the content does not say a DKIM record is one; its name does
(`<selector>._domainkey.<domain>`, RFC 6376, 3.6.2.1; `_dmarc.<domain>`, RFC 7489, 6.1). SPF alone
is told by its content (`v=spf1` is required, RFC 7208, 4.5). One place: `mail()` is the only rule,
used by the filter, its count and the numbers above the view. Now: MX; a TXT starting `v=spf1`
(any case); a TXT or CNAME at `_dmarc.` or under `_domainkey.`. The design, README and release
notes say so.

Records that were Mail and still are: MX; SPF; DMARC with `v=DMARC1` at `_dmarc.` (where
Cloudflare keeps it). A TXT `v=DMARC1` at another name is no longer Mail; no DMARC is read there.
The test world's records keep their filters (the only mail record there is an SPF one).

`mail_records_are_mx_and_spf_dmarc_dkim` now holds 15 cases (DKIM with and without the tag, a
DKIM CNAME in mixed case, DMARC TXT and CNAME, a `_domainkey` without a selector, an A under
`_domainkey`). Three mutations each fail it: no DKIM by name, no DMARC by name, no CNAME.

Also read, no finding: a zone's records column only when its records were read without error;
a paused zone is "paused" before its status; DNS groups under a filter show only when they hold
rows or say something; TTL 1 is "auto"; the record type is Cloudflare's own word, not one written
by others.

**Round 29 does not count.** The count is 0.

Round 28's tests, at c0c16df (before both fixes): Windows 42 ×3 (`cf-loop.ps1`), `ut plugin check`
×3 0be67456d402; Linux 82 suites, 1,074 passed, 0 failed, 376 s. The Mac run of DONE-MAC28 was
overtaken by the fixes and is not counted.

## Round 30: Accounts, read as code

Review: `shown_accounts`, `account_rows`, `account_details`, `show_or_hide`, `under_accounts`,
and every `fill` that takes outside text.

Found:

1. `show_or_hide` put the account's name in its notes ("… is hidden", "… is shown", "… is the
   only account shown") as cf gave it. A name is written by people; every other note and title
   takes its outside text through `one_line` (tunnel notices, details titles; the `why` of
   `unread` and `no_numbers` comes from `said`, which does). One place: the other `fill`
   arguments are numbers, ids, or `said`'s.
2. The list of accounts and the name each is shown by were built four times: `shown_accounts`
   (the views' order and names), `account_rows`, `account_details` and `show_or_hide`. They had
   drifted. The Accounts view sorted an account known only from its zones by "" (first), the
   other views by its id. `show_or_hide` named a listed account without a name as "" (" is
   hidden"). The root is the four copies. Now one function, `all_accounts`, gives every account
   read with the name it is shown by (its id when it has none), in one order. All four use it;
   `shown_accounts` takes it less the hidden.

Behaviour kept: accounts with names keep their order and names; the last shown account still
cannot be hidden; every account hidden still shows them all.

Tests:

- `a_hidden_account_is_left_out_everywhere_and_the_last_one_stays`: Lab's name is now
  "Made-up\nLab". The note must be "Made-up Lab is hidden". With `one_line` taken out it fails
  (`Made-up\nLab is hidden`).
- New `accounts_come_in_one_order_in_every_view_a_nameless_one_by_its_id`: an account listed
  without a name (a0) and one known only from a zone (zz9).
  - Zones' account rows must be Lab, Shop, zz9; Accounts' rows a0, Lab, Shop, zz9.
  - a0's cell, details title and note must say "a0".
  - With the old sort it fails (`["zz9", "a2", "a1"]`); without the name-or-id rule it fails
    (`left: ""`).

Windows, the plugin's tests: 44, 44, 44.

**Round 30 does not count.** The count is 0.

## Round 31: Token and Logs, read as code

Review: `sources_asked` (add, update, remove), `tried`, `entries`, how a read sets
`token_error`, `open_log`.

Found: a replaced token kept saying why the one before failed. Each read sets `token_error` anew,
but add and update left the last read's until the next read ended (seconds; with the real cf,
about 10). Meanwhile, the Token entry said "wrong" with the old token's words, though the new one
had just been tried and worked; the status line was "wrong" too. Add and update also did not
tell UnifyTerm that the views changed (remove did). The root is the same as round 20's: the three
ways the token changes each did their own part. Now one function, `token_now`, does all of it:

1. Keep the token.
2. Drop the error of the one before (and, removed, its numbers).
3. Tell UnifyTerm.
4. Read again.

Add, update and remove all call it.

Behaviour kept: removal as before (`a_token_removed_while_a_read_runs_brings_no_numbers_back`
passes); a refused token changes nothing (`tried` comes first, as before).

New test `a_token_replaced_no_longer_says_why_the_one_before_failed`:

1. Keep a token Cloudflare refuses.
2. Wait for the entry to say "Authentication error".
3. Make reads slow.
4. Replace it with a working one.
5. The entry at once must not say it.

With the error dropped only on removal, as before, it fails 3 of 3.

Also read, no finding: a token's name is put on one line; one token at most; an update without a
secret changes nothing; the entry's count is the zones with numbers; `open_log` takes only a
Worker read in a shown account (round 14).

**Round 31 does not count.** The count is 0.

## Round 32: the read, read as code

Review: `read_all`, `read_fresh`, `Part::of`, `rows`, and the repo's other plugins on the same
case (github `signed_out_says_how_to_sign_in_and_keeps_what_was_read`,
`when_every_read_fails_the_runs_read_before_still_act_and_stay`; gsc
`a_failed_read_keeps_what_was_read_before`).

Found: when `cf auth whoami` failed (signed out, cf failing, no network, a timeout), `read_fresh`
returned a read with nothing in it but the trouble, and every view but Accounts refused its rows
with cf's words. One failed read emptied the window until the next (up to `refresh_seconds`, 300 s
by default). The design kept what was read before only when one list failed. In practice the
first call to fail when the network goes is `whoami`, so the promise failed in its most common
case, against the repo's other plugins. Now:

- `read_fresh` keeps the read before on such trouble; `at` is this read's time, so a run for
  agents still does not ask cf again on every call while cf fails.
- `rows`: with rows kept, the view gives them under a red first row (`!`) with cf's words, for
  people and agents. With nothing read yet, it refuses with cf's words, as before. The `!` row's
  details say what to do (signed out: how to sign in).

Not changed: Accounts still shows only the trouble row; the cf not found case (fixed for the run,
nothing ever read). Design, README and release notes say so.

New test `signed_out_later_keeps_what_was_read_and_says_why`:

1. Read, then sign out and read again.
2. Accounts must say how to sign in.
3. Zones and Tunnels must keep their rows under a red `!` row saying it.
4. The `!` row's details must name `cf auth login`.
5. A run for agents, started signed out with nothing read, must be refused with "signed out".

Two mutations fail it: the read before dropped (`refused rows/list`), and the row not red
(`left: Some("faint")`).

**Round 32 does not count.** The count is 0.

## Round 33: cf's runner and GraphQL, read as code

Review: `cli.rs` whole (environment, paging, errors, finding cf, cutting tokens) and
`graphql.rs` (the client, the proxy, the queries).

`cli.rs`, no finding:

- Paging stops by `total_pages`, else `total_count`, else at a short page. A list that ignores
  `--page` still ends at its bound. Exactly the bound with no page after is not "cut".
- cf's errors: signed out by its words; Cloudflare's `[code]` kept; tokens cut before shortening;
  the proxy given only as http(s).

Found in `graphql.rs`: a proxy that cannot be used (`ureq::Proxy::new` refuses it) was named in
the error with its user and password, as given (`http://user:secret@host`). That error is the
reason the numbers are missing, shown in the window and given to agents.

The same line is in the kit (`kit/src/http.rs`, used by ics and rss), gsc, discovery, logwin and
checks. Telegram alone took the user out, with a function of its own. The root: no shared way to
show an address without its user. Now `ut_plugin_kit::address::without_user` (telegram's rule:
all up to the last `@` goes, so a password with an unescaped `/` or `@` goes too). All seven places
use it; telegram's own copy is gone. The other plugins take the change in their next releases.

Tests:

- kit `an_address_is_shown_without_its_user_and_password`, 7 cases.
- cloudflare `an_http_proxy_is_given_to_cf_and_a_socks_one_is_not` now also starts with an
  `ftp://made-up-user:made-up-secret@…` proxy. Adding a token must be refused naming
  `the proxy ftp://proxy.example:21`, without the secret.
- With the cloudflare line put back it fails:
  `the proxy ftp://made-up-user:made-up-secret@proxy.example:21: invalid proxy url`.

Round 32's tests, at bfb5978: Windows 46 ×3 (`cf-loop.ps1`), `ut plugin check` ×3 0be67456d402,
the real cf passed (10.6 s), fake_cf left 0. Round 31's, at 2560cbc: Linux 82 suites, 1,076
passed, 0 failed, 360 s; the Mac 82 suites, 1,075 passed, 0 failed, 366 s, the plugin's tests
44 ×3.

**Round 33 does not count.** The count is 0. Its tests, at bfb5978: Linux 82 suites, 1,078
passed, 0 failed, 374 s; the Mac 82 suites, 1,077 passed, 0 failed, 365 s, the plugin's tests
46 ×3.

## Round 34: the details and the chart, read as code (Windows, Linux, the Mac) — clean, 1 of 3

Review: `zone_details`, `record_details`, `group_details`, `worker_details`, `project_details`,
`store_details`, `tunnel_details`, `series`.

- Every field goes through `field` (one line); every title through `one_line`; the deployments'
  outside text through `one_line`.
- The numbers' absence says the same as the rows:
  - no token: the hint;
  - the token's error;
  - GraphQL's words for a zone;
  - "no invocations" for a Worker missing from a read answer.
- A paused zone is "paused" in its details as in its row. A tunnel's "up since" is given only
  when healthy, "down since" only when not.
- The jurisdiction `default` is said in the details (round 28 left it out of the column only).
- A zone's chart is its 24 hours from the same read as its row. A zone just hidden keeps its
  numbers until the read hiding starts, but its rows can no longer be chosen.

Nothing found. Tests at c370e3d (the kit's `without_user` in seven places):

| Machine | fmt | clippy | workspace | the plugin's tests |
|---|---|---|---|---|
| Windows | 0 | 0 (workspace) | the packages changed: kit 38, checks 35, discovery 53, logwin 11, gsc 27, telegram 24, 0 failed | 46, 46, 46; `ut plugin check` ×3 0be67456d402; the real cf passed (11.6 s), fake_cf left 0 |
| Linux | | | 82 suites, 1,079 passed, 0 failed, 367 s | |
| the Mac | 0 | 0 (workspace, `-D warnings`) | 82 suites, 1,078 passed, 0 failed, 456 s | 46, 46, 46 |

## Round 35: a Worker's log, read as code

Review: `open_log`, `tell_lines`, `close_log`, `event_line`, the plugin's stop, against the
protocol's `log/lines` (UnifyTerm's `plan-plugins.md`, 184: `text` is plain text; of its ANSI
codes, UnifyTerm shows the 8 colours and bold in its theme and drops every other sequence).

Found: a log line's text was made three ways, and none was as the protocol has it.

- An event (JSON): through `one_line`, which makes the escape `�`. A Worker's coloured
  `console.log` showed `�[31m…` instead of its colour.
- A line that is not JSON, and cf's own notices: not through `one_line` at all. A Unicode line
  break (`U+2028`) or a bidirectional override in them was given as it was.
- The `source` (the Worker's name in the event): as given.

My first reading ("an escape reaches the terminal") was wrong: UnifyTerm drops it. The colours
breaking was the fault, with the line breaks.

Now one function, `log_text`, for all three: the escape kept (for UnifyTerm's colours), all else
as `one_line` (breaks a space, overrides `�`), tokens cut, at most `LINE_MOST`. The `source`, a
column and not log text, goes through `one_line`.

The other plugins with logs (aws, docker: each line as read, ANSI left to UnifyTerm; logwin: line
breaks replaced) do not make colours `�`. Nothing to change there. Whether UnifyTerm shows a
`U+2028` inside a line as a break was not checked; it is inference that one line read by a
reader is shown as one.

Test `an_event_says_its_time_level_message_and_request`, 3 more cases:

- a raw line with an escape, `U+2028` and `U+202E`;
- an event with colours and a `\n`;
- a `source` with `\n` and an escape.

Three mutations fail it: `one_line` over all (`�[2J…`), the raw line as given, the source as
given.

**Round 35 does not count.** The count is 0. Its tests, at 3d29e09 (before the fix): Windows
46 ×3, `ut plugin check` ×3 0be67456d402; Linux 82 suites, 1,079 passed, 0 failed, 364 s; the Mac
fmt 0, clippy 0, 82 suites, 1,078 passed, 0 failed, 346 s, 46 ×3.

## Round 36: cf's answers, read as code against Cloudflare's API

Review: `model.rs`, each reader against the fields of the API that cf calls.

- Workers: the Workers API's `references.domains`, `subdomain.enabled`,
  `observability.enabled` and `.logs.enabled`, `updated_on`, `deployed_on`.
- Pages: `latest_stage.name` and `.status`, `canonical_deployment`, `deployment_trigger.metadata`.
- D1: `uuid`, `file_size`, `num_tables`, `created_at`. KV: `id`, `title`. R2: `name`,
  `creation_date`, `location`, `storage_class`.
- Tunnels: `conns_active_at`, `conns_inactive_at`, `config_src`, the connections' `colo_name`.
  Deleted tunnels and tunnels other than cloudflared's are left out: `cf tunnels list` gives all
  types and deleted ones too unless asked, and the plugin asks `--tun-types cfd_tunnel
  --is-deleted false` (the real cf test checks both in the request).
- Zones: a paused zone is not active; development mode on while its seconds left are over 0.
- An item without its id or name is not one.

Nothing found. **Round 36 is clean, 1 of 3.** Tests at aebae48 (the code as at 2e07108):

| Machine | fmt | clippy | workspace | the plugin's tests |
|---|---|---|---|---|
| Windows | 0 | 0 | — | 46, 46, 46; `ut plugin check` ×3 0be67456d402; the real cf passed (12.3 s), fake_cf left 0 |
| Linux | | | 82 suites, 1,079 passed, 0 failed, 369 s | |
| the Mac | 0 | 0 (workspace) | 82 suites, 1,078 passed, 0 failed, 349 s | 46, 46, 46 |

## Round 37: the words — clean, 2 of 3

Review: `words.rs` against its uses.

- 140 words declared, every one used in the code (0 unused).
- Zone, tunnel and deployment states go through their tables. A state Cloudflare adds later is
  said as Cloudflare says it.
- Shown as Cloudflare gives them, in both languages, as data and not the plugin's sentences
  (like a plan's name): a zone's setup (`full`, `partial`), where a tunnel's configuration is kept
  (`cloudflare`, `local`), a deployment's stage (`build`). Round 17 took the sentences.

Nothing found. Tests at 3f0f97c (the code as at 2e07108):

| Machine | fmt | clippy | workspace | the plugin's tests |
|---|---|---|---|---|
| Windows | | | — | 46, 46, 46; `ut plugin check` ×3 0be67456d402; the real cf passed (10.6 s), fake_cf left 0 |
| Linux | | | 82 suites, 1,079 passed, 0 failed, 357 s | |
| the Mac | 0 | 0 (workspace) | 82 suites, 1,078 passed, 0 failed, 344 s | 46, 46, 46 |

## Round 38: the reading loop, read as code — clean, 3 of 3

Review: `watch`, `wake`, `start`, `stop`, `read_if_old`, `told`.

- A wake while a read runs is kept: the loop reads again right after it. Wakes that came during
  one wait are one read.
- Signed out, cf is asked again every 10 s; otherwise every `refresh_seconds`. With cf not to be
  found, one read says so and no more are made (each would say the same).
- Stopping drops the wake: the loop ends after the read under way; every followed log is ended.
- A run for agents has no loop; it reads when what it has is older than `refresh_seconds`, so
  agents asking while cf fails do not start a cf each time (round 32 kept that).
- `told` sends nothing in a run for agents.

Nothing found. Tests at 731016f (the code as at 2e07108):

| Machine | fmt | clippy | workspace | the plugin's tests |
|---|---|---|---|---|
| Windows | | 0 (workspace) | — | 46, 46, 46; `ut plugin check` ×3 0be67456d402; the real cf passed (11.1 s), fake_cf left 0 |
| Linux | | | 82 suites, 1,079 passed, 0 failed, 374 s | |
| the Mac | 0 | 0 (workspace) | 82 suites, 1,078 passed, 0 failed, 353 s | 46, 46, 46 |

## Accepted

Rounds 36, 37 and 38 are clean in a row: **cloudflare 0.1.0 is accepted** at 2e07108 (the code;
731016f with this record).

- `cargo xtask check --tag cloudflare-v0.1.0` passed.
- The privacy scan against `origin/main` found only "browse schemas" in the root README's db row,
  a word already on main.

Changed beside cloudflare, to go out in those plugins' next releases (round 33): the kit's
`address::without_user`, used by the kit's HTTP client (ics, rss), gsc, discovery, logwin,
checks and telegram.

Not checked: a real Cloudflare account. Everything above is against a made-up Cloudflare (the
fake cf, and the real cf 1.1.0 against a made-up API).

## A real account (2026-12-20)

The person signed in to Cloudflare in a browser. cf (now **1.2.0**, from npm) was signed in with a
config folder of its own (`XDG_CONFIG_HOME` in a temporary folder, `--no-use-keyring`: no other
sign-in on the machine touched) and read scopes only (22: account, user, zones, DNS, Workers,
their tail and observability, Pages, D1, KV, R2, tunnels, account analytics; no write scope).
The new ignored test `tests/account.rs` reads every view until nothing waits and fails on any
"not read" row; it prints counts only.

First run: two lists not read, both from cf 1.2 changing what the plugin was built against:

| | cf 1.2.0 said | Cause | Fixed |
|---|---|---|---|
| Tunnels | `Unknown arguments: tun-types, tunTypes` | cf 1.2 lists `/accounts/{id}/cfd_tunnel` (cloudflared tunnels only) and has no `--tun-types`; 1.1 listed `/tunnels`, every kind | the flag dropped; a tunnel whose `tun_type` is another kind is left out, so cf 1.1 still lists cloudflared tunnels only |
| R2 | `{"error":{"kind":"api","message":"Please enable R2 through the Cloudflare Dashboard.",…,"errors":[{"code":10042,…}]}}` shown whole | cf 1.2 prints its errors as one line of JSON, not in a box; the box reading found no `[code]` line | the JSON form read first: Cloudflare's first error and code (`… (10042)`), else cf's own message's first line (`Unknown argument: bogus`) |
| R2, again | `Please enable R2 through the Cloudflare Dashboard. (10042)` | an account that never turned R2 on (it asks for a payment method): a common state, not a failed list | 10042 on the bucket list is no buckets, without a red row |

Generality (each form the plugin reads from cf, checked with cf 1.2.0 by hand): signed out still
says "No authentication token found" and "cf auth login" (now inside the JSON: still found);
`auth whoami` keeps its fields; paging still `result_info: {…}` on standard error; a usage error
is the JSON form (read). The box form is kept for cf 1.1.

Tests changed: `cli.rs` reads the three JSON forms (signed out, refused with a code, usage);
`model.rs` leaves out tunnels of other kinds and keeps one without `tun_type`; the fake cf
refuses `--tun-types`; `real.rs`'s made-up API answers `/cfd_tunnel` too. The 24-hour chart test
found its busy hour by value and time, not by place 22 (it failed when an hour began between the
made-up GraphQL's answer and the chart).

Second run, the real account (Windows, cf 1.2.0): every view read in 10.6 s, the status "fine";
accounts 1, zones 0 and DNS 0 (the account has no zone), Workers 1 with its group row, storage
D1 1 and KV 1 under their group rows (R2 none, not enabled), tunnels 0; no "not read" row.

Also: `cargo test -p unifyterm-cloudflare` 18 + 31 passed; the real cf 1.2.0 against the made-up
API (`real.rs`) passed in 13.1 s (both pages, D1's refusal through cf 1.2's JSON as
`Authentication error (10000)`, `/cfd_tunnel?…is_deleted=false`, the tail ending in Cloudflare's
words); clippy `-D warnings` 0 for cloudflare and aws; rustfmt clean.

Not checked with the real account: the traffic numbers (they need an analytics token, which
would be made in the account), and a Worker's live log with events (the account's Worker had no
traffic, and making some would call it).
