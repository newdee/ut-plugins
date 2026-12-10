# The 2026-12-10 batch: six plugins' windows, designed together

Decided by the user, 2026-12-10: db with Redis; discovery with Nacos's configs; a queues plugin
(Kafka, RabbitMQ, RocketMQ); a jobs plugin (XXL-Job); and, as recommended, a software updates
plugin and Telegram with the person's own account. The windows are designed together first (this
page and the pages it names), then built, then released together.

## 1. The rules all six keep

These are the rules the plugins already keep (db, discovery, docker), written once so the six keep
them the same way.

1. **What a plugin connects to is a source.** It is shown in a sources view (`a` add, `e` change,
   `x` remove; the settings' read only). A password or token is a field of kind `secret`:
   UnifyTerm keeps it, and the plugin keeps only its name.
2. **The main view is a tree table with details on the right.** The tree goes from the source to
   the thing (connection → database → key; registry → group → config; admin → executor → job).
   With one source, its children are the top rows. `o`/`O` fold, `t` flat. Details take half
   the width (`detailsShare: 0.5`).
3. **Filters are the person's questions**, each with its count: All, then "what needs me"
   (failing, lagging, outdated). The first filter after All always means trouble.
4. **Reading is free; changing asks.** A key that changes something outside the plugin (runs a
   job, upgrades a package, sends a message) shows what it will do and asks first. Writes are off
   by default where a source can be written (db's `w`); nothing is written on a timer.
5. **Agents read through the same views** (UnifyTerm's made read tools), plus one summary tool a
   plugin. An agent never changes anything itself: a change an agent wants is a question to the
   person (db's `execute`), or a draft the person sends (feishu).
6. **Others' words are data.** Text from a server or a person is shown as it is (one line in a
   cell, whole in the details), never run, and marked as data for agents.
7. **Bounds everywhere**: each request has a time limit, each read a total limit, and each list a
   most; when a list is cut, the window says so.
8. **Keys**: `R` read again, `T` the source's own client in a tab (redis-cli, kcat, the admin's
   web page). No copy key: the protocol has no clipboard answer (a conversation copies by itself). Each
   design's keys are checked against UnifyTerm 0.40's one list (`keys.rs`): `g`, `G`, `s`, `S`,
   space, `<`, `>`, `o`, `O`, `t` in a tree table; `o`, `y`, `v`, `t` in a conversation; `q`, `?`,
   `/`, `f`, `F`, `1`-`4`, `[`, `]` everywhere; Enter shows the details.
9. **Existing projects first**: a maintained client library, or the tool's own CLI or HTTP API.
   The plugin writes the glue. It writes its own code only where nothing fits.

## 2. What each one shows

| Plugin | Sources | Main view (tree) | Other views | Changes it can make (asks first) |
|---|---|---|---|---|
| db + Redis | connections | connection → db0… → key (type, length, TTL) | rows, result, history | commands with writes on |
| discovery + configs | registries (same) | registry → group → config | services (as now), history of a config | none (read only) |
| updates | none: the managers found on the machine | manager → package (installed, available) | managers | upgrade one, upgrade a manager's all |
| queues | connections (kafka, rabbitmq, rocketmq) | connection → topic/queue (backlog, rate, lag) | groups, messages (peek), lag chart | none in this version |
| jobs | admins (XXL-Job) | admin → executor → job (schedule, last run) | runs, a run's log | run a job once |
| telegram | the account (sign-in) | chats (list), messages (detail), reply box | none | send a reply the person wrote |

The pages: db: [design-db.md](design-db.md) §10; discovery: [design-discovery.md](design-discovery.md)
§11; [design-updates.md](design-updates.md); [design-queues.md](design-queues.md);
[design-jobs.md](design-jobs.md); [design-telegram.md](design-telegram.md).

## 3. Order of building, and release

1. db + Redis (built; tested on Redis 7, Valkey 8).
2. discovery + configs.
3. updates.
4. queues (Kafka first: its client library must build on 3 systems).
5. jobs.
6. telegram (last: the person signs in with a phone code, and needs an `api_id` from
   my.telegram.org).

All six are released in one batch after each passes its acceptance (three clean rounds), each with
its own release notes.

## 4. Projects used

| Plugin | Uses | Why this one |
|---|---|---|
| db + Redis | redis-rs, the server's `COMMAND INFO`, shlex | the Rust client most used; the server says what reads |
| discovery + configs | Nacos's own HTTP API (3.x admin, 2.x v1), as discovery already reads it | no client needed: the same login and paging |
| updates | each manager's own CLI, in its machine-readable form (brew `--json`, npm `--json`, choco `-r`, scoop's objects as JSON; winget's table, read from the right) | the manager is the only one who knows |
| queues | rdkafka (librdkafka) for Kafka; RabbitMQ's management HTTP API; RocketMQ: rocketmq-rust's admin client, or the RocketMQ dashboard's HTTP API (checked when built) | each the engine's own or most used client |
| jobs | XXL-Job admin's own HTTP endpoints (those its web page calls) | XXL-Job has no other API to list jobs |
| telegram | grammers 0.12 (pure Rust MTProto; on Codeberg since leaving GitHub) | TDLib's prebuilt Linux library needs glibc 2.38+ and libc++ and cannot join the static musl build; see design-telegram.md §2 |
