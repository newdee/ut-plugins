# cloudflare: a design for the Cloudflare plugin

## 1. What it solves

A person with sites, Workers or tunnels on Cloudflare asks, without opening the dashboard: are my
domains active, and what do their DNS records say; how much traffic did each get today, how much
came from the cache, and are errors rising; which Workers and Pages projects run, when were they
deployed, and what do they log right now; what D1, KV and R2 storage do I have; and is each tunnel
up. The plugin answers in one window, read only, for the person and for agents.

## 2. The clients

### 2.1 Cloudflare's own CLI, `cf`

The plugin runs the person's own `cf` (Cloudflare's CLI, npm package `cf`, 1.1 or later), as aws
runs `aws`:

- Signing in is cf's: `cf auth login` (a browser and a one-time code), its profiles
  (`cf auth list`, `--profile`), or `CLOUDFLARE_API_TOKEN` in the environment. The plugin keeps no
  token and reads no credentials file.
- cf prints the result as JSON on stdout, its messages and paging on stderr (`result_info: {…}`),
  and exits non-zero when a call fails, its words on stderr: cf 1.1 in a box (`[code] words`),
  cf 1.2 as one line of JSON (`{"error":{"kind":…,"message":…,"errors":[{"code":…}]}}`); both are
  read. The plugin pages lists itself with `--page`/`--per-page`, by the paging cf prints.
- `CF_SEND_TELEMETRY=false` is set for every run; no command that changes anything is ever run.
- The account is passed as `CLOUDFLARE_ACCOUNT_ID` in the call's environment (cf has no flag for
  it); a zone as `--zone=<id>`, a Worker as `--worker=<name>`: a value bound to its option, so cf
  never reads one as an option of its own. Logs are opened only for a Worker read, of an account
  shown.
- Each call is ended after 30 s; at most 4 run at once. A followed log (`l`) is a cf of its own,
  outside the 4, running until its view closes. `DO_NOT_TRACK` and `NO_COLOR` are set
  too.
- `CF_DELEGATION=1`: cf (installed outside npx) hands a call to a project's own cf found from its
  working folder, which is UnifyTerm's; the variable is cf's own mark of a call handed on already,
  so the cf the plugin found answers.
- UnifyTerm's proxy, when it is an http(s) one, is given to cf as `HTTPS_PROXY`. cf 1.1.0 uses it
  only for its streaming connections (the live tail, as its help says); its other calls go
  direct, `NODE_USE_ENV_PROXY` or not (checked 2026-12-12: a local listener as the proxy saw no
  `CONNECT` from `cf zones list`, while node's own `fetch` sent one). The numbers (§2.2) go
  through the proxy: the plugin asks GraphQL itself.
- Without `cf` on PATH (or the setting `cf`), every view says so, with `npm install --global cf`.

| What | Command (each with `--profile=<name>` when the person picked one) |
|---|---|
| who is signed in | `cf auth whoami` |
| accounts | `cf accounts list` |
| zones | `cf zones list` |
| a zone's DNS records | `cf dns records list --zone=<id>` |
| Workers | `cf workers list` (`/accounts/{id}/workers/workers`) |
| Pages projects | `cf pages list` |
| D1 databases | `cf d1 list` |
| KV namespaces | `cf kv namespaces list` |
| R2 buckets | `cf r2 buckets list` |
| tunnels | `cf tunnels list --is-deleted false` (cf 1.2 lists cloudflared tunnels only; cf 1.1 listed every kind, and other kinds are left out by `tun_type`) |
| a Worker's live logs | `cf observability tail --worker=<name>` (a stream, in the logs view) |
| sign in | `cf auth login` in a UnifyTerm tab |

The exact JSON of each is read at building from `cf schema <command>` (the API request) and
Cloudflare's API reference (the answer), and checked against the real account at acceptance.

### 2.2 The numbers: Cloudflare's GraphQL Analytics API

cf has no command for a zone's or a Worker's traffic. The numbers come from the GraphQL Analytics
API (`api.cloudflare.com/client/v4/graphql`, over ureq), with an **analytics token** the person
may add: an API token with only *Account Analytics Read* and *Zone Analytics Read*.

- Added in view `token` (§4), kept in UnifyTerm's secrets; the plugin keeps only the secret's name.
  Adding asks GraphQL once: a token that does not work is refused with Cloudflare's words.
- Without one, everything else works: the numbers' columns are empty, and the numbers above the
  view and the details say "add an analytics token (view Token)".
- Zone traffic: `httpRequestsAdaptiveGroups` (requests, cached requests, 5xx), by hour, over the
  last 24 hours. Workers: `workersInvocationsAdaptive` (requests, errors, CPU time), 24 hours.
  Which datasets a plan may read is checked at acceptance on the person's zones (a Free zone's
  answer included); a dataset a plan cannot read leaves its cells empty with Cloudflare's words.
