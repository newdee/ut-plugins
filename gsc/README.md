# unifyterm-gsc

Google Search Console in [UnifyTerm](https://github.com/newdee/unifyterm), read only: how many
clicks and impressions each of your sites got, which searches and pages bring them, what rose or
fell against the period before, whether the sitemaps are read without errors, and whether a page
is indexed. Agents read the same, and run performance queries.

The plugin signs in as a **service account** of your own Google Cloud project, with the scope
`webmasters.readonly` only: it can change nothing at Google.

## Needs

- UnifyTerm 0.40.0 or later (the details at half the width, the counts beside the filters).
  `ut plugin install` needs 0.13.0.
- A service account and its JSON key:
  1. In Google Cloud's console, pick or make a project and turn on the "Google Search Console
     API" (APIs & Services, Library).
  2. IAM & Admin, Service accounts: make one (no role is needed), then Keys, Add key, JSON. A
     file downloads: that is the key.
  3. In Search Console, each property: Settings, Users and permissions, Add user: the service
     account's email (`…@….iam.gserviceaccount.com`), Restricted is enough.

## Install

With UnifyTerm 0.40.0 or later: `ut plugin install gsc`.

By hand: download the program for your system from the
[releases](https://github.com/newdee/ut-plugins/releases) and check it against `SHA256SUMS.txt`,
or build it (`cargo build --release -p unifyterm-gsc`); on macOS and Linux `chmod +x` it, and on
macOS remove the quarantine mark (`xattr -d com.apple.quarantine unifyterm-gsc-*`). Then:

```
ut plugin check -- /path/to/unifyterm-gsc
ut plugin add gsc -- /path/to/unifyterm-gsc
```

Then, in its Keys view, `a`: a name of yours and the whole JSON key file pasted in the secret
field. UnifyTerm keeps the key in its secrets; the plugin keeps only the secret's name.

The settings, all optional:

```toml
[plugins.gsc.settings]
period = 28              # days each number covers, compared with as many before (1 to 240:
                         # Google keeps 16 months, and both periods must be in them)
refresh_seconds = 3600   # how often the window reads again (600 to 86400; Google updates daily)
locale = "zh-CN"         # over UnifyTerm's language
```

## What it does

| In UnifyTerm | What the plugin does |
|---|---|
| Keys | The service accounts' keys. Adding one asks Google for a token and lists its properties first: a key Google refuses is not kept, and Google's words say why (`invalid_grant: Invalid JWT Signature.`). The state: how many properties, or why it could not be read. |
| Tree | Each view is a tree: key, property, then its rows. A key's row shows when there are several keys (or it could not be read); with one, the properties are the top rows. |
| Sites | Each property (`sc-domain:example.com`, `https://example.com/`): clicks, impressions, CTR, average position over the period, the change of clicks against the period before (up green, down red), sitemap errors. Filters: All, Falling (clicks down more than 20 %), Sitemap errors, each with its count. A property that could not be read in full is yellow. |
| Details of a property | The account's permission, both periods, clicks and impressions now and before, CTR and position now and before, the top 10 searches and pages, countries and devices. Below, the chart: clicks a day over the period, and the period before's on the same days. |
| Searches | Property, then its searches (the 1,000 with most clicks): clicks, impressions, CTR, position, the change of clicks, the change of position (lower is better: down green). Filters: All, Rising, Falling, New (not in the period before), Near the top (position 8 to 20). Details, asked of Google when the cursor comes: the search's pages, countries, devices and days; the chart, its clicks a day and the period before's. |
| Pages | As Searches, by page. Details: the page's searches and days. |
| `i` Inspect | On a page: Google's index state (verdict, coverage, indexing, robots.txt, fetch, last crawl, the canonical Google chose and yours), in the details. Google allows 2,000 a day a property, so it is only on asking. |
| Sitemaps | Property, then its sitemaps: type (an index, pending), submitted, read last, pages submitted, errors, warnings. Filters: All, Errors. |
| `T` Open | A property in Search Console, a search in Google, a page or a sitemap itself, in your browser. |
| `R` Read again | Reads every key now. |
| Status line | Properties, clicks of the period and their change, sitemap errors, keys not read. |
| Agents | `ut mcp` gives agents the sites, searches, pages and sitemaps views (`gsc_read`), and `gsc_query`: a performance query (dimensions among date, query, page, country, device; a filter; at most 1,000 rows), numbers only. |

The days are Google's: Search Console counts in Pacific Time, and the last two days are not final
yet (they are shown, as Search Console's "fresh data" does).

## Safe by default

- The token's scope is `webmasters.readonly`: the plugin cannot add, remove or submit anything.
  No sitemap is submitted, no property changed.
- The key's private key signs the token request on this machine; only the signature goes to
  Google's token address (`oauth2.googleapis.com`). No error shows the key.
- A run for agents only reads: it refuses actions and changes no key. Inspecting a page spends
  your daily quota, so it is not an agent's tool.
- Searches and page addresses are written by others: shown as data, and agents are told so.
- A read that fails keeps what was read before: a key Google refuses keeps its properties (its
  row says why); a part of a property that fails (its pages, say) keeps its last rows, and the
  property is yellow with Google's words in its details.
- Each request has 20 s; at most 8 read in the background at once, one property each; a key's
  first 50 properties by address are read (its state and the status line then say "50 of 73
  properties"); each list is the 1,000 with most clicks.

## Not in this version

- Signing in as your own Google account (a browser): it needs an OAuth client of your own project
  too.
- Submitting or removing sitemaps; the Indexing API; Discover and News; search appearance.
