# checks: a design for the health checks plugin

## 1. What it solves

A person who runs services asks: is each of my sites and ports answering, how fast, since when is
one down, and which certificate or domain runs out soon. Today a forgotten certificate or domain
takes a site down without warning. The plugin checks a list of addresses on a timer while UnifyTerm
runs, and says when one goes down, comes back, or nears its end date.

It is not a monitoring service: it checks only while a UnifyTerm window runs, from this machine.

## 2. Words

- A **check**: one address checked one way, on a timer. Kinds:
  - `http`: a URL (`https://` or `http://`); up when it answers with an expected status (and, if
    asked, a text in its body) within the timeout.
  - `tcp`: `host:port`; up when a connection opens.
  - `tls`: `host:port` (443 when no port is written); a TLS handshake (SMTP 465, a database's TLS port): up when it completes;
    its certificate is read.
  - `domain`: a domain only; its registration's end date.
- **Days left**: of a certificate, until its `notAfter`; of a domain, until its registration ends.
  Every `https` and `tls` check reads its certificate; every check whose host is a name (not an IP
  address, not `localhost`) gives its registrable domain (`api.example.com` → `example.com`).

## 3. Checks (sources view `list`, titled Checks)

Fields: `name`, `kind` (http, tcp, tls, domain), `target`, `group` (optional; the tree's first
level), `method` (GET or HEAD; http), `expect` (status codes, default `200-399`; http), `contains`
(a text the body must hold; http), `header` (one `Name: value` sent with it, a secret: an
`Authorization`), `every` (seconds, default 60, 10 to 3600; domain: once a day), `timeout`
(seconds, default 10, 1 to 60; the whole check: the name lookup, the connection, the answer), `insecure` (http, tls: a certificate not trusted is not "down";
days left are still read). The setting `checks` may name them too (`header_env` for the header);
`checks.json` keeps those added here. Adding one checks it once and shows the outcome (a check
that fails is added: it may be down now).

Settings: `checks`; `slow_ms` (default 2,000); `ca_file` (a PEM file of roots to trust as well: a
company's own CA); `rdap_bootstrap` and `whois_server` (where domains are looked up; IANA's by
default, changed only by tests and by people behind a mirror).

## 4. The window

- **View `checks`**: a tree table with details and a chart below.
  - Rows: group → check; checks without a group are top rows.
  - Columns: name (grows), kind, target, state (up green, down red, slow yellow: slower than
    `slow_ms`, default 2,000; not checked yet), code (HTTP status), time (the server's: http from the request to
    its answer's head, redirects included; tcp from the lookup to the connection; tls from the
    lookup to the handshake's end; never the plugin's own setup, such as reading the roots), up 24 h (the
    share of the last 24 hours' checks that were up), cert (days left: yellow under 30, red under
    7 or not trusted), domain (days left, the same colors), checked (how long ago).
  - Filters: All, Trouble (down, slow, cert or domain under 30 days or not trusted), Down,
    Expiring. Counts. The tab's count: checks down.
  - Details: the target; the last outcome (status line, code, time, redirects followed and the
    final URL, the error in the system's or server's words); the certificate (subject, issuer, not
    before, not after, days left, names it covers, trusted or why not, TLS version); the domain
    (registrar, ends, days left, statuses, read from RDAP or WHOIS, when); the last 10 changes of
    state (down at, up at, for how long). A check down at its first run counts as a change: down
    since then.
  - Chart: the cursor's check's time over the last 24 hours (one point a check; red marks where
    it was down).
  - Keys: `c` check now (the marked checks, else the cursor's); `T` the URL in the browser (http);
    `R` check all now (also in the list and `certificates`; in `domains`, `R` reads the domains).
- **View `certificates`**: a tree table with details: `host:port` → each certificate of the chain
  as served (leaf first).
  - Columns: subject (common name), issuer, ends, days left, key (RSA 2048, EC 256…), trusted.
  - Filters: All, Expiring (under 30 days), Not trusted. Counts.
  - Details: every field (serial, names it covers, key usage, SHA-256 fingerprint), why it is not
    trusted when it is not (expired, unknown issuer, a name it does not cover).
- **View `domains`**: a table with details: each registrable domain of the checks.
  - Columns: domain, registrar, ends, days left, statuses, from (RDAP or WHOIS), read.
  - Filters: All, Expiring (under 30 days), Unknown (no end date found). Counts.
  - Details: registrar, created, changed, ends, name servers, statuses, and the WHOIS lines that
    hold dates (as data).
  - Read once a day a domain (registries limit how often), again after an hour when it could not
    be read, and on `R` in this view.
- **Notices**: when a check is down twice in a row, and when it is up again; when a certificate
  or domain passes 30, 7 and 1 days left (each once). Through UnifyTerm's notifications.
- Kept: each check's outcomes of the last 24 hours (one point a check, at most 1,440) and its last
  10 changes, in the plugin's folder, so the chart, "up 24 h" and the changes survive a restart.
- Status line: how many checks, down, expiring, and each check of the settings that cannot be
  used, with why.

## 5. Agents

- Made read tools over `checks`, `certificates` and `domains`. Nothing to change, so no other tool.
  A server's words and WHOIS lines are data.

## 6. Clients

- HTTP: ureq (as the kit's fetcher, rustls), the check's method, its header, no body sent;
  redirects followed up to 5; the body read up to 1 MiB, only for `contains`. Through UnifyTerm's
  proxy like the other plugins, except to `localhost` and private addresses (never through a
  proxy, UnifyTerm's or the environment's).
- TLS: rustls (ring), with a verifier that keeps the chain as served and then verifies it against
  the system's roots (rustls-native-certs) and `ca_file`; webpki-roots only when the system gives
  none. HTTP trusts the same roots. x509-parser reads each certificate.
- TCP: a connection opened and closed; nothing sent. TCP, TLS (and an `https` check's
  certificate), and WHOIS connect directly, never through a proxy: they say whether this machine
  reaches the server itself.
- Domains: psl (the public suffix list) gives the registrable domain; RDAP over HTTP, its server
  from IANA's bootstrap file (`data.iana.org/rdap/dns.json`, read once a week); where a registry
  has none (`.cn`), WHOIS on port 43, its server from IANA's (`whois.iana.org`) referral, its end
  date from the known lines (`Expiration Time`, `Registry Expiry Date`, `Expiry Date`, `paid-till`).

## 7. Bounds

200 checks (more named in the settings or kept: the rest left out, the status line says how
many); 8 checked at once; a check's timeout at most 60 s; a body 1 MiB; a WHOIS answer
64 KiB; RDAP and WHOIS 10 s each and once a day a domain; the chart keeps 24 hours.

## 8. How it is built and checked

- Crate `checks` (`unifyterm-checks`): `model.rs` (a check and its fields), `probe.rs` (HTTP, TCP,
  TLS runs), `tls.rs`, `domains.rs` (RDAP, WHOIS), `history.rs` (kept outcomes), `view.rs` (rows,
  details, chart), `words.rs`, `main.rs` (timer, actions, the list).
- Tests: HTTP and TLS servers in the tests (certificates made with rcgen: expiring, expired, a
  wrong name, an unknown issuer), pretend RDAP and WHOIS servers (answers shaped as real ones:
  Verisign's RDAP for `.com`, CNNIC's WHOIS for `.cn`), a port that refuses. The servers listen
  on 127.0.0.1 and are named so: Windows takes two seconds to refuse `::1` when `localhost` is
  tried there first.
- Acceptance: the same on Windows, Linux and macOS; once against the real RDAP and WHOIS
  servers for a few public domains, and real sites' certificates.
