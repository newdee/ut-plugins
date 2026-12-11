The health checks plugin for [UnifyTerm](https://github.com/newdee/unifyterm), 0.1.0: are your sites and ports answering, how fast, and when do their certificates and domains run out. New.

## What it does

- **Checks** on a timer while UnifyTerm runs: `http` (a URL with an expected status, and optionally a text in its body), `tcp` (a port opens), `tls` (a handshake completes; its certificate is read), `domain` (its registration's end date). Each shows its state (up, down, slow), code, time, the share of the last 24 hours it was up, and its certificate's and domain's days left. Filters: All, Trouble, Down, Expiring, with counts. Details: the last outcome, the certificate, the domain and the last 10 changes; below, its time over the last 24 hours.
- **Certificates**: each chain as served, leaf first, with its days left, key and whether it is trusted, and why not.
- **Domains**: each registrable domain of the checks, from RDAP (or WHOIS where a registry has no RDAP), with its registrar, end date and statuses.
- **Notices**: a check down twice in a row and up again; a certificate or domain passing 30, 7 and 1 days left.
- **`c`** checks now (the marked ones), **`R`** checks all, **`T`** opens an http check's URL.
- **Agents**: the three views, read only.

## Things to know

- It checks only while a UnifyTerm window runs, from this machine: it is not a monitoring service.
- A check's header (an `Authorization`) is kept in UnifyTerm's secrets; in the settings, it comes from an environment variable.
- The last 24 hours of outcomes are kept, so the chart and "up 24 h" survive a restart.
- The plugin's tests run on Windows, Linux and macOS, with HTTP and TLS servers made in the tests (expiring, expired, wrong-name and unknown-issuer certificates) and pretend RDAP and WHOIS servers.

## Needs

- UnifyTerm 0.26.0 or later; 0.32.0 for the counts beside the filters.

## Install

With UnifyTerm 0.26.0 or later: `ut plugin install checks`.

By hand: download the program for your system and check it against `SHA256SUMS.txt`. On macOS and Linux, make it runnable (`chmod +x`); on macOS, remove the quarantine mark first: `xattr -d com.apple.quarantine <the program>`. Then:

```
ut plugin check -- /path/to/unifyterm-checks-0.1.0-<target>
ut plugin add checks -- /path/to/unifyterm-checks-0.1.0-<target>
```

Acceptance record: [`docs/acceptance-batch-1211.md`](https://github.com/newdee/ut-plugins/blob/checks-v0.1.0/docs/acceptance-batch-1211.md).
