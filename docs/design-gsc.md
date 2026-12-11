# gsc: a design for the Google Search Console plugin

## 1. What it solves

A person with sites in Google Search Console asks: how many clicks and impressions did each site
get, which searches and pages bring them, what rose or fell against the period before, are the
sitemaps read without errors, and is this page indexed. The plugin answers in one window, read
only, for the person and for agents.

## 2. Signing in: a service account

Search Console's API takes OAuth 2. The plugin signs in as a **service account** of the person's
own Google Cloud project:

1. Create a service account (Google Cloud console, IAM), and a JSON key for it; turn on the
   "Google Search Console API" in the project.
2. In Search Console, add the service account's email as a user (Restricted is enough) of each
   property to read.
3. Add the key in the plugin's sources view (`a`): the whole JSON goes in a secret field, kept by
   UnifyTerm; the plugin keeps only the secret's name.

The plugin asks Google for a token with the scope `webmasters.readonly` only, and keeps the token in
memory (an hour). The key never leaves the machine but to Google's token address. Signing in as the
person's own Google account (a browser) is not in this version: it needs an OAuth client of the
person's own project too, two steps more.

## 3. The client

Google's REST API at `searchconsole.googleapis.com`, over ureq; the token from the key: a JWT
(`iss` the key's email, `scope`, `aud` the token address, an hour) signed RS256 with the key's
RSA key by **ring**, exchanged at `oauth2.googleapis.com/token`. Decided at building: the
`jsonwebtoken` crate (12) signs only through aws-lc-rs (a C build on every release target) or
RustCrypto's `rsa` (RUSTSEC-2023-0071, no fixed version); ring is in every plugin already and
does the signing, so the plugin writes only the JWT's two JSON parts and the dots.

| What | Request |
|---|---|
| the properties | `GET webmasters/v3/sites` (each with the account's permission) |
| performance | `POST webmasters/v3/sites/{site}/searchAnalytics/query` (dimensions `date`, `query`, `page`, `country`, `device`; `dataState: all`, so the last two days, not yet final, show; at most 1,000 rows a dimension) |
| sitemaps | `GET webmasters/v3/sites/{site}/sitemaps` (errors, warnings, pages submitted; Google no longer fills `indexed`, so it is not shown) |
| a page's index state | `POST v1/urlInspection/index:inspect` (Google allows 2,000 a day a property: only on `i`) |

The days are Google's: Search Console counts in Pacific Time, so "today" is today there
(chrono-tz, as ics uses). The period ends today (`dataState: all` gives the last two days,
not final yet); the period before is as long and ends the day before it starts.

## 4. The window

- **View `keys`** (sources): the service accounts: `name`, `key` (secret: the JSON). Adding one
  asks Google for a token and lists its properties first: a key that does not work is refused with
  Google's words. Several keys may be added (one a project).
- **View `sites`**: a tree table with details and a chart below.
  - Rows: key → property (`sc-domain:example.com`, `https://example.com/`); with one key, the
    properties are the top rows.
  - Columns: property (grows), clicks, impressions, CTR, position (the average), each over the
    `period` (setting: 1 to 240 days, default 28; Google keeps 16 months, and both periods must be in them; an agent's single query may cover 480), and the change of clicks against the period
    before (green up, red down), sitemap errors.
  - Filters: All, Falling (clicks down more than 20 %), Sitemap errors. Counts.
  - Details: the period's numbers and the period before's; the top 10 searches and pages; the
    countries and devices; the account's permission.
  - Chart: the cursor's property, clicks a day over the period, and the period before's laid
    on the same days (two lines). UnifyTerm 0.40's chart has one y axis: impressions (hundreds
    of times the clicks) would flatten the clicks, so they are in the details as numbers.
  - Keys: `T` the property in Search Console in the browser; `R` read again.
- **View `queries`**: a tree table with details: property → search.
  - Columns: search (grows), clicks, impressions, CTR, position, change of clicks, change of
    position (a lower position is better: up green).
  - Filters: All, Rising, Falling, New (not in the period before), Near the top (position 8 to 20:
    a push would put them on page one). Counts.
  - Details: the search's pages, its countries and devices, its days as numbers.
  - Chart: the cursor's search, clicks a day and the period before's (one axis, as `sites`);
    its position a day is in the details.
- **View `pages`**: as `queries`, by page: property → page. Details: the page's searches. Keys:
  `i` inspect: the page's index state (indexed or why not, last crawl, the canonical Google chose,
  mobile usability) in the details; `T` the page in the browser.
- **View `sitemaps`**: property → sitemap: submitted, read last, type, errors, warnings, pages
  submitted. Filters: All, Errors.
- Reads: when the window starts and every `refresh_seconds` (default 3,600, 600 to 86,400; Google
  updates daily). Each property's performance is one request a dimension; 8 at once.
- A read that fails keeps what was read before (as the queue window keeps its last snapshot): a
  key refused keeps its properties, its row saying why; a part of a property that fails keeps
  its last rows, the property yellow with Google's words.
- Narrowed by a filter or a search, a property or key with nothing under it is left out (unless it
  could not be read).
- Status line: properties, clicks of the period and their change, sitemap errors.

## 5. Agents

- Made read tools over `sites`, `queries`, `pages` and `sitemaps`.
- `gsc_query {property, dimensions, days?, filter?, most?}`: a performance query as the API takes
  it (dimensions among date, query, page, country, device; at most 1,000 rows), numbers only.
- Inspecting a page uses the daily quota, so it is the person's key only (`i`), not an agent's.
- Nothing changes anything: the scope is read only; no sitemap is submitted or removed.

## 6. Bounds

Each request 20 s; 1,000 rows a dimension a property; 50 properties a key; the chart keeps the
period. Google's errors are shown in its words (`PERMISSION_DENIED: User does not have sufficient
permission for site …`), the key's private key never.

## 7. How it is built and checked

- Crate `gsc` (`unifyterm-gsc`): `google.rs` (the token, the requests), `model.rs` (the numbers,
  changes), `words.rs`, `main.rs`.
- Tests: a pretend Google in the tests (token address and API, answers shaped as Google's,
  copied from its reference pages), the plugin pointed at it by the test-only argument
  `--pretend-google <base>` (the base of both; an argument, as the tests cannot set a variable
  without `unsafe`, which the workspace denies); a key made up in the tests (an RSA key made for
  the test, never kept in the repository), whose signature the pretend Google checks.
- A run for agents reads Google itself when it has read nothing within `refresh_seconds`, as
  aws does.
- Acceptance: the person's own key and properties, read only, once everything else passes (only
  a real Google can check signing in and the real answers).
