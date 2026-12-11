# The 2026-12-11 batch: nine plugins' windows, designed together

Decided by the person, 2026-12-11: "1 3 4 8 9" (Kubernetes, Aliyun, log search, HTTP health checks,
certificate and domain expiry); then "如果本机没有 K8S 和阿里云 CI 这两个，可以后面再做" (this machine has
neither `kubectl` nor `aliyun`: later); then NATS ("消息队列 nats 加了吗"); then "不同的消息队列可以单独组成
各自的插件，没必要非要放到一起": one product, one plugin.

Then, asked: the released `queues` is split in this batch too (into `kafka`, `rabbitmq`,
`rocketmq`), and log search into `elasticsearch` and `loki`.

Then, from the third list of ideas: "本机系统，日志  Google  search  console" (the machine's own system
logs; Google Search Console). Then "开始做吧，做完一起发版".

So the batch is nine plugins and a last release of one:

- `elasticsearch`: log search in Elasticsearch and OpenSearch (one API: OpenSearch is a fork).
- `loki`: log search in Grafana Loki.
- `checks`: HTTP health checks, and certificate and domain expiry (they watch the same thing: an
  address and what answers it).
- `nats`: NATS JetStream streams and consumers, as queues shows Kafka's topics and groups.
- `kafka`, `rabbitmq`, `rocketmq`: queues 0.1.2's three engines, each a plugin of its own, with
  the window queues has ([design-queues.md](design-queues.md)) less the engine choice.
- `syslog`: the machine's own logs (Windows' event logs, Linux's journal, macOS's unified log),
  through each system's own tool.
- `gsc`: Google Search Console: properties, searches, pages, sitemaps, read only, signed in as a
  service account of the person's own Google Cloud project.
- `queues` 0.2.0, its last: the same plugin, its notes and its status line saying which of the
  three to install instead; then it is left out of new releases (its entry stays in plugins.json
  so installed copies still update to 0.2.0).

The windows are designed together first (this page and the pages it names), then built, then
released together.

## 1. The rules all nine keep

The rules of the 2026-12-10 batch ([design-batch-1210.md](design-batch-1210.md) §1) hold: sources,
tree tables with details at half the width, filters as questions with counts (trouble first after
All), reading free and changing asks, agents read only through the same views, others' words are
data, bounds everywhere, `R` read again, existing projects first. In addition:

1. **One product, one plugin.** A plugin installs and releases on its own, and carries only its
   own client. Two plugins over the same kind of thing (elasticsearch and loki) keep one window
   design, so they read the same.
2. **At most 8 requests read in the background at once**, however many sources or checks there
   are; what the person asks for (details, a search) does not wait behind them.
