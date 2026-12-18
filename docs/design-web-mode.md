# Web mode and shared saved files (one batch)

UnifyTerm's `ut plugin serve` (spec: UnifyTerm's `docs/plan-plugin-serve.md`) starts a second
run of a plugin for the web page, with `startedFor: "web"`, beside the window's run. Both use
the same `dataDir`. The user chose on 2026-12-18 to make every plugin ready for it in one batch.

## What the plugins promise (agreed with UnifyTerm)

A plugin answers `initialize` with `"startedFor": "web"` only when all of these hold. serve gives
a web page only the plugins that say it; the others are shown as "update this plugin".

1. **No background loop, no long connection.** It reads when asked, again when what it has is
   older than its refresh time (as a run for agents does today). No Feishu event connection, no
   Telegram updates, no `docker stats` stream, no news looked for.
2. **The window's files only from the window.** A file only the window's run owns (what agents
   read as "now": files' `current.json`, ssh's `tunnels.json`) is written only when started for
   the window.
3. **Nothing that must stay open.** A web run starts nothing that lives past the request (an ssh
   tunnel): such an action answers a note asking the person to do it on the computer.
4. **Saved files changed item by item.** A change takes the file's lock, reads the newest file,
   changes its own item, and writes it; a read reads the file each time (a file's time and length
   do not tell that it changed: two writes of one length within one clock tick look the same).

Requests answered as in the window: `thread/get` marks read (the person read it), `log/open`
follows, `action/run` acts (UnifyTerm asks the person first for anything that sends).

## Why today's code cannot just say yes

