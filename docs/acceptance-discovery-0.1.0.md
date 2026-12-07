# Acceptance: discovery 0.1.0 (service discovery)

## Why

Decided by the user on 2026-12-07: a service discovery plugin, Nacos as the registry, gRPC
read-only (health and reflection through `grpcurl`), read-only tools for agents, the layout of the
approved demo. The design is `docs/design-discovery.md`.

## Before the count

Built and tested on Windows (not counted):

- 10 unit tests (Nacos's answers of both versions, names, `grpcurl`'s output) and 12 tests through
  UnifyTerm's own client (v0.30.0), against a pretend Nacos (3.x and 2.x paths, logins, paging,
  404s) in the test and a pretend `grpcurl` (`examples/fake_grpcurl.rs`, answers by port, each call
  logged).
- **Found by the tests, a fault of the tests**: a wait loop slept without calling the client, so
  the plugin's ask for a password (`secret/get`) went unanswered and its read stopped. UnifyTerm
  answers asks while idle; the test now calls the client in that loop.
- **Found while writing, a fault of the code**: a `grpcurl` named in the settings that does not
  start was shown as the instance being unreachable, and kept. Classified: one place (the probe's
  first step); fixed at the root: `Prober::probe` answers Err when the program did not start; the
  status line says so; nothing is kept of the instance. A test holds it.
- **Found while writing, a fault of the code**: `p` marked the instances as probing before writing
  the health proto; had that failed, they would have stayed "probing" for ever. The proto is now
  written first.
- **Found while writing, a design gap**: the tree and numbers were offered to UnifyTerm 0.21–0.24,
  which do not have them. Now offered from 0.25 only; a test holds 0.24's manifest.
- Real `grpcurl` 1.9.4 (checksum checked) against a real gRPC server (tonic 0.14 with
  `tonic-health` and `tonic-reflection`): its output is what the parser reads: `{"status":
  "SERVING"}` and `NOT_SERVING` (exit 0 for both), `list` and `describe` lines, "server does not
  support the reflection API", "Failed to dial target host" (a closed port on Windows is "context
  deadline exceeded" after `-max-time`; a TLS client against a plain server is "Failed to dial …
  forcibly closed").

- **Found by review, a fault of the code: a run for agents took a stale `registry.json` for its own
  read.** It loaded the file when it started; when the file was older than two rounds it meant to
  read the registries itself, but its "read once a run" branch found the loaded file's entries and
  used them. Classified: one place (what a run for agents holds at start); structural in that the
  window's and the agents' runs shared one start. Fixed at the root: only the window's run starts
  from its kept files; a run for agents holds only what it read. The test now ages a file that
  names a service no registry has (`stale-svc`); without the fix it fails showing `stale-svc`
  (checked by putting the old code back), with it it passes.
- **Found by review, a fault of the code: with one registry, a failed read was not shown in the
  table.** Its services stayed as the top rows (from the last good read) with nothing to say they
  were old; only a status line said it, once. Classified: an edge left out (one registry and a
  failure). Fixed in place: a registry's own row shows also while its latest read failed, its
  services under it; a good read takes the row away again. A test holds both turns.
- **Environment, not the code**: the Docker engine here (Kiri, WSL2) did not forward a container's
  port to Windows (`curl` 000 on `127.0.0.1:18848`, on `0.0.0.0` binding, and on the WSL address;
  200 inside the container). After two shapes failed, the real servers run from Nacos's own release
  zips (3.1.1, 2.5.1) on Java 17 instead; the images were removed.

## Rounds

Each round is one review from a new angle plus the full tests. A round that finds a fault of the
code does not count.

### Round 1 (mechanism alive, against real servers): found problems, not counted

What was done:

- Nacos 3.1.1 and 2.5.1 from their release zips on Java 17 (`-Dnacos.standalone=true`), auth on
  (made-up token secret and accounts), ports 18848 and 28848. A user `reader` with READ only: 3.x
  `public:*:naming/*`; 2.x `team-b:*:*`. Each has `REAL@@real-orders` (2.x in namespace `team-b`):
  persistent instances 127.0.0.1:50061, :50062, :50063, :50069 and 127.0.0.2:50061 (disabled),
  metadata `protocol=grpc`. Three real gRPC servers (tonic 0.14): 50061 serving with reflection,
  50062 not serving, 50063 serving without reflection. Real `grpcurl` 1.9.4.
