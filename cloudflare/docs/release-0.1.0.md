The Cloudflare plugin for [UnifyTerm](https://github.com/newdee/unifyterm), 0.1.0: your zones and DNS records, Workers and Pages, D1, KV and R2, and cloudflared tunnels in one window, over Cloudflare's own CLI, `cf`. Read only. New.

## What it does

- **Zones**: status, plan, and with an analytics token, the requests of the last 24 hours, the share from the cache and the share of 5xx answers (red over 1 %). A zone not active is faint; the tab counts them. Filters: All, Not active, Errors, with counts. Details: name servers (Cloudflare's and the original ones), type, paused, development mode, dates, the day's numbers (saying when they are counted short: Cloudflare gives at most 10,000 groups a zone); below, requests an hour over 24 hours with the cached ones. **`d`** opens the zone's DNS records.
- **DNS**: each zone's records: type, content (MX with its priority), proxied or DNS only (and whether it can be proxied at all), TTL, comment, tags. Filters: All, Proxied, DNS only, Mail (MX, SPF, and DMARC and DKIM records, TXT or CNAME).
- **Workers & Pages**: Workers with their requests, errors, error rate and median CPU time of the last 24 hours, where they are served, when deployed; Pages projects with their latest deployment's state (failed red), branch and commit message. Filters: All, Failing. **`l`** on a Worker follows its logs as they are written (`cf observability tail`), with each event's level.
- **Storage**: D1 databases (size, tables), KV namespaces and R2 buckets (location). Filters: All, D1, KV, R2.
- **Tunnels**: each cloudflared tunnel's status (healthy, degraded, down, inactive), connections and data centres. The tab counts tunnels in trouble; a tunnel going down, and coming back, is told.
- **Accounts**: what cf is signed in as. Signed out, it says so, and **`l`** runs `cf auth login` in a tab. **`w`** shows or hides an account in the other views; one always stays shown.
- **Token**: the analytics token for the numbers, chosen from UnifyTerm's secrets. It is tried before it is kept; Cloudflare's words say why one is refused.
- **`T`**: the row's page in the Cloudflare dashboard. **`R`**: read again.
- **Agents**: the zones, DNS, Workers & Pages, storage and tunnels views. Agents change nothing.

## Things to know

- Signing in is cf's: the plugin keeps no Cloudflare login and reads no credentials file. It keeps only the analytics token's secret name and the accounts hidden.
- Nothing is changed: no cf command that creates, changes, purges or deletes is run. Telemetry is off for every cf run (`CF_SEND_TELEMETRY=false`).
- The traffic numbers come from Cloudflare's GraphQL Analytics API, since cf has no command for them. Give the token *Account Analytics Read* and *Zone Analytics Read* only.
- Behind a proxy: UnifyTerm's http(s) proxy is given to cf as `HTTPS_PROXY`, but cf 1.1.0 uses it only for following logs; its other calls go direct. The traffic numbers, which the plugin asks for itself, go through the proxy.
- A list that fails keeps what was read before, its row saying why in Cloudflare's words, with any token cut. When nothing can be read (signed out, cf failing, no network), every view keeps its rows under a first row saying why.
- At most 4 cf processes read at once, each ended after 30 seconds; a log followed is one more, until its view closes. Bounds: 50 accounts, 200 zones, 2,000 records a zone, 500 Workers, 50 Pages projects, 500 of each storage kind, 200 tunnels an account; a cut list says so.
- An account that never turned R2 on shows no buckets, not an error.
- Checked with a real Cloudflare account and cf 1.2.0 (read scopes only), and with the real cf 1.1.0 and 1.2.0 against a made-up Cloudflare API; the plugin's tests run on Windows, Linux and macOS. Not checked on a real account: the traffic numbers and a Worker's live log with events.

## Needs

- UnifyTerm 0.26.0 or later; 0.32.0 for the counts beside the filters, 0.40.0 for the details at half the width.
- Cloudflare's CLI, `cf` 1.1 or later (`npm install --global cf`, with Node.js 22 or later), signed in.

## Install

With UnifyTerm 0.26.0 or later: `ut plugin install cloudflare`.

By hand: download the program for your system and check it against `SHA256SUMS.txt`. On macOS and Linux, make it runnable (`chmod +x`); on macOS, remove the quarantine mark first: `xattr -d com.apple.quarantine <the program>`. Then:

```
ut plugin check -- /path/to/unifyterm-cloudflare-0.1.0-<target>
ut plugin add cloudflare -- /path/to/unifyterm-cloudflare-0.1.0-<target>
```

Acceptance record: [`docs/acceptance-cloudflare-0.1.0.md`](https://github.com/newdee/ut-plugins/blob/cloudflare-v0.1.0/docs/acceptance-cloudflare-0.1.0.md).