- **Modes are checked, not concerns.** `kit::rpc` knows Window, Tools and Check; a purpose it does
  not know is Check (hello, nothing started). Plugins test `for_tools()` and the modes (120 lines in 18
  crates; docker, feishu, git, github, ics and procs only rely on `start` being the window's) for
  three different questions: may this run change things (agents only read), does it read in
  the background or when asked, does it own the window's files. Web answers them differently
  (changes: yes; reads: when asked; owns: no), so no existing mode fits, and `!for_tools()` used
  as "is the window" is wrong for any fourth purpose (an old plugin given "web" writes files'
  `current.json` and ssh's `tunnels.json`).
- **Saved files have one writer.** The window loads a file once and writes its whole copy back;
  a run for agents loads it at each call and (but mcp's `calls.json`) never writes. A second
  writer loses changes both ways: the last whole copy written wins. `kit::state::write_whole`
  never leaves a broken file (a temporary named per process and write, then a rename), so the
  fault is lost changes, not damage.

## kit

### The concerns, not the modes

`Hello` gets `StartedFor::Web` (`"web"`), and three questions every plugin asks instead of
comparing modes:

| | Window | Web | Tools | Check |
|---|---|---|---|---|
| `person_acts()`: actions, sources changed | yes | yes | no (agents only read) | no |
| `reads_when_asked()`: no background loop | no | yes | yes | yes |
| `owns_window()`: the window's files and what stays open | yes | no | no | no |

`for_tools()` stays only where the answer really is "a run for agents" (its tools, its words).
Every mode check is moved to one of these, and a test in each plugin starts it for web.

### Saying it knows web

`Plugin` gets `fn knows_web(&self) -> bool { false }`. `rpc::serve` adds `"startedFor": "web"` to
the `initialize` answer when started for web and `knows_web()` is true. A plugin turns it on when
its own tests for web pass. The field is new: older UnifyTerms skip it.

### Shared saved files: `kit::kept::Kept<T>`

```rust
let added: Kept<Vec<Source>> = Kept::new(dir.join("added.json"));
added.get();                          // the newest: the file read each time
added.change(|list| list.push(one))?; // lock, read the newest, change, write, unlock
```

- `get()` compares the file's modified time and length with those it last read, and reads it
  again when they differ (a file read and parsed per change, not per request).
- `change(f)` takes an exclusive lock on `<file>.lock` (std `File::lock`, Rust 1.89; the
  workspace needs 1.93), reads the newest file (`state::load`), applies `f`, writes it
  (`state::write_whole`), keeps the result as what it last read, and lets go of the lock (also on
  an error or a panic in `f`). Readers take no lock: a write is a rename.
- The lock waits at most 5 s, then the change fails with a reason (a run stuck holding it).
- A plugin's change is a closure on the newest value, never "write my copy": two runs changing
  different items both keep theirs; the same item, the last change wins.
- Without a `dataDir` (UnifyTerm 0.10), a `Kept` holds its value in memory only.

Tests (kit): two `Kept` on one file with their own handles (as two runs) change different items
in turn and at once (threads): both items kept; a file changed beside a `Kept` is read again; a
lock held is waited for, and given up with a reason after the limit; a damaged file is set aside
as today; a panic in `f` lets go of the lock. One test with two processes (the kit test binary run
again as a child).

## The plugins

Per plugin: its saved files become `Kept`; every mode check is one of the three questions; web
reads as agents do (already written for most); then `knows_web()` is true. The audit of each check
is recorded in the acceptance record.

| Plugin | Saved files (`Kept` unless marked "window only" or "as before") | In web mode |
|---|---|---|
| aws | `shown.json` | reads when asked; actions as in the window |
| checks | `checks.json`; `history.json` window only | checks run when asked; the page shows the window's history with its own newer results on top, and keeps none |
| cloudflare | `hidden.json`, `token.json` | as aws |
| db | `added.json`, `writes.json`; the databases are the servers' (SQLite locks its own) | statements run when asked; a run's preview and last result are its own (one a run, as logwin's hits) |
| discovery | `added.json`, `probes.json`; `registry.json` window only | probes run when asked |
| docker | `projects.json` window only | no `docker stats`; logs as asked |
| feishu | `state.json` (read marks, merged: each chat read up to the furthest either side read it); `drafts/` one file a chat, as before | no event connection, no sync loop: a list reads one round when the last is a poll old (waits at most 6 s); refresh reads now; a reply makes the next list read |
| files | `places.json`; `view.json`, `current.json`, `recent.json` window only (the page starts in the window's folder, then browses on its own) | browsing does not move what agents read; `p` answers `copy`; giving to an agent answers a note (the window does it); no `up_h` |
| git, procs, tailscale | none | reads when asked |
| github | `state.json` (read marks) | no sync loop |
| gsc | `keys.json` | as aws |
| ics | `calendars.json`, `proposals.json`; `cache/` as before (one file a calendar, written whole) | calendars read when asked |
| jobs | `added.json` | as aws |
| logwin (elasticsearch, loki) | `connections.json`, `searches.json` | a search's live log follows its own search (below) |
| mcp | `added.json`, `probes.json`, `calls.json` (fixes today's lost calls between window and agents) | probes when asked |
| queuewin (kafka, nats, rabbitmq, rocketmq, queues) | `connections.json`; `lag.json` window only | as aws |
| rss | `added.json`, `feeds.json`, `marks.json`; `proposals.json` as before | feeds read when asked and written to `feeds.json` for both sides; a feed added on one side is named and read on the other |
| ssh | `probes.json`; `tunnels.json` window only | no tunnel opened: a note says to open it in the window |
| syslog | none | reads when asked |
| telegram | `account.json` written by the window only; `drafts/`, `media/` as before | connects with the kept session when asked; no updates; signing in and the account (sources) answer a note: the window does them |
| temporal | `added.json`, `writes.json` | as aws |
| updates | `checks.json` | checks run when asked |

### Found while writing the log tests: logwin's live log

`live` follows the search shown when it is opened (`shown`, one per run), not the search its item
names; `follow` names the shown search's id. Two web pages searching in one serve run would follow
each other's search. Fix: `live` reads the search its item names (`searches.get(item)`, else the
shown one, else the last made), so every page follows its own; a `log/open` of `live` with
`since` searches from after it. Not fixed (the protocol cannot): `rows/list` names no item, so
the hits view and the `search` log show the last search made in that run, whichever page made
it. Search ids carry the process id: both runs keep their searches in one file.

### Found while checking `log/open`: `since` not read by three log plugins

`log/open`'s `since` (the last line's time, milliseconds) asks for the lines after it, so a log
opened again (serve or the plugin started again) neither repeats nor misses lines
(UnifyTerm's `docs/plan-plugins.md`, `log/open`). docker and syslog read it; aws (always
`--since 10m`), cloudflare and logwin (elasticsearch, loki) do not. Fix in this batch:

- aws: `aws logs tail --since <since as ISO time>` when given, else `10m` as today.
- logwin: the search's start is `since` + 1 ms when given.
- cloudflare: the tail is live only (no lines from before it opened): lines at or before `since`
  are dropped; the gap while it was closed cannot be filled, and its log says nothing of it.

Each gets a test: a log opened with `since` gives only lines after it.

### Found while converting syslog: `refresh` wakes rounds that a web run does not have

16 plugins' `refresh` action only wakes the window's rounds (`self.wake()`): in a run that reads
when asked it does nothing. Each plugin's `refresh` reads now when it is not watching, and its web
test refreshes after the source changed and sees the change at once.

### Found while converting aws: what another run added is read at once

A run that reads when asked keeps what it read for its refresh time. When another run adds to a
shared list that decides what is read (a profile shown, a source added, a connection), the reads
kept do not have it: each such plugin reads again when something in the list was never read, and
its web test checks it right after the other run's change (before anything else reads).

### Found with the real serve: a read longer than serve waits

"Reads when asked" was the agents' way: a tool call may wait long. serve waits 10 s for a read,
then takes the plugin for stuck and starts it again. A web run that reads in full before it
answers (aws: every shown profile, each call up to 30 s) did not answer in time on a real account
(acceptance round 4); the fake programs of the tests answer at once, so no test saw it. It is the
same in every plugin whose read can take long, so it is fixed once, in the kit: a web run's
requests are done one at a time on a thread of their own, and each is answered from a thread of
its own with its time counted from when it came (so a slow read or an action's minute never
makes the next request late: acceptance round 10); a request (anything but `action/run`)
not answered within `WEB_ANSWER_WITHIN` (9 s: after `ASKED_WITHIN`, 8 s, which plugins bound
their own reads by, so such a read answers in its own words; before serve's 10 s; the kit checks
the order when it is built) goes on, and the kit answers for it:

- A read (`…/list`, `…/get`) the page asked before, with the same parameters: its last answer,
  so the rows shown stay while they are read again. aws reads every minute and a read of a real
  account took 22 s: without this the table turned into an error for those 22 s each minute
  (acceptance round 7).
- Anything else, and a read never answered before: "Still working on it … the view reads again
  once it is done". Nothing that opens, adds or runs something (`log/open`, `sources/add`,
  `tool/call`) is answered from before.

The plugin's thread keeps the answers, each as it gives it, so an older answer never takes a
newer one's place; it keeps the last 32 reads (the views', and the queries typed last).

When it ends, its answer is kept, the kit tells its view changed (serve forwards
`view/changed`), the page asks again and is given what was read. Actions keep their minute. The
window's and the agents' runs answer as before. A panic while answering ends the process (exit
101), as it does on the main thread, so serve sees the plugin end and starts it again. Tests: kit
`tests/web_answers.rs`.

### Found while converting jobs: XXL-Job 3.x keeps one session a user

Each run logs in to an admin on its own. XXL-Job 3.x keeps one session a user: a login ends the
other run's session, and a run whose session ends twice within 10 minutes pauses that admin
(`SessionTaken`: "give it a user of its own"). A run for agents already did this now and then; a
web page that reads every refresh time does it all the time, so the window's run pauses while a
page is open (when both use one user). Not fixed in this batch: the fix needs the person's choice
(a session shared by the runs, kept on disk; or the window's reads kept for the others to read).
Until then the pause and its words stand, and a user of the plugin's own avoids it.

### Found while converting jobs and logwin: views that follow "the one last opened"

`rows/list` names no item. Views whose rows depend on what the run last opened (logwin's hits;
jobs' `job_runs`, the runs of the job `L` or `r` was last on) show, in a serve run, what the last
page opened. Two pages at once see each other's. The web page's side prefers method 1 of UnifyTerm's #340
(answer by the request's `query` and `filter`); these two cannot be said that way (logwin's search
has five fields, and `query` and `filter` already have uses; `job_runs` needs the job). UnifyTerm
agreed (#661) to UnifyTerm 0.41's third change: an action's `open` carries `of` (whose rows: the
search, the job), the host keeps each view's `of` and sends it with `items/list`, `rows/list`
and `stats/get` until the next `open`; a plugin given none uses the last one. logwin answers
`{"open": {"view": "hits", "of": <search id>}}`, jobs `{"open": {"view": "job_runs", "of": <job id>}}`.
Done in the batch for UnifyTerm 0.41, with `keys` and `copy`: no host sends `of` before it.

### Agreed with UnifyTerm 0.41 (#649): keys and copy

UnifyTerm 0.41's protocol adds `"keys": [...]` on an action (one action, several keys) and
`"copy": "text"` in an action's answer. In this batch, a web run already answers `copy` (files'
`p`) and leaves out the alias actions (files' `up_h`). The window uses them only once UnifyTerm
0.41 is out (`host.version` at least 0.41.0): that comes after this batch. `host/open` with a url
or a path, and `tab`, need nothing of the plugins.

## Order

1. The five log plugins' "two logs at once" test (done first: UnifyTerm drops its one-log limit
   when they pass on the three systems).
2. kit: the three questions, `knows_web`, `Kept`, their tests.
3. The plugins, one at a time: mode checks, `Kept`, web tests, `knows_web()`.
4. Acceptance: three clean rounds on Windows, Linux and the Mac; one batch release (versions and
   notes per plugin), then tell UnifyTerm the versions.
