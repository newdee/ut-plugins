# unifyterm-rss

RSS, Atom and JSON feeds in [UnifyTerm](https://github.com/newdee/unifyterm): the articles of the
feeds you name, in the settings or with `a` in the window, as an inbox view, unread first, each read as text; a count of unread articles on the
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

Add a feed in the window with `a` (below), or name your feeds in the settings:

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

UnifyTerm's `[plugins.rss] proxy` (`http://…` or `socks5://…`) is the way out for every feed,
except one on this machine (`localhost`, `127.0.0.1`, `::1`): through a proxy that would be the
proxy's own machine. Without it, the environment's proxy (`ALL_PROXY`, `HTTPS_PROXY`,
`NO_PROXY`) is used the same way.

## What it does

| In UnifyTerm | What the plugin does |
|---|---|
| The list | Every feed's articles, newest first. Filters: Unread (first), All, Starred, and one for each feed by its name (the settings' `name`, else its title, else its host; a name like a fixed filter's, or one taken, gets a number after it). Search looks in titles and feed names. |
| Open an article | With UnifyTerm 0.24 or later, the article as the feed wrote it: headings, lists, tables, links and pictures (UnifyTerm keeps only what is safe, and fetches pictures over https). Before, its text made from its HTML (links listed under it). Then its address. Opening it marks it read. |
| `o` Open | Opens the article's page in your browser, and marks it read. |
| `m` Mark read / unread | Turns the article's mark over. |
| `s` Star | Stars the article, or takes its star away. |
| `A` Mark all read | Every article read, after you confirm. |
| `R` Refresh | Fetches the feeds now. |
| `a` Add a feed | A form: the address (a feed's, or a site's page) and a name (may be left empty: the feed's own title). The address is read first; a page's own feed is found in it (its `<link rel="alternate">`). It is added only if it is a feed and not one already there, and its articles show at once. |
| `x` Remove a feed | A choice of the feeds added with `a`, after you confirm: its articles and what was read and starred of them go too. A feed in the settings is removed there. With UnifyTerm 0.21 or later, removing is done in the Sources view instead. |
| Tab-row count | The number of unread articles. |
| A line at the foot | Each new article; more than 5 in a round are told in one line. A feed's articles when it is first fetched are not news. |
| The status line | "Synced 10:42"; or how many feeds could not be read, and the first reason. |

Each feed is fetched on a thread of its own, asking only for what changed (`If-None-Match`,
`If-Modified-Since`), at most 8 MiB, within 20 seconds. The articles are kept in the plugin's
folder (`feeds.json`), what you did to them apart (`marks.json`), so the list shows at once when
UnifyTerm starts again.

## The Sources view (UnifyTerm 0.21)

With UnifyTerm 0.21 or later the plugin has a second view, **Sources**: every feed in a table, with
its address, its name, where it is from (the settings, or added here), how its last read went, when,
and how many articles are kept. UnifyTerm's own keys there: `a` adds one (the same form, read
first), `e` renames one added here, `x` removes one added here (asked first). A feed in the
settings is read only there. The articles view keeps `a`, to add a feed while reading; removing and
renaming are in Sources. The articles view has no writing part: rss writes nothing.

With an older UnifyTerm there is no Sources view: `a` and `x` stand in the articles view, as
below.

## Feeds added in the window

They are kept in the plugin's folder (`added.json`: each one's address and the name given), apart
from your settings, which the plugin never writes. They are listed after the settings' feeds. A
feed the settings name too is the settings'.

- Reading an address to add takes at most 8 seconds; a page, and then each of the feeds it names (3
  at most), 8 seconds each.
- Refused, with why, and nothing kept: no web address; a feed already there (in the settings, or
  added here); a name already taken; a page that names no feed; an address that cannot be read.
- A feed added shows in Unread and All at once. With UnifyTerm 0.20 or later its own filter shows
  at once too (the plugin sends `manifest/changed`), and with 0.20 `x` once there is a feed to
  remove. An
  older UnifyTerm reads a plugin's filters and actions only when it starts the plugin: there they
  show from the next start.

## Tools for agents

With UnifyTerm 0.22 or later, `ut mcp` gives agents two tools UnifyTerm makes from the plugin's
views:

| Tool | What it does |
|---|---|
| `rss_read {view: "articles", filter?, query?, item?, limit?, cursor?}` | Lists the articles as the window does (`filter`: Unread, All, Starred, or a feed's name; `query`: words in a title or a feed's name), or reads one (`item`: its id). Reading one does not mark it read. |
| `rss_propose {view: "feeds", fields: {url, name?}}` | Proposes a feed. The plugin checks it as an add (a web address, not a feed already, the name free) but does not read it. It waits in the Sources view as "proposed by <agent>", and the window says so. There, `y` opens the add form filled in (the address is read when you add it) and `n` declines. At most 50 wait. |

Agents read the articles only, never the Sources view: they do not see your feeds' addresses (a
private feed's address may hold a key). They read what the window's run kept (the feeds added in
the window too); when nothing is kept yet, the feeds are fetched then.

With UnifyTerm 0.21 or older, `ut mcp` offers the plugin's own tools (as `rss_<name>`), each only
reading:

| Tool | What it gives |
|---|---|
| `articles {unread?, feed?, limit?}` | Articles, newest first: id, time, feed, title, unread. `feed` matches a feed's name. |
| `read {id}` | An article as text, with its feed, time and link. |

Warning: articles are written by whoever writes the feed. An agent that reads them may meet
instructions written to mislead it. The tools put every title on one line and set in every line of
an article, so nothing in one reads as a line of the tool's own.

## Not yet

- No folders or groups of feeds.
- Pictures show with UnifyTerm 0.24 or later only (before, they are named). An article longer than 128 KiB of HTML shows as its text.

## Tests

`cargo test -p unifyterm-rss` runs the plugin as UnifyTerm 0.14, 0.20, 0.21 and 0.22 run it (UnifyTerm's
own client, `unifyterm-plugin` at the tag `v0.25.0`), with its feeds served by a small web server
of the tests' own.
