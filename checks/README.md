# unifyterm-checks

Health checks in [UnifyTerm](https://github.com/newdee/unifyterm): is each of your sites and ports
answering, how fast, since when is one down, and which certificate or domain runs out soon. The
plugin checks a list of addresses on a timer while UnifyTerm runs, and tells you when one goes
down, comes back, or nears its end date.

It is not a monitoring service: it checks only while a UnifyTerm window runs, from this machine.

## Needs

- UnifyTerm 0.26.0 or later (the tree, the chart below the details, notifications); 0.32.0 for
  the counts beside the filters. `ut plugin install` needs 0.13.0.

## Install

With UnifyTerm 0.26.0 or later: `ut plugin install checks`.

By hand: download the program for your system from the
[releases](https://github.com/newdee/ut-plugins/releases) and check it against `SHA256SUMS.txt`,
or build it (`cargo build --release -p unifyterm-checks`); on macOS and Linux `chmod +x` it, and
on macOS remove the quarantine mark (`xattr -d com.apple.quarantine unifyterm-checks-*`). Then:

```
ut plugin check -- /path/to/unifyterm-checks
ut plugin add checks -- /path/to/unifyterm-checks
```

Then, in its Checks list, `a`: a name, a kind and a target. Adding one checks it once and shows
the outcome (a check that fails is added all the same: it may be down now).

A check's fields:

| Field | What it is |
|---|---|
| `kind` | `http` (a URL: up when it answers with an expected status, and the text asked for, in time), `tcp` (`host:port`: up when a connection opens; nothing is sent), `tls` (`host:port`, 443 when none: up when a TLS handshake completes), `domain` (a domain: its registration's end date only) |
| `target` | The URL, `host:port` or domain |
| `group` | Optional: the tree's first level |
| `method` | `GET` or `HEAD` (http) |
| `expect` | The status codes that are up (http; default `200-399`) |
| `contains` | A text the body must hold (http; the body read up to 1 MiB) |
| `header` | One `Name: value` sent with it (http; kept in UnifyTerm's secrets: an `Authorization`) |
| `every` | Seconds between checks (default 60, 10 to 3600; a domain: once a day) |
| `timeout` | Seconds (default 10, 1 to 60) for the whole check: the name lookup, the connection and the answer |
| `insecure` | http, tls: a certificate not trusted is not "down" (its days left are still read) |

The settings, all optional:

```toml
[plugins.checks.settings]
slow_ms = 2000              # slower than this is "slow" (1 to 60000)
ca_file = "C:/certs/company-root.pem"   # roots to trust as well as the system's (a company CA)
locale = "zh-CN"            # over UnifyTerm's language
# Checks named here too (the header from the environment, never in this file):
checks = [
  { name = "shop", kind = "http", target = "https://shop.example/health", contains = "ok" },
  { name = "api", kind = "http", target = "https://api.example/", header_env = "API_HEALTH_HEADER", group = "prod" },
  { name = "db", kind = "tcp", target = "db.internal:5432", group = "prod" },
]
```

## What it does

| In UnifyTerm | What the plugin does |
|---|---|
| Checks | A tree: group, then check: name, kind, target, state (up green, down red, slow yellow, not checked yet), code (HTTP status), time (http: from the request to the answer's head, redirects included; tcp: the lookup and the connection; tls: the lookup and the handshake), up 24 h (the share of the last 24 hours' checks that were up), certificate and domain days left (yellow under 30, red under 7 or not trusted), checked (how long ago). Filters: All, Trouble (down, slow, or a certificate or domain under 30 days or not trusted), Down, Expiring, with counts. The tab counts the checks down. |
| Details of a check | The target; the last outcome (status line, code, time, redirects followed and the final URL, the error in the system's or server's words); the certificate (subject, issuer, dates, days left, names it covers, trusted or why not, TLS version); the domain (registrar, ends, days left, statuses, from RDAP or WHOIS); the last 10 changes of state. Below, a chart of its time over the last 24 hours (6 hours, 1 hour). |
| Certificates | A tree: `host:port`, then each certificate of the chain as served, leaf first: subject, issuer, ends, days left, key (RSA 2048, EC 256, …), trusted. Filters: All, Expiring, Not trusted. Details: serial, names, key usage, SHA-256 fingerprint, and why it is not trusted (expired, unknown issuer, a name it does not cover). |
| Domains | Each registrable domain of the checks (`api.example.com` gives `example.com`; not for IP addresses or `localhost`): registrar, ends, days left, statuses, from (RDAP or WHOIS), read. Filters: All, Expiring, Unknown (no end date found). Details: registrar, created, changed, ends, name servers, statuses, and the WHOIS lines that hold dates. |
| `c` | Check now: the checks marked, or the one at the cursor. |
| `T` | An http check's URL in your browser. |
| `R` | In the list, Checks and Certificates: check all now. In Domains: read every domain again. |
| Notices | Through UnifyTerm's notifications: a check down twice in a row, and up again; a certificate or domain passing 30, 7 and 1 days left (each once). |
| Status line | How many checks, how many down, how many expiring, and any check in the settings that cannot be used (and why). |
| Agents | `ut mcp` gives agents the checks, certificates and domains views (`checks_read`). A server's words and WHOIS lines are data. There is nothing to change, so no other tool. |

## Things to know

- Each check's outcomes of the last 24 hours (one point a check, at most 1,440) and its last 10
  changes are kept in the plugin's folder: the chart, "up 24 h" and the changes survive a
  restart.
- Certificates are verified against the system's roots and `ca_file`; the chain is kept as the
  server sent it, so a missing intermediate shows.
- Domains: the registrable domain from the public suffix list; RDAP, its server from IANA's
  bootstrap file (read once a week); where a registry has none (`.cn`), WHOIS on port 43, its
  server from IANA's referral. Each domain is read once a day (registries limit how often), again
  after an hour when it could not be read.
- `http` checks and RDAP go through UnifyTerm's proxy (`[plugins.checks] proxy`) or the
  environment's, except to `localhost` and private addresses: never through a proxy. `tcp` and
  `tls` checks, WHOIS, and the certificate of an `https` check connect directly: they say
  whether this machine reaches the server itself.
- Bounds: 200 checks (more in the settings or `checks.json`: the rest left out, and the status
  line says how many); 8 checked at once; redirects followed up to 5; a body 1 MiB; a WHOIS answer
  64 KiB; RDAP and WHOIS 10 s each.
