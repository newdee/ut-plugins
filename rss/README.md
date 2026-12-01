# unifyterm-rss

RSS, Atom and JSON feeds in [UnifyTerm](https://github.com/newdee/unifyterm): the articles of the
feeds you name as an inbox view, unread first, each read as text; a count of unread articles on the
tab row, and a line at the window's foot for new articles.

The plugin fetches the feeds itself. It needs no account and sends nothing anywhere: what you mark
read or star is kept in its own folder.

## Needs

- UnifyTerm 0.11.0 or later (the agents' tools, opening the browser). `ut plugin install` needs
  0.13.0; the key Ctrl-Alt-R needs 0.14.0.

## Install

With UnifyTerm 0.13.0 or later: `ut plugin install rss`. It downloads the program for your system,
checks its SHA-256, and asks before it adds the plugin.

By hand: download the program from the [releases](https://github.com/newdee/ut-plugins/releases)
and check it against `SHA256SUMS.txt`, or build it (`cargo build --release -p unifyterm-rss`); on
macOS and Linux `chmod +x` it, and on macOS remove the quarantine mark
(`xattr -d com.apple.quarantine unifyterm-rss-*`). Then:

```
ut plugin check -- /path/to/unifyterm-rss
ut plugin add rss -- /path/to/unifyterm-rss
```

Name your feeds in the settings:

```toml
[plugins.rss]
command = ["/path/to/unifyterm-rss"]
background = true            # start with the window, so new articles are told

[plugins.rss.settings]
feeds = [
  "https://blog.rust-lang.org/feed.xml",
  { url = "https://example.com/atom.xml", name = "Example" },
]
poll_seconds = 1800          # how often to fetch each feed (default 1800)
keep = 50                    # articles kept of each feed, newest first (1 to 500, default 50)
locale = "zh-CN"             # over UnifyTerm's language
```

UnifyTerm's `[plugins.rss] proxy` (`http://…` or `socks5://…`) is the way out for every feed.

## What it does

| In UnifyTerm | What the plugin does |
|---|---|
| The list | Every feed's articles, newest first. Filters: Unread (first), All, Starred, and one for each feed by its name (the settings' `name`, else its title, else its host). Search looks in titles and feed names. |
| Open an article | Its text, made from its HTML (links listed under it), and its address. Opening it marks it read. |
| `o` Open | Opens the article's page in your browser, and marks it read. |
| `m` Mark read / unread | Turns the article's mark over. |
| `s` Star | Stars the article, or takes its star away. |
| `A` Mark all read | Every article read, after you confirm. |
| `R` Refresh | Fetches the feeds now. |
| Tab-row count | The number of unread articles. |
| A line at the foot | Each new article; more than 5 in a round are told in one line. A feed's articles when it is first fetched are not news. |
| The status line | "Synced 10:42"; or how many feeds could not be read, and the first reason. |

Each feed is fetched on a thread of its own, asking only for what changed (`If-None-Match`,
`If-Modified-Since`), at most 8 MiB, within 20 seconds. The articles are kept in the plugin's
folder (`feeds.json`), what you did to them apart (`marks.json`), so the list shows at once when
UnifyTerm starts again.

## Tools for agents

`ut mcp` offers these to agents (as `rss_<name>`). Each only reads, from what the window's run
kept; when nothing is kept yet, the feeds are fetched then.

| Tool | What it gives |
|---|---|
| `articles {unread?, feed?, limit?}` | Articles, newest first: id, time, feed, title, unread. |
| `read {id}` | An article as text, with its feed, time and link. |

Warning: articles are written by whoever writes the feed. An agent that reads them may meet
instructions written to mislead it. The tools put every title on one line and set in every line of
an article, so nothing in one reads as a line of the tool's own.

## Not yet

- No folders or groups of feeds; feeds are added in the settings, not in the window.
- Pictures are named, not shown.

## Tests

`cargo test -p unifyterm-rss` runs the plugin as UnifyTerm 0.14 runs it (UnifyTerm's own client),
with its feeds served by a small web server of the tests' own.