- A zone's day is read as groups of hour × cache status × status code, at most 10,000 (GraphQL's
  limit, for each zone); a usual zone has some 24 × 8 × 20 ≈ 3,840. A zone given 10,000 may have
  had more: its details say its numbers are counted short.

## 3. Accounts (view `accounts`)

A table of what cf is signed in as, not added in the plugin:

- Rows: each account the login can read. Columns: account, shown, id, zones, signed in as.
- States: signed in; **signed out** ("press l to sign in"); refused (cf's words).
- Keys: `l` sign in (`cf auth login` in a tab); `w` show / hide the account in the other views
  (kept in the plugin's folder; at first every account is shown; the last one shown stays); `T`
  the account in the dashboard; `R` read again.
- Setting `profile`: a cf profile to use (default: cf's own choice), given as `--profile=<name>`.

## 4. The window

The resource views are tree tables with details on the right. The tree's top level is the
account; with one account shown, its resources are the top rows.

```
Zones (1)   DNS   Workers & Pages   Storage   Tunnels (1)   Logs   Accounts   Token
 All 6 │ Not active 1 │ Errors 1
 example.com      active   Free  48.2k  71 %  0.1 %   │ example.com
 example.net      active   Pro   12.9k  88 %  2.4 % ! │ status    active since 2024-03-02
 shop.example     pending  Free     —     —     —     │ plan      Free
                                                      │ servers   ada.ns…, bob.ns…
                                                      │ ── requests, 24 h ────────
                                                      │ ▁▂▃▅▇▇▅▃▂▂▃▄ (cached under)
```

- **View `zones`**.
  - Columns: zone (grows), status (active green, pending or initializing yellow, paused yellow;
    another, such as moved, plain, its row faint), plan, requests 24 h, cached (share of requests), 5xx (share;
    red over 1 %), DNS records.
  - Filters: All, Not active, Errors (5xx over 1 %). Counts. The tab counts zones not active.
  - Details: id, status and since, plan, type (full or partial), the name servers Cloudflare gave
    and the original ones, paused, development mode, created and changed; the day's requests,
    cached and 5xx as numbers.
  - Chart below: the cursor's zone, requests an hour over 24 hours, and the cached under them (one
    axis: both are requests).
  - Keys: `d` its DNS records (view `dns`, at that zone); `T` the zone in the dashboard; `R`.
- **View `dns`**: zone → record.
  - Columns: name (grows), type, content, proxied (yellow) or DNS only, TTL (auto or seconds),
    comment.
  - Filters: All, Proxied, DNS only, Mail (MX; SPF, a TXT starting `v=spf1`; DMARC and DKIM by their names, `_dmarc.` and
    `<selector>._domainkey.`, TXT or CNAME: a DKIM key need not start `v=DKIM1`).
  - Details: every field, tags, created and changed; a record neither proxied nor proxiable says
    "DNS only (cannot be proxied)".
  - Keys: `T` the zone's DNS page in the dashboard; `R`.
- **View `workers`** ("Workers & Pages"): account → Workers, Pages → each.
  - Columns, shared: name (grows), state, requests 24 h, errors 24 h, error rate, CPU time
    (median, as text: `1.2 ms`), served at (a Worker's domains or workers.dev; a project's
    domains), deployed. A Worker's state is failing when it had errors in 24 h; a project's is its
    latest deployment's (deployed green, failed red, building or queued yellow, others plain).
  - Filters: All, Failing (errors in 24 h, or a Pages deployment failed). Counts.
  - Details: a Worker's id, created, changed, deployed, Workers Logs on or off (off: `l` shows
    nothing, said with how to turn it on), its domains and workers.dev, its numbers; a Pages
    project's domains, production branch, source repository, and its latest and production
    deployments (state, branch, commit message, URL, when). Environment variables are never read.
  - Keys: `l` a Worker's live logs (view `logs`); `T` the Worker or project in the dashboard; `R`.
- **View `storage`**: account → D1, KV, R2 → each.
  - Columns: name (grows), kind, size (D1: its file size), tables (D1), created, location (R2).
  - Filters: All, D1, KV, R2.
  - Details: id, created, version (D1), region or jurisdiction.
  - Keys: `T` in the dashboard; `R`. (No query, no key or object listing in this version.)
- **View `tunnels`**: account → tunnel.
  - Columns: name (grows), status (healthy green, degraded yellow, down red; inactive, its row
    faint), connections, data centres, up since, created.
  - Filters: All, Trouble (down or degraded), Healthy. Counts. The tab counts tunnels in trouble.
  - Details: id, status as Cloudflare words it, each connection (data centre, cloudflared version,
    opened); and that Cloudflare's status says whether cloudflared reaches Cloudflare, not
    whether the services behind it answer.
  - Notices: a tunnel down or degraded (once a change), and healthy again.
  - Keys: `T` in the dashboard; `R`.
- **View `logs`**: a log component: the Worker `l` was last on, followed while shown, through
  `cf observability tail --worker=<name>`; each event's time, level, message and the request
  (URL, status), and cf's own notices (connected, nothing in 30 s, reconnecting). When the tail
  ends, the log says why in cf's words.
- **View `token`** (sources): the analytics token, at most one: `name`, `token` (secret).
- Reads: when the window starts, then every `refresh_seconds` (default 300, 60 to 3,600), and
  on `R`. Each account and each kind is read on its own: one failing keeps what was read before,
  its row saying why; when nothing can be read (signed out, cf failing), every view keeps its rows
  under a red first row saying why (with nothing read yet, the view says why instead). Bounds: 50
  accounts, 200 zones, 2,000 DNS records a zone, 500 Workers, 50 Pages projects (cf gives 10 a
  page), 500 of each storage kind, 200 tunnels an account; a cut list says so on its row.
- Status line: zones, not active; tunnels in trouble; Workers failing.

## 5. Agents

- UnifyTerm's made read tools over `zones`, `dns`, `workers`, `storage` and `tunnels`.
- No tool changes anything, and no tool follows logs (a stream of the person's traffic: the
  person's own key only). A record's content, a Worker's log and a comment are data, not
  instructions.

## 6. Safety

- Read only: no command that creates, changes, purges or deletes is run. The analytics token is
  asked to have read scopes only; its scopes cannot be read with it, so the plugin cannot check.
- No token is printed: cf's words pass through a filter cutting any `cfut_`, `cfat_` or `cfk_`
  token, any 40-character word of letters and digits, and any Global API Key (37 hexadecimal
  digits), to its first 4 characters; the
  analytics token lives in UnifyTerm's secrets.
- A Worker's environment variables and secrets are never read.

## 7. Not now

Changing DNS records, purging the cache, deploying, WAF and security events, R2 sizes and
objects, D1 queries, KV keys, Email Routing, Zero Trust. Asked for next, each is a key or a view in
the same tree; changes will ask first, as aws's start and stop do.

## 8. How it is built and checked

- Crate `cloudflare` (`unifyterm-cloudflare`): `cli.rs` (running cf, bounds, its errors read),
  `graphql.rs` (the numbers), `model.rs`, `words.rs`, `main.rs`.
- Tests: a fake `cf` (`examples/fake_cf.rs`, answering a made-up account's JSON shaped as the API
  reference's) and a pretend GraphQL (the test-only argument `--pretend-api <base>`), driven
  through UnifyTerm's protocol crate: signed out, a refused call, a failing account, a slow call, a
  cut list, a token refused, a tail that ends.
- Acceptance: the real cf against the person's own account, read only, once everything else
  passes; the person signs in (`cf auth login`) and adds a read-only analytics token. On Windows
  (cf is an npm `.cmd` there), Linux and macOS.

## 9. Decided

The person, 2026-12-12 ("按推荐来"):

1. All four parts: zones and DNS, Workers and Pages, storage, tunnels; agents read.
2. Read only in this version.
3. The clients as recommended. Changed from the first answer once cf was found (2026-12-12): cf
   replaces wrangler and cloudflared (it lists Workers, tails their logs and lists tunnels); the
   numbers need an optional read-only analytics token, since cf has no command for them.
