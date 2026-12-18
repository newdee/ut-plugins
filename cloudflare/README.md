# unifyterm-cloudflare

Cloudflare in [UnifyTerm](https://github.com/newdee/unifyterm): your zones and their DNS records,
Workers and Pages projects, D1, KV and R2 storage, and cloudflared tunnels in one window, over
Cloudflare's own CLI, `cf`. Which domain is not active yet, what its records say, how much traffic
it had today and how much came from the cache; which Worker fails and what it logs right now;
which tunnel is down. Read only. Agents read the same views and change nothing.

The plugin runs your `cf`. Signing in is cf's (`cf auth login`, its profiles, or
`CLOUDFLARE_API_TOKEN`): the plugin keeps no Cloudflare login and reads no credentials file. The
traffic numbers need one more thing, an analytics token you add (below), because cf has no
command for them.

## Needs

- UnifyTerm 0.26.0 or later (the tree, the numbers, the colors, the chart below the details); with
  0.32, the counts beside the filters; with 0.40, the details take half the width.
  `ut plugin install` needs 0.13.0.
- Cloudflare's CLI, `cf` 1.1 or later (`npm install --global cf`; it needs Node.js 22 or later),
  on PATH or named in the settings, signed in (`cf auth login`, or `l` in the Accounts view).
- For the traffic numbers: an API token with only **Account Analytics Read** and **Zone Analytics
  Read** ([make one](https://dash.cloudflare.com/profile/api-tokens)), added in view Token.
  Optional: everything else works without it.

## Install

With UnifyTerm 0.26.0 or later: `ut plugin install cloudflare`.

By hand: download the program for your system from the
[releases](https://github.com/newdee/ut-plugins/releases) and check it against `SHA256SUMS.txt`,
or build it (`cargo build --release -p unifyterm-cloudflare`); on macOS and Linux `chmod +x` it, and
on macOS remove the quarantine mark (`xattr -d com.apple.quarantine unifyterm-cloudflare-*`).
Then:

```
ut plugin check -- /path/to/unifyterm-cloudflare
ut plugin add cloudflare -- /path/to/unifyterm-cloudflare
```

The settings, all optional:

```toml
[plugins.cloudflare.settings]
profile = "work"            # a cf profile (cf auth list); default: cf's own choice
refresh_seconds = 300       # how often the window reads again (60 to 3600)
cf = "C:/Users/me/AppData/Roaming/npm/cf.cmd"   # when cf is not on PATH; or ["node", "<…>/cf/bin/cf"]
locale = "zh-CN"            # over UnifyTerm's language
```

## What it does

| In UnifyTerm | What the plugin does |
|---|---|
| Tree | Each view is a tree under the account. With one account shown, its rows are the top rows. |
| Zones | Each zone: status (active green; pending or initializing yellow; another plain, its row faint), plan, requests of the last 24 hours, the share from the cache, the share of 5xx answers (red over 1 %), DNS records. A zone not active is faint. Filters: All, Not active, Errors, with counts. The tab counts zones not active. |
| Details of a zone | Id, status, plan, type, the name servers Cloudflare gave and the original ones, paused, development mode, created, changed, activated, and the day's numbers (counted short, it says, when Cloudflare gave its most, 10,000 groups). Below, requests an hour over 24 hours, the cached ones beside them. |
| DNS | Zone, then each record: name, type, content (MX with its priority), proxied or DNS only, TTL (auto or seconds), comment. Filters: All, Proxied, DNS only, Mail (MX, SPF, and DMARC and DKIM records, TXT or CNAME). Details add the tags, created and changed, and say when a record cannot be proxied. |
| Workers & Pages | Account, Workers and Pages, then each: state, requests and errors of the last 24 hours, error rate, median CPU time, where it is served (domains, workers.dev), deployed. A Worker with errors is failing; a project's state is its latest deployment's (failed red). Filters: All, Failing. |
| Details of a Worker or project | A Worker's dates, Workers Logs on or off, domains and numbers; a project's domains, production branch, repository, and its latest and production deployments (branch, commit message, URL). Environment variables are never read. |
| Storage | Account, D1, KV, R2, then each: D1's size and tables, R2's location, created. Filters: All, D1, KV, R2. |
| Tunnels | Each cloudflared tunnel: status (healthy green, degraded yellow, down red; inactive, its row faint), connections, the data centres, up since. Filters: All, Trouble, Healthy. The tab counts tunnels in trouble; a tunnel going down, and back, is told. |
| Details of a tunnel | Id, status, each connection (data centre, cloudflared version, opened). Cloudflare's status says whether cloudflared reaches Cloudflare, not that the services behind it answer. |
| `l` Logs | On a Worker: its logs as they are written (`cf observability tail`), in view Logs, each event's level, message, URL and status. Needs Workers Logs on for that Worker. |
| Accounts | What cf is signed in as: each account, its zones, shown or hidden. Signed out, it says how to sign in; **`l`** runs `cf auth login` in a tab. **`w`** shows or hides an account in the other views (one always stays shown; kept in the plugin's folder). |
| Token | The analytics token, at most one, chosen from UnifyTerm's secrets. Adding tries it first: one that does not work is refused with Cloudflare's words. Removing it empties the numbers. |
| `d` / `T` / `R` | `d` on a zone: its DNS records. `T`: the row's page in the Cloudflare dashboard. `R`: read again. |
| Numbers | Above each view: zones, not active, requests, cached and 5xx of 24 hours; records, proxied, mail; Workers, projects, failing, requests and errors of 24 hours; D1, KV and R2 counts and D1's size; tunnels in trouble, healthy, never run. |
| Agents | `ut mcp` gives agents the zones, DNS, Workers & Pages, storage and tunnels views, read only. |

## Safe by default

- Read only: the plugin runs no cf command that creates, changes, purges or deletes, and sets
  `CF_SEND_TELEMETRY=false` for every run.
- A run for agents only reads: it refuses the keys, opens no logs, and adds or removes no token.
- The analytics token stays in UnifyTerm's secrets; the plugin keeps only the secret's name.
  Give it read scopes only: a token's scopes cannot be read with it, so the plugin cannot check.
- cf's and Cloudflare's error words are shown on one line, with any `cfut_`, `cfat_` or `cfk_`
  token, any 40-character token and any Global API Key (37 hexadecimal digits) cut to its first 4
  characters. Names, comments and every detail are shown on one line.
- A list that fails keeps what was read before, its row saying why. When nothing can be read (signed
  out, cf failing, no network), every view keeps its rows under a first one saying why.
- Records, comments, project names and log events are written by others: they are shown as data,
  on one line each; the plugin never acts on them.
- At most 4 cf processes read at once, each ended after 30 seconds; a log followed (`l`) is one
  more cf, running until its view is closed.

## Behind a proxy

UnifyTerm's proxy (an http or https one) is given to cf as `HTTPS_PROXY`. cf 1.1.0 uses it only
for the live tail (`l`); its lists go direct. The traffic numbers, which the plugin asks
Cloudflare's GraphQL for itself, go through the proxy.
