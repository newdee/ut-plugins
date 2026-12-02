# Plugin components: a design for UnifyTerm's plugin protocol

Status: agreed by the user and settled with UnifyTerm. Protocol stays 1. The exact shapes are UnifyTerm's `docs/plan-plugins.md`: section 15 (0.21, components and the sources view, released in UnifyTerm 0.21.0) and section 16 (0.22, proposals and the made read tool). Where this page and those sections differ, those sections hold.

In one line: the protocol offers **components**, not whole views. A plugin says which components a
view is made of; UnifyTerm lays them out, numbers the parts, gives the keys, draws them, checks the
keys, and makes the agents' read tools from them. The person's own data (feeds, calendars, …) is a
component too, with adding, showing, changing and removing built in.

## 1. What it solves

The unit of the protocol is the view, and each kind of view is a whole template. A plugin takes the
whole of it. Four problems come from that, in every plugin:

| Problem | Why | Example |
|---|---|---|
| The view does not fit | an inbox is list + conversation + writing box | rss writes nothing, yet had a writing box (patched in 0.20.1, #66) |
| The person's data has no place | nothing in the protocol is "an entry the person gave" | rss and ics each built `a` add / `x` remove from actions and forms; no list of them, no change |
| Agents miss what the window shows | the window reads `items/list` and the like; agents get only hand-written tools | procs' machine totals, docker's stats: in the window, not for agents |
| View keys only in the list of views | UnifyTerm's rule for `on: view` | patched in 0.20.2 (#67) |

## 2. Aims, and what it does not do

- Aims: a plugin takes only the components it needs; every plugin looks, moves and is keyed the same;
  the person's data has one way in, out and about; what the window shows, agents can read.
- Not: a plugin does not place or size things (a terminal's fixed places are what hands learn); no
  HTML; no new protocol version.

## 3. The model

Plugin, then views, then components. A component is a **type**, a **way to read its data**, and
**actions**.

- A view is what a tab shows, listed in part 1 (the list of views). It names its `components`.
- A component is drawn by UnifyTerm, given its part and its own keys (a list's `j`/`k`). The plugin
  gives only data and actions.
- The layout is UnifyTerm's, out of a few: one, main + detail, main + detail + writing, main + chart.
  The plugin gives no sizes.

```json
"views": [
  {"id": "articles", "title": "Feeds", "kind": "inbox",
   "components": [
     {"type": "list", "filters": ["Unread", "All", "Starred", "…one a feed"], "search": true},
     {"type": "detail"}
   ]},
  {"id": "feeds", "title": "Sources",
   "components": [
     {"type": "sources",
      "fields": [{"id": "url", "label": "Address", "kind": "text", "required": true},
                 {"id": "name", "label": "Name", "kind": "text"}],
      "editable": ["name"],
      "proposals": true}
   ]}
]
```

(`kind` stays for UnifyTerm before components; no `composer`, so no writing box.)

## 4. Components

First:

| Component | What | Read with | Now |
|---|---|---|---|
| `list` | a line an entry: title, subtitle, time, unread, tags; filters, search | `items/list` | split out of inbox |
| `detail` | the entry chosen: messages, or fields and text | `thread/get` or `row/get` | split out of inbox, table |
| `composer` | writing, for an action with `input: compose` | the action's `compose` | split out of inbox; only when named |
| `table` | columns, sort, marks, details | `rows/list` | as now |
| `form` | fields over the view: text, secret, choice, date, people | the action's `form` | as now |
| `sources` | the person's entries: list, add, change, remove; the settings' read only; agents propose | `sources/list` `add` `update` `remove` | **new** |

Second: `chart`, `log`, `calendar` as components, so they can stand with a main one in one view
(procs: the processes table with the CPU chart under it).

## 5. Parts and keys

- Parts come from the components, numbered in order. Part 1 is always the list of views. No
  composer, no writing part.
- A key in normal mode goes, first come first served, to: (1) UnifyTerm's own keys; (2) the
  component's own keys; (3) the plugin's action on that component; (4) the view's action, in any part
  (as 0.20.2 does).
- **Clashes are UnifyTerm's to find**, with its one list (`keys::taken`, by component type and the
  part an action is on): `ut plugin check`, a plugin's hello and `manifest/changed` say each key not
  reached, and `?` names it. A plugin's tests ask `keys::taken_in`.

## 6. The person's data: `sources`

| Step | Who | How |
|---|---|---|
| Add | UnifyTerm draws the form; the plugin checks | `a`, the form, `sources/add`. The plugin reads the address first; refused with why, the form stays |
| Show | UnifyTerm draws a table; the plugin gives | `sources/list`: name, address (a secret field as dots), from (settings or here), state, last read, count |
| Change | the same | `e`, the form filled in, `sources/update`; only the fields in `editable` |
| Remove | the same | `x`, asked first, `sources/remove`; one in the settings is read only, and says so |
| Secrets | UnifyTerm | a field of kind `secret` goes to UnifyTerm's secrets; the plugin gets its name, and asks for it when it reads |
| Kept | the plugin | entries added here are kept in the plugin's folder (it knows what they mean); the settings are never written |
| Agents | UnifyTerm | with `proposals: true`, `ut mcp` offers "propose one"; it shows as a row waiting; `y` opens the add form filled in, and the person's confirm makes it `sources/add`; `n` declines |
| Out and in | UnifyTerm, later | from `sources/list` and `sources/add`, for any plugin: `ut plugin sources export rss` |

`sources/list` answers `{sources: [{id, fields: {…}, from: "settings"|"here", state: {text, tone},
read?: millis, count?}], proposals: [{id, fields, by}]}`; `add` and `update` answer `{id, note?}` or
refuse with the reason the form shows; `remove` answers `{note?}`. A plugin that changes its
sources by itself sends `view/changed` for the view.

## 7. What agents get

- Made by UnifyTerm, for every plugin: a read tool a component, through the same requests the window
  makes (lists, tables, events, series, sources; and one to read an entry). What the window shows,
  agents can read.
- UnifyTerm sets in what others wrote (titles on one line, text indented), for all, so plugins do not
  each do it.
- A plugin's own `tools` are for summaries (procs' machine over the last minutes, docker's stats) and
  for writing, in the three kinds there are now: read only, draft (the person sends), sends (the
  person allows).

## 8. Older UnifyTerm

- Protocol 1. A view with `components` is drawn from them; without, UnifyTerm makes them from `kind`:
  inbox is list + detail + composer (only with a compose action, as 0.20.1), table is table + detail
  (with `details`), agenda, log and chart as now.
- A plugin sends both `components` and `kind`; an older UnifyTerm draws the `kind`.
- A `sources` view is not shown by an older UnifyTerm; a plugin keeps its `a`/`x` form actions there
  until it no longer serves it.

## 9. Who does what

| | |
|---|---|
| Protocol and UnifyTerm | components, layout, parts, keys and their check, drawing, forms, secrets, the sources table and agents' proposals, agents' read tools, setting in others' text |
| kit (ut-plugins) | what plugins share: keeping sources added here and merging the settings', reading first before adding, answering `sources/*` |
| Each plugin | its own matter: how a source is read, when it is good, summary tools |

## 10. In order

1. `components` in the manifest, the composer only when named (done in part: 0.20.1), view keys in any
   part (0.20.2). rss as list + detail.
2. `sources` and its four requests, proposals. rss and ics move to it; docker may keep its compose
   projects in it.
3. Agents' read tools from components; procs and docker add their summaries.
4. `chart`, `log`, `calendar` as components; a main one with a chart in one view.

## 11. Each plugin

| Plugin | Views and components | sources | Agents: made, and its own |
|---|---|---|---|
| rss | Feeds: list + detail; Sources: sources | feeds (address, name) | made: articles, an article, sources |
| ics | Calendar: calendar + detail; Calendars: sources | calendars (name, link as a secret, color) | made: events, calendars |
| feishu | Chats: list + detail + composer; Calendar | none (the account is lark-cli's) | made: chats, messages; own: draft, send |
| github | Notifications, My PRs: list + detail + composer | none (the account is gh's) | made: notifications, PRs, an item |
| docker | Containers: table + detail; Logs: log; charts | compose projects, if wanted | made: containers, logs, charts; own: stats |
| procs | Processes: table + detail (+ chart, step 4); charts | none | made: processes, charts; own: machine |

## 12. To settle with UnifyTerm

- Are a few layouts enough? In step 4, who decides how much a chart takes?
- Entries added here kept by the plugin (this draft) or by UnifyTerm (one place to export and to
  clear when a plugin goes)?
- Too many made tools? They could be one a plugin: `<plugin>_read {view, …}`.
- Where does an agent's proposal wait: a row in the sources table (this draft), or UnifyTerm's own
  notices?