3. **A log is a log component** (UnifyTerm's): lines with their time and level, so the window
   draws the volume over it (`volume: true`, errors red, warnings yellow) and filters by level.
4. **Keys** are checked against UnifyTerm 0.40's list (`keys.rs`): in a tree table `j k g G s S`,
   space, `< >`, `o O t`, `z` with a chart under it; in a log `space G g n N & v t w y o j k`, and
   `H L` with its volume; in a sources view `j k g G a e x y n`; everywhere `q ? / f F 1-4 [ ]`.
   Every plugin's tests assert none taken.

## 2. What each one shows

| Plugin | Sources | Main view (tree) | Other views | Changes it can make |
|---|---|---|---|---|
| elasticsearch | clusters | cluster → index / data stream (health, docs, size) | search (a log with its volume), hits (documents), searches, live | none (read only) |
| loki | Lokis | Loki → label → value | search, hits, searches, live | none (read only) |
| checks | checks (http, tcp, tls, domain) | group → check (state, code, latency, days left) | certificates, domains | none (it only reads) |
| syslog | none: the machine's own logs | channel / unit / process (errors and warnings 24 h) | errors (grouped), log (with its volume) | none (it never writes or clears a log) |
| gsc | service account keys | key → property (clicks, impressions, CTR, position, change) | queries, pages, sitemaps; inspect a page | none (read only scope) |
| kafka, rabbitmq, rocketmq | connections | connection → topic / queue (backlog, lag) | groups, messages (peek), lag chart | none (as queues) |
| nats | connections | connection → stream (backlog, in/s, the largest pending) | consumers as groups (pending, trend), messages (peek), lag chart: the window of kafka, rabbitmq and rocketmq | none in this version |

The pages: [design-logs.md](design-logs.md) (elasticsearch and loki),
[design-checks.md](design-checks.md), [design-nats.md](design-nats.md),
[design-syslog.md](design-syslog.md), [design-gsc.md](design-gsc.md); kafka, rabbitmq and rocketmq
keep [design-queues.md](design-queues.md).

## 3. Order of building, and release

1. elasticsearch (Elasticsearch 8 and 9, OpenSearch 3 in docker).
2. loki (Loki 3 in docker), on the same window code.
3. checks (local HTTP and TLS servers; RDAP and WHOIS answered by pretend servers in tests, the
   real ones once at acceptance).
4. syslog (Windows here, the journal in WSL, the Mac), on the log window code.
5. nats (nats-server with JetStream in docker).
6. kafka, rabbitmq, rocketmq: queues split (its tests move with each engine), then queues 0.2.0.
7. gsc (a pretend Google in tests; the person's own key last, read only).

All nine are released in one batch after each passes its acceptance (three clean rounds), each with
its own release notes. Each is built for every release target before tagging (musl in docker,
Windows in its own shell), as the queues release taught.

## 4. Projects used

| Plugin | Uses | Why this one |
|---|---|---|
| elasticsearch | the REST API (`_cat/indices`, `_cluster/health`, `_search`) over ureq | plain JSON over HTTP; the official Rust client is alpha |
| loki | Loki's HTTP API (`labels`, `label/<name>/values`, `series`, `query_range`) over ureq | plain JSON over HTTP; no maintained Rust client |
| checks | ureq (HTTP), rustls + webpki-roots and x509-parser (the chain as served), psl (the registrable domain), RDAP over HTTP with IANA's bootstrap file, WHOIS on port 43 where a registry has no RDAP (`.cn`) | maintained crates for each part; the plugin writes only the glue |
| syslog | Windows' Event Log API (`wevtapi.dll`, through windows-sys), `journalctl`, `log` (each system's own), quick-xml for the event records' XML | the system's own reader knows its format and rights; `wevtutil` fails a query whole on one unreadable channel ([design-syslog.md](design-syslog.md)) |
| gsc | Google's REST API over ureq; ring (RS256) signs the service account's token, chrono-tz gives Google's day | the API is plain JSON; Google's own Rust clients are generated and heavy; jsonwebtoken 12 signs only with aws-lc-rs or `rsa` ([design-gsc.md](design-gsc.md) §3) |
| nats | async-nats (NATS's own Rust client, with JetStream) on a small tokio runtime, as the fourth engine of `ut-queuewin` | the client NATS maintains; it speaks the JetStream API the plugin needs |

The window code elasticsearch and loki share (the search form, the log and hits views, kept
searches, live) is written once, in a crate both use, so it is not two copies.

## 5. Decided

Taken as recommended (the person may change them before building ends):

1. HTTP checks and certificate and domain expiry are one plugin, `checks`.
2. Elasticsearch and OpenSearch are one plugin (one API); Loki is its own.
3. NATS shows JetStream only: core NATS keeps no messages, so it has no backlog to show.
4. The released `queues` is split now (the person chose it). How, decided at building:
   - The window (all of queues but `main`) moves to the library `ut-queuewin`. The three engines
     stay in it, each behind a cargo feature of its name (`kafka`, `rabbitmq`, `rocketmq`).
   - Each plugin is a `main` that names its product and turns on its one feature. Releases build
     one package at a time, so a plugin's build carries only its own client.
   - `queues` 0.2.0 turns all three on: it keeps working for whoever has it, and its status line
     says which plugin to install instead.
   - Why not each engine's file in its plugin: `queues` 0.2.0 would then need the three plugins
     as libraries. With features there is one copy of each engine and of the window.
   - A plugin of one engine has no engine field. It shows only its engine's fields and actions:
     SASL for Kafka; the virtual host and `P` for RabbitMQ; no TLS for RocketMQ (its client has
     none). The RabbitMQ plugin offers agents no peek tool: a peek there is always refused.
   - A connection kept by queues is not moved by itself: each plugin's README says how to add it
     again (its secrets are UnifyTerm's, named per plugin).
   - A plugin of one engine names its things in that engine's words: RabbitMQ's queues; NATS's
     streams, consumers, sequences and subjects. Neither shows partition columns.
5. NATS is the fourth engine of `ut-queuewin` (feature `nats`), not a window of its own: the
   batch's rule 1 (one kind of thing, one window). `queues` 0.2.0 does not get it: it is the old
   plugin's last release, and NATS was never in it. How the words map: design-nats.md §3.
6. Which texts are in the person's language (added in gsc's round 5): every sentence the plugin
   writes to tell the person what happened or what to do is in `words.rs`, in both languages,
   also in modules that talk to a server or the system (a backend gets its sentences as fields,
   as syslog's `EventLogs` does; gsc's `Google` and `Key` take `&Words`). What a server, a
   library or the system says is shown in its own words; so are a probe's technical results that
   sit beside them in one text, as a network tool prints them (checks' "connected", "no such
   host", "TLS: …"). Errors only a program sees (an unknown view or method) stay English.

Later, when the person asks: k8s (`kubectl`; testable here with kind in docker) and aliyun (the
`aliyun` CLI; ECS, CloudMonitor alarms, RDS; only the person's own account can check it).
