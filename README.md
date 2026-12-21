# ut-plugins: UnifyTerm plugins

This repository holds plugins written for [UnifyTerm](https://github.com/newdee/unifyterm). It is
mainly UnifyTerm's own plugin collection. The name follows UnifyTerm's command, `ut`
(`ut plugin add …`).

Each plugin is a program of its own that speaks UnifyTerm's plugin protocol (JSON-RPC 2.0 on
standard input and output). Each plugin has a folder of its own and is released under its own
tags (`feishu-v0.1.0`).

| Plugin | What it shows |
|---|---|
| [feishu](feishu/) | Feishu (Lark) chats and calendar, through lark-cli |
| [github](github/) | GitHub notifications, pull requests and issues, and your pull requests' checks, through gh; the workflow runs of your repositories as a table, the failed first (UnifyTerm 0.15); a run's jobs and steps as a timeline (0.26) |
| [rss](rss/) | RSS, Atom and JSON feeds, read as text |
| [ics](ics/) | Calendars published as ICS links (Google, Outlook, iCloud) |
| [docker](docker/) | Docker containers as a table, their logs, a shell in a tab (UnifyTerm 0.15); their CPU and memory as charts (0.16) |
| [git](git/) | The Git repositories under your folders, those with work left in them first, their branches and their changes as a diff, through git (UnifyTerm 0.15; the branches and numbers 0.25) |
| [tailscale](tailscale/) | The machines of your tailnet as a table, online or offline, direct or through a relay, and a note when one goes online or offline; ping, SSH in a tab, through tailscale (UnifyTerm 0.15; the numbers 0.25) |
| [mcp](mcp/) | The MCP servers of your agents (Claude Code, Codex, Cursor, …) and your own in one table: which agents have each, whether it answers, its tools and what it says it does; agents read the same through two tools (UnifyTerm 0.15; your own servers 0.21), and call the tools of servers you open to them, asking you before a tool that may change things (0.30) |
| [discovery](discovery/) | The services of your Nacos registries (3.x and 2.x) with their instances under them, and for gRPC instances whether each really serves and what methods it has, asked through grpcurl; agents read the same through two tools (UnifyTerm 0.15; registries added in the window 0.21; the tree and numbers 0.25) |
| [ssh](ssh/) | The hosts of your ~/.ssh/config grouped by file, whether each answers (its SSH banner), connections in UnifyTerm tabs, the tunnels your config declares started and stopped from the window, and your keys with which the agent holds; agents read the hosts and tunnels; your SSH files are never written (UnifyTerm 0.15; the tree and numbers 0.25) |
| [db](db/) | PostgreSQL, MySQL and SQLite: browse schemas, preview tables a page at a time, run statements, keep a history; read-only by default at the server; agents query, and change data only when you turn writes on and say yes to each statement (UnifyTerm 0.30; the tree and numbers 0.25) |
| [files](files/) | Your folders run with the keys, each file's text beside the list, a folder edited as text and synced (as mini.files), copies, moves and the trash for many files at once, a terminal or an editor where you are; agents read the folder you show and the files you give them (UnifyTerm 0.30; the number of rows beside each filter 0.32) |
| [temporal](temporal/) | Temporal workflows, running and failed or timed out in the last 7 days, with counts; why one is stuck (its pending activity, attempt and last failure); its history as a timeline; task queues with no worker; signal, cancel and terminate when you turn writes on and confirm each; agents read, and signal or cancel only after your yes; through the temporal CLI (UnifyTerm 0.30; the number of rows beside each filter 0.32) |
| [procs](procs/) | The machine's processes as a table, the busiest first (UnifyTerm 0.15); the CPU, memory, network and disks as charts (0.16); the TCP connections and the listening ports with their processes; the processes as a tree under the machine's numbers (0.25) |
| [updates](updates/) | What is out of date across your package managers (winget, scoop, choco, brew, apt, dnf, npm, cargo, rustup), by manager: upgrade one package or all of a manager in a UnifyTerm tab, hold one here; agents read the list and upgrade nothing (UnifyTerm 0.15; agents read it 0.22; the tree 0.25) |
| [queues](queues/) | Its last release (0.2.0): Kafka, RabbitMQ and RocketMQ in one window, as before; install kafka, rabbitmq or rocketmq instead, each its own plugin |
| [kafka](kafka/) | Kafka topics with their backlog, consumer groups and how far behind they are (a chart of the last hour), the last messages of a topic read without a group or a commit; agents read the lag and, when you allow it, peek; nothing is produced or changed (UnifyTerm 0.30; the counts beside the filters 0.32) |
| [rabbitmq](rabbitmq/) | RabbitMQ queues by virtual host with their backlog (ready and unacknowledged) and rates, their consumers, and the next messages of a queue when you confirm it, through the management API; agents read the backlog (UnifyTerm 0.21; agents 0.22) |
| [rocketmq](rocketmq/) | RocketMQ topics with their backlog, consumer groups and how far behind they are (a chart of the last hour), the last messages of a topic read by offset without a group; agents read the lag and, when you allow it, peek (UnifyTerm 0.30; the counts beside the filters 0.32) |
| [nats](nats/) | NATS JetStream streams with their backlog, consumers and how far behind they are (a chart of the last hour), the last messages of a stream read by sequence without a consumer; agents read the lag and, when you allow it, peek (UnifyTerm 0.30; the counts beside the filters 0.32) |
| [syslog](syslog/) | This machine's own logs, the same on every system (Windows' event logs, Linux's journal, macOS's unified log): the sources with their errors and warnings, the errors grouped by message, the log with the volume of its errors over it; read only; agents read the sources and errors, and its lines after you say yes (UnifyTerm 0.26; agents ask you 0.30) |
| [elasticsearch](elasticsearch/) | Log search in Elasticsearch and OpenSearch: indices and data streams with their health, a search drawn as a log with the volume of its errors and warnings, its hits as a table, the lines around one, searches kept, a search followed live; read only; agents search after you say yes (UnifyTerm 0.26; agents ask you 0.30) |
| [loki](loki/) | Log search in Grafana Loki: labels and their values, a LogQL search drawn as a log with the volume of its errors and warnings, its lines as a table, the lines around one, searches kept, a search followed live; read only; agents search after you say yes (UnifyTerm 0.26; agents ask you 0.30) |
| [checks](checks/) | Health checks of your sites and ports (http, tcp, tls) on a timer while UnifyTerm runs: up, down or slow, how fast, up over 24 hours with a chart; the certificates and domains, and the days each has left; a notice when one goes down, comes back or nears its end; agents read (UnifyTerm 0.26; the counts beside the filters 0.32) |
| [gsc](gsc/) | Google Search Console, read only: each site's clicks, impressions, CTR and position against the period before, its searches, pages and sitemaps, and whether a page is indexed; agents read the same and run performance queries (UnifyTerm 0.40) |
| [jobs](jobs/) | Your XXL-Job admins (3.x and 2.x): executors and their jobs with schedule, state, last and next run; the runs of the last day with their trigger message and log; run a job once with a parameter after you confirm; agents read, and run a job only after your yes (UnifyTerm 0.30; the runs of one job 0.26; the counts beside the filters 0.32) |
| [aws](aws/) | Your AWS over your own AWS CLI profiles: EC2 machines with their state, status checks and CPU; CloudWatch alarms, ringing first; Lambda functions with their errors and logs as they come; start, stop or reboot a machine and a Session Manager shell after you confirm; SSO sign-in in a tab; agents read and change nothing (UnifyTerm 0.26; the counts beside the filters 0.32; the details half the width 0.40) |
| [cloudflare](cloudflare/) | Your Cloudflare over its own cf CLI, read only: zones with their status and the day's requests, cache share and 5xx with an hourly chart; DNS records; Workers with their errors and live logs, Pages deployments; D1, KV and R2; cloudflared tunnels, told when one goes down; sign-in through cf in a tab; the numbers with an optional analytics token; agents read and change nothing (UnifyTerm 0.26; the counts beside the filters 0.32; the details half the width 0.40) |
| [telegram](telegram/) | Telegram with your own account: your chats, the unread ones, people, groups, channels and archived ones; a chat's messages with quotes and media lines, a photo or file previewed; replies you write and send yourself; sign in once with a code, the session kept by UnifyTerm; agents read after you say yes, once a run, and leave drafts (UnifyTerm 0.22; agents 0.30; a photo or file previewed 0.40) |

