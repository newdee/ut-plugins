The Google Search Console plugin for [UnifyTerm](https://github.com/newdee/unifyterm), 0.1.0: your sites' clicks, impressions, CTR and position, their searches, pages and sitemaps, in one window, read only. New.

## What it does

- **Keys**: sign in as a service account of your own Google Cloud project: paste its JSON key (kept in UnifyTerm's secrets). A key is tried before it is kept; Google's words say why one is refused.
- **Sites**: each property's clicks, impressions, CTR and average position over the period (28 days unless set), the change of clicks against the period before, and sitemap errors. Filters: All, Falling, Sitemap errors, with counts. Details: both periods' numbers, the top searches and pages, countries and devices; below, clicks a day, and the period before's on the same days.
- **Searches** and **Pages**: each property's 1,000 with most clicks, with the change of clicks and of position. Filters: All, Rising, Falling, New, Near the top (position 8 to 20). Details asked of Google as you move: a search's pages, countries, devices and days; a page's searches and days.
- **`i`** on a page: Google's index state (verdict, coverage, last crawl, the canonical Google chose).
- **Sitemaps**: submitted, read last, pages submitted, errors and warnings. Filter: Errors.
- **`T`**: a property in Search Console, a search in Google, a page or sitemap in your browser. **`R`**: read again.
- **Agents**: the sites, searches, pages and sitemaps views, and `gsc_query`, a performance query by date, search, page, country or device. Agents change nothing.

## Things to know

- The token's scope is read only (`webmasters.readonly`): the plugin cannot change anything in Search Console.
- The key's private key never leaves your machine: it signs the token request there (RS256), and only the signature is sent to Google.
- Days are Google's (Pacific Time); the last two are not final yet.
- Checked against a pretend Google made in the tests (it checks the token's signature and answers as Google's reference pages show), on Windows, Linux and macOS. Not yet checked against a real Search Console account.

## Needs

- UnifyTerm 0.40.0 or later.
- A Google Cloud project with the Search Console API on, a service account with a JSON key, and its email added as a user of each property (the README says how).

## Install

With UnifyTerm 0.40.0 or later: `ut plugin install gsc`.

By hand: download the program for your system and check it against `SHA256SUMS.txt`. On macOS and Linux, make it runnable (`chmod +x`); on macOS, remove the quarantine mark first: `xattr -d com.apple.quarantine <the program>`. Then:

```
ut plugin check -- /path/to/unifyterm-gsc-0.1.0-<target>
ut plugin add gsc -- /path/to/unifyterm-gsc-0.1.0-<target>
```

Acceptance record: [`docs/acceptance-batch-1211.md`](https://github.com/newdee/ut-plugins/blob/gsc-v0.1.0/docs/acceptance-batch-1211.md).