- By hand first: 3.x lists services with instances for `reader` (READ is enough, as the design
  says); its hosts say `healthy` (2.x: `valid`), its `clusterName` may be null (the cluster's key
  is used); no token is a 403. 2.x's `/v1/ns/catalog/services?withInstances=true` answers a bare
  list of the same details, for `reader` once READ on the namespace is granted; 3.x's paths on 2.x
  are 404, so the plugin turns to 2.x's.
- `real_nacos_3_and_2_and_real_grpc_servers` (ignored by default; env in the test's comment):
  passed, 3.9 s.

Data: three `Nacos 3.x · 1 services`, two `Nacos 2.x · 1 services` (with `namespace team-b`);
`real-orders` 3/5 healthy in each (Nacos's own health checks: 50069 unhealthy, the disabled one
not counted); probes in both: 50061 SERVING (methods `grpc.health.v1.Health/Check`, `Watch`),
50062 NOT_SERVING, 50063 SERVING with "does not serve reflection", 50069 Unreachable ("Failed to
dial … context deadline exceeded"). Agents' `services` and `methods` gave the same; the password
appears in none of the rows, details, statuses or tool answers.

Found:

1. **A fault of the test**: the test's `named()` keys rows by name, so `real-orders` of the second
   registry hid the first's. The real test now looks rows up by id. (Not the code.)
2. **A fault of the code (readability)**: `discovery_methods` wrote the reason before the address
   ("Unreachable: Failed to dial … at 127.0.0.1:50069"). Now "gRPC at 127.0.0.1:50069:
   Unreachable: …".
3. Not a fault: `real-empty` (a service with no instance) was gone by the plugin's read: Nacos
   removes empty services by itself after a while. The pretend Nacos keeps one (`ghost`), which
   the tests hold.

Tests after the fixes: 11 unit, 13 plugin tests passed; the real test passed again (3.7 s);
clippy 0 warnings.

### Round 2 (code correctness: errors, resources, concurrency): found a problem, not counted

Review: lock order (snapshot, then probes; never the other way), every path that marks an
instance "probing" ends by unmarking it (also when `grpcurl` does not start), probe threads at
most 4 a press, each `grpcurl` with `-max-time` and a process limit; a registry removed while read
keeps nothing; a failed save of `added.json` undoes the change in memory.

Two doubts checked against the real servers before changing anything:

- Paging: would a server that ignores `pageSize` make the plugin ask again and again? Real 3.x
  and 2.x with 121 services each: pages of 100 and 21 (3.x says `pagesAvailable` 2), then 0. Both
  page as the plugin expects: not a fault.
- Two instances at one address in two clusters (row ids alike)? Registering 127.0.0.1:50061 in
  cluster `B` on real 3.x moved it out of `DEFAULT`: one address is one instance. Not a fault.

Tests: the whole workspace (`cargo test --workspace`, 23 test binaries: 10 plugins × 2, the kit, xtask, the kit's doc tests; first written as 24, a miscount, corrected in round 11): all passed, 186 s. The
real test: passed, 4.4 s, reading 121 services from each registry through two pages.

Found:

1. **A fault of the code (order)**: services came in the registry's own order (`bulk-119` first,
   seen in the real read), which is not sorted and may change between reads, so rows could move
   on each refresh. Classified: one place (what a read gives back). Fixed there: a read's services
   are sorted by name then group, each `group@@name` once (the first kept: this also guards against
   a server that pages badly). A unit test and a plugin test hold the order; the real read now
   starts `bulk-001`, `bulk-002`, ….

After the fix: 12 unit and 13 plugin tests passed, clippy 0 warnings, the real test passed (4.3 s).

### Round 3 (bounds and odd input): found problems, not counted

A new test, `damaged_files_odd_settings_and_odd_answers_do_not_stop_it`: `registry.json`,
`probes.json` and `added.json` damaged (not JSON, half a list, the wrong shape); `refresh_seconds`
0 and `probe_seconds` 999; the setting `registries` an object; a registry with 5,050 services; an
agent's `limit` 0 and 100,000; a service with no name among good ones.

Found:

1. **A fault of the code: one service with no name failed the whole registry's read** ("Not an
   answer Nacos gives"), so none of its services showed. Classified: an edge left out (one bad
   item). Fixed in place: an item that is not a service is left out; the others are read.
2. **A fault of the code: with one registry, "cut at 5,000" could not be seen**, the same gap as
   the failed read found before the count: the registry's row (whose details say it was cut) showed only with more
   than one registry, no services, or a failure. Classified: the same rule left one case out. Fixed
   in that rule: the row also shows when the read was cut.

Held as expected: the damaged files are moved aside by the kit and the plugin starts without
them; `probe_seconds` 999 runs `grpcurl -max-time 30`; `refresh_seconds` 0 is held at 10; an
object for `registries` is said in the status line; the agent's limit is held to 1 and 1,000
("4999 more", "4000 more"); 5,000 services shown, 50 pages asked.

After the fixes: 12 unit and 14 plugin tests passed, clippy 0 warnings, the real test passed
(3.9 s).

### Round 4 (logic and invariants): clean, counts 1 of 3

Invariants, each checked at every entry:

- **Counts are what the filters show.** A unit test (`each_count_is_what_its_filter_shows`) builds
  the plugin, gives it 5 services in one registry and then in two, one probed not serving, and for
  4 searches × 4 filters compares `counts[filter]` with the service rows `rows/list` returns: 32
  comparisons a registry setting, all equal. Mechanism alive: counting before the search is
  applied (put in by hand) fails the test; put back, it passes.
- **The tree holds.** Same test: in every answer each id is once, and every `parent` is a row of
  the same answer.
- **A run for agents changes nothing.** `Shared::answer` refuses `action/run` and every
  `sources/*` before any other code; `tool/call` and the reads keep what they read in memory only
  (tested: `registry.json` byte for byte unchanged). One note, not a fault: a damaged kept file is
  moved aside by the kit (`state::load`) in whichever run reads it first.
- **No secret leaves.** `added.json` and `sources/list` hold the secret's name only; tokens are in
  memory only; the 2.x test and the real test find the password in no row, detail, status or tool
  answer.
- **One instance, one key.** Rows, probes, `drop_gone`, details and tools all take
  `kept::key` (registry, group@@name, address).

Tests: 13 unit and 14 plugin tests passed, clippy 0 warnings, the real test passed (3.8 s).
Found: nothing in the code.

### Round 5 (static consistency: settings, docs against code): found a problem, not counted

Checked:

- Every setting the README names is read (`refresh_seconds` 10–3600 default 30, `probe_seconds`
  1–30 default 5, `grpcurl`, `registries`, `locale` by the kit); the code reads no setting the
  README leaves out.
- Every bound the README gives matches its constant: names 512, metadata 64 entries of 1,024
  (keys 200), gRPC names 200, reasons 300, 20 services of 200 methods, 50 pages of 100 (5,000
  services), 16 MiB an answer, 10 s a request, 60 s a read, 7 s for agents.
- Host versions: tree, numbers and `stats/get` at 0.25; Registries view and `sources/*` at 0.21;
  the tools' names (`discovery_services`, `discovery_methods`) are `ut mcp`'s prefix on
  `services`, `methods`, as with the other plugins.
- Search (name, group, an instance's address or metadata, the service's metadata), the details of
  a registry (state, address, namespace, user, version, when read, failure, cut), and `p` on a
  service (all its instances, disabled ones too, four at a time) do what the README says.

Found:

1. **A fault of the docs**: Trouble counts an instance whose last probe could not reach it
   (`probe_bad`: `NotServing` or `Failed`), but the README and the `services` tool's description
   (what agents read) said only "not serving". The design doc had it right. Fixed both texts.

After the fix: 13 unit and 14 plugin tests passed, clippy 0 warnings, the real test passed
(3.9 s).

### Round 6 (reproducibility): clean, counts 1 of 3

- A new test, `the_same_kept_data_gives_the_same_answers_byte_for_byte`: the window's rows asked
  twice are equal as JSON; three runs for agents over the same kept files give the same answers to
  four asks (`services` plain, trouble, a search with limit 1; `methods`), byte for byte.
- The discovery tests 5 times in a row: 13 unit + 15 plugin passed each time (plugin tests 2.6 to
  5.0 s).
- The real test 3 times, its output with times taken out: three different fingerprints. Checked
  before counting: the lines that differed were (1) the disabled instance 127.0.0.2:50061, shown
  "not probed" in some runs and "Unreachable" in others, and (2) the order of the status lines.
  Cause: the test took its output while that probe was still running (it waited for the enabled
  instances only, but `p` on a service probes the disabled ones too, as the README says), and
  status lines come as each of four parallel probes ends. Not the code: in the plugin test above
  the same state gives the same answers. **The check was hardened**: the real test waits for every
  instance and sorts the status lines. Then 4 runs: one fingerprint (`F79121AA39E9A07F`, 517
  lines), 4.1 to 6.0 s.

Found: nothing in the code.

### Round 7 (security: what others write, given to programs): found a problem, not counted

Followed every value that comes from others (a registry, a gRPC server) to where it leaves the
plugin: URLs (namespace, username and password are encoded; the address is the person's own),
rows and tool answers (one line, no control characters, cut), and `grpcurl`'s arguments.

Found:

1. **A fault of the code (security): an instance's address could be read by `grpcurl` as an
   option.** The address (`ip:port`, the ip as a registry gives it) went to `grpcurl` as its first
   word after the options; Go's `flag` reads options until the first word that is not one, so an
   ip `-protoset-out=FILE` became an option. Shown with the real `grpcurl` 1.9.4:
   `grpcurl -plaintext -max-time 3 "-protoset-out=planted.bin" 127.0.0.1:50061 list` listed the
   services and wrote `planted.bin`; with `--` before it, `grpcurl` took it as an address ("Failed
   to dial target host") and wrote nothing.
   - Classified: one place, not common. All programs the plugins run were checked: `git` already
     puts `--end-of-options` before branch names; `docker` gets container ids from the daemon
     itself; `mcp` runs the commands of the person's own configuration; `tailscale` takes no
     value. Structural in discovery: the plugin assumed an address cannot look like an option.
   - Fixed at the root: one function builds `grpcurl`'s arguments for all three calls: the
     options, then `--`, then the address and the rest. The pretend `grpcurl` now reads options as
     Go's `flag` does (stops at `--` or the first word that is not an option) and acts on
     `-protoset-out`. A new test, `an_address_written_as_an_option_is_never_read_as_one`, gives an
     instance the ip `-protoset-out=PATH`: nothing is written, and each call has `-- ADDRESS`.
     Mechanism alive: without the `--` the test fails ("written: [planted]"); with it, it passes.
   - New risk checked: the real `grpcurl` with `--` works as before (the real test passed: health,
     list and describe against real servers).
   - README, design and release notes say so.

After the fix: 13 unit and 16 plugin tests passed, clippy 0 warnings, the real test passed
(4.0 s).

### Round 8 (mechanism alive: change a setting, does the output change): clean, counts 1 of 3

- `refresh_seconds`: round 3 said 0 is held at 10, without a number. Measured now
  (`refresh_seconds_sets_how_often_a_registry_is_read_and_has_a_floor`): two window runs side by
  side for 11.5 s, one with `refresh_seconds = 0`, one with the default; first pages asked: 2 and
  1. So 0 reads every 10 s, the default every 30 s.
- `locale` (`the_locale_setting_is_over_unifyterms_language`): `zh-CN` in the settings with
  UnifyTerm in English gives "服务" and the Chinese filters; `en` with UnifyTerm in Chinese gives
  "Services".
- Metadata keys (`metadata_says_grpc_its_port_and_tls`, a unit test): `protocol` `grpc`, `GRPC`,
  `tri`, `Triple` look like gRPC, `http`, `dubbo` and empty do not; `gRPC_port`, `grpc.port`,
  `GRPC_PORT` move the probe to that port (a port that is not a number keeps the instance's own);
  `tls`, `secure`, `SSL` `TRUE` probe over TLS, `false` does not. Four of these keys had no test
  before.
- Held already by earlier tests: `probe_seconds` (`-max-time 30` for 999, 3 in the real test);
  `grpcurl` as a list (every test runs the pretend one with arguments before the call's); a
  registry's namespace changed in the window (the next read asks that namespace).

Tests: 14 unit and 18 plugin tests passed (14.2 s: the cadence test waits 11.5 s), clippy 0
warnings, the real test passed (4.5 s). Found: nothing in the code.

### Round 9 (resources and processes: time limits, ending, what is left): clean, counts 2 of 3

- After the whole discovery tests: 0 plugin processes and 0 pretend `grpcurl` left (none before).
- A stuck `grpcurl` (the pretend one on port 50057 sleeps a minute and ignores `-max-time`): a new
  test, `a_stuck_grpcurl_is_ended_and_the_row_says_why`, with `probe_seconds = 1`: the probe ends
  at 4 s (1 s a step + 3 s to start; kit's `run` kills and waits for the program), the row says
  Unreachable and the details "took more than 4s"; nothing left afterwards.
- A real `grpcurl` against a server that takes the connection and never answers:
  `-max-time 3` ended it at 3,055 ms ("context deadline exceeded").
- The plugin stopped while a probe runs (measured by hand, the test then removed): stop took 20
  ms; the stuck pretend `grpcurl` was still running 2 s later. Not a fault of this version: the
  kit's `run` ends a program at its time limit, but nothing ends it when the plugin itself stops;
  every plugin that runs programs (docker, git, tailscale, discovery) shares this, and the kit is
  unchanged here. In discovery it is bounded: a real `grpcurl` ends itself at `-max-time`
  (`probe_seconds`, at most 30 s; measured above). The root fix (the kit ending its programs on
  stop: a job object on Windows, a process group elsewhere) changes every plugin and is put to
  the person first.

Tests: 14 unit and 19 plugin tests passed, clippy 0 warnings, the real test passed (4.0 s).
Found: nothing in the code of this version.

### Round 10 (concurrency: work in the background meets a change): found a problem, not counted

Found:

1. **A fault of the code: a read or a probe that began before a registry was changed was kept
   for the changed one.** `sources/update` clears what was read and probed and reads again, but a
   read already under way (of the old namespace or account) was kept when it ended: `keep_read`
   asked only whether the registry's name was still there. When the new namespace then failed to
   read (no right to it), the old namespace's services stayed on screen, as if they were the new
   one's last good read. `probe_and_keep` asked nothing: a probe that ended after the change (or
   after its instance left) was kept, and probe keys do not hold the namespace.
   - Classified: common to both places (one assumption: "the registry a background task began
     with is the one it ends with"); structural. Searched the other plugins: mcp's
     `probe_and_keep` asks by name only too (it has no update; remove and add the same name
     during a probe would keep the old probe): noted for mcp's next release.
   - Fixed at the root: one check, `is_current` (the registry as it was: name, address,
     namespace, user, secret name), asked under the snapshot's lock, the lock `sources/update` and
     `sources/remove` clear under, so no change slips in between. `keep_read` keeps nothing of a
     changed or removed registry; `probe_and_keep` keeps a probe only when the registry is as it
     was and the instance is still in what is shown. Lock order stays snapshot, then the list,
     then probes; no path holds the list while taking the snapshot.
   - Tests: the pretend Nacos can be slow and refuse a namespace.
     `a_read_of_the_old_namespace_ending_after_a_change_is_not_kept` (a 1.5 s read of `public`,
     the namespace changed to a refused `team-b` meanwhile: no service shown) and
     `a_probe_ending_after_its_registry_changed_is_not_kept` (a 4 s probe, the namespace changed
     meanwhile: the instance in the new namespace shows "Not probed"). Mechanism alive: with the
     old name-only check both fail (public's services under team-b; a probe time kept); with the
     fix both pass.
   - New risk checked: what did not change behaves as before (all earlier tests, including the
     update and remove test, pass).

After the fix: 14 unit and 21 plugin tests passed, clippy 0 warnings, the real test passed
(4.1 s).

### Round 11 (code correctness of what rounds 7 to 10 changed): clean, counts 1 of 3

Read the whole diff since round 6 (`grpc.rs` arguments, `targets_of`, `probe_and_keep`,
`keep_read`, `is_current`):

- Locks: `probe_and_keep` now takes the snapshot, then (in `is_current`) the list, then probes:
  the order `keep_read` already had; `sources/update`, `sources/remove` and `add` never hold the
  list while taking the snapshot. No lock is taken twice.
- A password changed alone keeps the secret's name, so the registry is "as it was": the read
  under way is of the same namespace and account, and keeping it is right; the token is dropped
  and the woken read logs in again.
- A probe not kept sends no status line: its row has changed or gone already; the probing mark
  is still taken off on every path (grpcurl not starting, kept, not kept).
- After `--`, a service name from a server that starts with `-` is an argument too; an IPv6
  address keeps its brackets.

Tests: the whole workspace, 23 test binaries, 447 tests passed, 0 failed, 165 s; the real test
passed (4.1 s). Found: nothing in the code. (The record of round 2 said 24 test binaries; the
same run's output has 23 result lines: corrected there.)

### Round 12 (odd states: what is kept, after a change): found a problem, not counted

Found:

1. **A fault of the code: a read kept by name was taken for the registry under that name, even
   after it changed.** Seen first in the window: `sources/remove` saved `registry.json` after
   dropping the read, `sources/update` did not, so for the next read's time a run for agents found
   a fresh file and answered with the old namespace's services under the new namespace
   (`agents_never_read_the_old_namespace_after_a_change`: "namespace team-b … 4 services,
   SHOP@@orders …"). Asked why: a read did not say what it was a read of. The same assumption
   held in two more places: a namespace changed in the settings (UnifyTerm restarts the plugin)
   left the old read in `registry.json`, which a run for agents took while fresh and the window
   showed at start; and a failed read of a changed registry would have kept the old one's
   services as its "last good read".
   - Classified: common (three readers of one file, one assumption), structural.
   - Fixed at the root: each kept read holds `of` (address, namespace asked, user). The window's
     run drops at start a read (and its probes) whose registry is gone or changed; a run for
     agents does not take one (it reads itself, or shows none); `keep_read` starts a changed
     registry from nothing. `sources/update` also saves the file, as `sources/remove` does.
   - Tests: the one above, and `a_namespace_changed_in_the_settings_is_not_shown_the_old_read`
     (read and probe `public`; restart with `team-b`, refused and slow: the agents' answer and the
     window's first rows show none of `public`'s services). Mechanism alive: with `read_of` made
     the same for all, the settings test fails; restored, it passes. The window test passes
     either way, as it should: the saved file and the `of` check each keep it right.
   - New risk checked: an unchanged registry keeps its read and probes over a restart (the
     earlier test of agents reading kept data, and the stale-file test, pass); a password changed
     alone does not drop the read (it is not part of `of`).
   - Design and README say so.

After the fix: 14 unit and 23 plugin tests passed, clippy 0 warnings, the real test passed
(4.2 s).

### Round 13 (invariant: whatever is held by a registry's name belongs to it as it is now): found a problem, not counted

Rounds 10 and 12 tied reads and probes to the registry as it is. Listed everything else held by a
registry's name: logins (`tokens`), the "being read" marks (`reading`), the "being probed" marks
(`probing`, by instance key).

Found:

1. **A fault of the code (security): a login of the old account was used after the user was
   changed.** `read_registry` takes the login out for the read and puts it back after; a change
   during the read dropped nothing (the login was out), and the old read put the old account's
   login back. The next read, for the new user, used it: read as the old account, the new user
   and password never checked, the registry shown as fine
   (`a_login_of_the_old_account_ending_after_a_change_is_not_used_again`: user alice → bob,
   whom Nacos does not know: services still shown for 30 s).
   - Classified: the same assumption as rounds 10 and 12, in a third holder; structural.
   - Fixed at the root: a count of changes (`edits`); `add`, `update` and `remove` count one,
     then drop the login (`forget_login`); a read puts its login back only if no change was
     counted since it began, checked with the logins' lock held (a change counts before it takes
     that lock, so none slips in between). A password changed alone (same secret name) also
     drops the login in flight. `add` drops it too: a login of a registry removed under the same
     name and still being read.
   - Mechanism alive: with the check weakened to always true, the test fails (still red after
     30 s); restored, it passes in 4.2 s.
   - Not faults: `reading` marks cannot be cleared by an old read for a new one (one thread reads,
     in turn); a `probing` mark of an old probe makes `p` on the same instance in the new
     namespace say "being probed" until it ends, and that probe is not kept (round 10): nothing
     wrong is shown.

After the fix: 14 unit and 24 plugin tests passed, clippy 0 warnings, the real test passed
(4.3 s).

### Round 14 (the same invariant, in the run for agents): found a problem, not counted

Round 13's count of changes lives in the window's run; a run for agents (`ut mcp`, which may
last a whole session) never sees a change: it reads `added.json` at each call.

Found:

1. **A fault of the code (security): a run for agents logged in as the old user.** Its logins
   are held by name; after the user was changed in the window (and no newer read kept), its next
   own read used the old user's login (`a_run_for_agents_never_logs_in_as_the_old_user`: alice,
   then bob whom Nacos does not know: alice's services still answered).
   - Classified: the same assumption, round 13's fix covering one run only. Structural.
   - Fixed at the root: a login is held with what it was a login to (`ReadOf`: address,
     namespace, user) and is used only for that, in either run. Round 13's count stays for what
     `ReadOf` cannot see (a password changed alone).
   - Mechanism alive: with the check made always true the test fails; restored, it passes.

After the fix: 14 unit and 25 plugin tests passed, clippy 0 warnings, the real test passed
(4.3 s).

### Round 15 (static consistency after rounds 6 to 14): found problems, not counted

- `Words`: 97 fields, each used outside `words.rs` (0 unused).
- Fields of what is kept: `of`, `version`, `cut`, `read_at` are read (5, 8, 6, 6 places);
  `from_settings` once.

Found:

1. **Dead data**: `Kept.failed_at` was written in two places and read nowhere; no text promised
   it. Removed.
2. **Docs not caught up**: README, release notes and design said a run for agents "writes no
   file", but the kit sets a damaged kept file aside in whichever run reads it first (noted in
   round 4); and none said that changing a registry drops what was read, probed and logged in for
   it (rounds 10, 12 to 14). All three now say both; the design's agents section says a read of
   the registry as it was is not taken.

After the fixes: 14 unit and 25 plugin tests passed, clippy 0 warnings, the real test passed
(5.1 s).

### Round 16 (reproducibility, again after the fixes): clean, counts 1 of 3

- The discovery tests 5 times in a row: 14 unit + 25 plugin passed each time (plugin tests 13.2
  to 14.6 s, of which 11.5 s is the cadence test's wait).
- The real test 3 times: one fingerprint, `F79121AA39E9A07F` (517 lines), the same as in round 6:
  the fixes of rounds 7 to 15 changed nothing on the normal path. 4.3 to 4.6 s.
- The whole workspace: 23 test binaries, 451 tests passed, 0 failed, 197 s; clippy over the
  workspace, all targets: 0 warnings.

Found: nothing.

### Round 17 (code correctness of what rounds 12 to 15 changed): clean, counts 2 of 3

Read the whole diff since round 11 (`ReadOf`, `of` in what is kept, the start-up drop, logins
bound to `ReadOf`, `edits` and `forget_login`, the run for agents' checks):

- Every place that writes a read sets `of` (`keep_read` both ways, the run for agents both ways);
  every place that takes one compares it (window start, run for agents, `keep_read`'s "last good
  read"); logins likewise (taken only for their `ReadOf`, put back only with no change counted).
- The address takes part as written: a setting changed only by a trailing `/` reads again once.
  Harmless.
- `add` counts a change for all registries: a login under way elsewhere is not kept, so one more
  login. Harmless.
- Probe keys hold no namespace, but a changed registry's probes are dropped on all three paths
  (change in the window, window start, run for agents) and a probe ending after a change is not
  kept (round 10).
- Damaged `added.json`: no added registry, so their kept reads are dropped at start, as they
  should be.

Tests: the seven tests that hang on timing (slow reads, stuck probes, changes meanwhile) 5 times
in a row: 7 passed each time, 6.2 to 6.6 s; the real test passed (4.6 s). Round 16's full
workspace run covered the rest at this code. Found: nothing.

### Round 18 (another system: macOS on Apple silicon): clean, counts 3 of 3

The branch at `10b1c78`, built and tested on a Mac (macOS, aarch64, Rust 1.100.1) in a temporary
folder, removed afterwards.

- First run: 14 unit tests passed; 24 of 25 plugin tests passed. The one that failed,
  `probing_tells_serving_not_serving_unreachable_and_tls_apart_and_keeps_it`, failed on the
  pretend `grpcurl`'s log: one line held two calls ("…Health/Check-plaintext -max-time 5 …").
  Cause: four pretend `grpcurl`s append to one log at once, and `writeln!` wrote each line and its
  end apart, so another's line came between (macOS interleaved, Windows did not). The arguments
  the plugin gave were right in both (`-- 127.0.0.1:50051 …`). **Not the code under acceptance**:
  the fault is in the test's pretend program, and the plugin's own arguments in the failing line
  are right. Hardened: the pretend program writes each line in one write (`9e98da0`).
- After that, on the Mac: the failing test 5 times in a row: passed each time; all discovery
  tests: 14 unit + 25 plugin passed (12.7 s). On Windows: 14 + 25 passed.
- Unix points that the Windows runs could not show: `--` and Go's `flag` (pretend `grpcurl`),
  temp paths without a drive letter (the address test), child processes ended at their time
  limit: all held.

Found: nothing in the code. With rounds 16 and 17 this makes three clean rounds in a row:
**accepted**.