[`kit/`](kit/) is what the plugins share (the protocol's loop, running a program, fetching a web
address, a chart's points over time); it is not a plugin.

The protocol is in UnifyTerm: [`docs/plan-plugins.md`](https://github.com/newdee/unifyterm/blob/main/docs/plan-plugins.md),
and its crate `crates/plugin` for the exact fields.

## Install

This repository is UnifyTerm's default plugin source. UnifyTerm 0.13.0 or later installs a plugin
by its name and checks the program's SHA-256 first:

```
ut plugin search
ut plugin install feishu
```

The source is [`plugins.json`](plugins.json): each plugin's newest version, and for each system
the address of one program to run as it is, with its SHA-256. Each release also has the programs
and a `SHA256SUMS.txt`, for an install by hand (each plugin's README says how). Each entry's title
and description are also in Chinese (`translations`, shown by UnifyTerm 0.31 and later in the
language it shows; an older one passes over them).

## Releasing a plugin

1. Set the version in the plugin's `Cargo.toml` and write its notes in
   `<plugin>/docs/release-<version>.md`. If the plugin's title or description changed, change
   them in Chinese too (`[package.metadata.ut-plugin.translations.zh]`, beside the English).
2. Run `cargo xtask check --tag <plugin>-v<version>` (it refuses a plugin without its Chinese
   title and description).
3. Push the tag `<plugin>-v<version>`.

The `Release` workflow then runs the tests on Windows, macOS and Linux, builds the programs
(Windows x64, macOS on Apple silicon and Intel, Linux x64), makes the GitHub Release with those
notes, and commits the plugin's new entry in `plugins.json` to `main` (`cargo xtask catalog`).

`cargo xtask translations` puts every plugin's translations into `plugins.json` and changes
nothing else: for a changed translation without a release.

## License

MITNC-1.0. See [LICENSE](LICENSE).
