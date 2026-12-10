# Design: the files plugin (files 0.1.0)

## 1. What it solves

Finder and Explorer are run with the mouse, show a file's content only on request, lose a
selection at one wrong click, and say nothing of git. A person who lives in a terminal wants to
walk folders with the keys, see what is under the cursor at once, act on many files in one go,
and open a terminal or an editor where they are. The plugin puts that in UnifyTerm.

Taken from mini.files (Neovim): a folder is edited as text: a line changed is a rename, a line
deleted a deletion, a line added a new file or folder (`/` at the end), and nothing happens until
the person syncs, after a question that lists every change. Each line carries a number, so a
changed name is a rename, not a deletion and a new file.

As file views in terminals do: `l` goes into a folder and
going back puts the cursor on the folder left; `.` shows or hides hidden entries (a leading dot,
and Windows' hidden or system attribute); emoji icons, two columns each, none with a variation selector;
a preview of the first 256 KiB of a file, binary when a NUL is in its first 8 KiB, control
characters shown as their symbols, never run.

## 2. Decided

- User (2026-12-08, the demo, "按推荐来"):
  - Up a folder is `-`: UnifyTerm's tables take `h`, so mini.files' `h` cannot be had without a
    change to UnifyTerm.
  - The plugin does not follow the terminal's folder (UnifyTerm tells a plugin no tab's folder);
    it starts at the home folder, or the setting `start`.
  - Deleting puts files in the system's trash, always with a question; no deleting for good.
  - Agents get three tools that read: `files_current`, `files_list`, `files_search`. They have
    their own tools to read and write files; the plugin gives what they cannot see.
  - One table and the details beside it (no columns side by side, which UnifyTerm cannot draw).
- Found while designing, from the protocol (UnifyTerm 0.30–0.33):
  - A form's values are fixed in the manifest. The edit form (`i`) is filled with the folder's
    lines by sending `manifest/changed` each time the folder changes.
  - The plugin does not see which rows the person marked with `Space` until an action with
    `many` runs on them, and agents talk to another run of the plugin. So what an agent is given
    is what the person gives it: `y` keeps the marked rows (or the row at the cursor) for agents.
  - A tab has no folder of its own: `T` runs a shell that changes to the folder first.
  - An action's answer `open: {view, item}` switches the view and puts the cursor on a row: used
    to go into a folder, up a folder, and from a place or a search result to the files.
- Needs UnifyTerm 0.30.0 (agents' tools as the other plugins, `many`, a tab from an action, a
  form's question). The numbers beside the filters need 0.32.

## 3. Words

- **Folder**: the one the files view shows.
- **Entry**: a file, folder or link in it.
- **Edit**: the folder as text in the `i` form.
- **Changes**: what an edit asks, kept until synced (`=`) or let go (`i` again, or another folder).
- **Given**: the paths the person gave agents with `y`.

## 4. The window

- **View `files`** (a table, details on, read again every 3 s while shown):
  - Columns: name (an icon, the name, `/` after a folder; grows), size (bytes; empty for a
    folder), changed (time), git (a tag: `M` changed, `A` new, `?` not tracked, `!` ignored;
    empty outside a repository).
  - Paths: every path written by a person or an agent (`start`, the copy and move form, agents' paths), and folders and places kept by an older version, are taken in the system's separators: on Windows `/` becomes `\` (0.2.1), so what is shown and compared has one form.
  - The name cell (also *Places*' name and *Found*'s file): UnifyTerm 0.38 and later get a text
    cell `{"text", "icon", "iconColor"}`, so the icon has a color of its own and sorting and the
    search read the name alone. A Nerd Font icon is colored by the kind it marks (folders blue,
    Rust red, pictures magenta, shell scripts green; text and unknown kinds: the words' color);
    an emoji has its own colors, so none is sent. Before 0.38 the cell is one string, icon and
    name, since an older UnifyTerm draws an object cell as nothing.
  - Rows: folders first, then files, each by name (case left out). Hidden entries only with
    `.`. At most 5,000 rows; more are counted in the status line.
  - Filters: *Here* (the folder), *Recent* (files under it, newest first), *Large* (files under
    it, largest first). Under it: at most 200 found, 20,000 files looked at, 5 s; `.git`,
    `node_modules`, `target` and hidden folders are skipped (the status line says when the walk
    was cut).
  - The status line: the folder, how many entries, the changes waiting.
  - Numbers (0.25): entries, size of the files here, changes waiting, given to agents.
  - Details of an entry: kind, size, changed, permissions (Unix `rwx`, Windows read-only),
    where a link points, git state; then the preview:
    - a folder: how many entries, and the first 200 (hidden as `.` says);
    - a file whose first 8 KiB hold no NUL: its text with line numbers, the first 256 KiB, at most
      2,000 lines; text not UTF-8 is shown with the replacement character; tabs as 4 spaces;
      control characters as their symbols (U+2400 block);
    - another file: its first 512 bytes in hex.
    - UnifyTerm 0.38 shows some files itself (`row/get`'s `format` and `file`):
      - a picture (`png`, `jpg`, `jpeg`, `gif`, `webp`, `bmp`) or a PDF (its first page): its full
        path in `file`, and the text above stays in `text`, shown when the file cannot be (and by
        an older UnifyTerm, which does not read `file`);
      - Markdown (`md`, `markdown`) and JSON (`json`), to a host at least 0.38 only: the whole
        text with no line numbers (made safe as above) and `format` `markdown` or `json`. A file
        cut by the bounds above, binary or unreadable keeps the numbered text, with no format.
      - Not while a sync question is shown in the details: the picture would hide it, and the
        question would break the JSON.
    - UnifyTerm 0.40 (files 0.3.0): a video (`mp4`, `m4v`, `mkv`, `webm`, `mov`, `avi`, `wmv`,
      `flv`, `mpg`: the names `ut view` plays) is given in `file` too, and UnifyTerm draws its first
      frame (it needs ffmpeg, and says how to install it). Only to a host at least 0.40: an older one
      would read the file as a picture. Its first bytes in hex stay in `text`.
  - Details width (0.40): *Files* and *Found* ask `detailsShare` 0.5, half the room, since the
    details are the file itself; *Places* keeps UnifyTerm's 300 px. The person moves the line with
    `<` and `>` or by dragging it. An older UnifyTerm does not read the field, so it is always sent.
  - Keys (each an action; UnifyTerm's own `j k g G s S / f F [ ] q ?`, `Space`, `Esc` stay):
    - `l` into a folder (the cursor on its first entry). On a file: with UnifyTerm 0.40 the action's
      answer is `preview` (its full path), and UnifyTerm shows it whole in place of the view (a PDF's
      pages turned, a picture, a video played, Markdown, JSON or text); `h` or Esc comes back to the
      same row. The plugin only names the file: UnifyTerm reads, draws and turns pages. Before 0.40,
      or a path that is not a file there, refused, saying `x` or `e`. Enter stays UnifyTerm's (it
      shows and hides the details).
    - `-` up a folder, the cursor on the folder left.
    - `.` hidden entries shown or not (kept).
    - `i` edit the folder (§5). `=` sync the changes (asks first, listing them).
    - `x` open with the system's program (`open`, `explorer`, `xdg-open`, through `opener`).
    - `e` edit in a tab: the setting `editor`, else `VISUAL`, `EDITOR`, else `notepad` on
      Windows and `vi` elsewhere.
    - `T` a terminal here, in a tab: the setting `shell`, else `pwsh` or `powershell` on Windows,
      `SHELL` or `sh` elsewhere. The folder is given as an argument, never put in shell text
      (PowerShell: `-NoExit -EncodedCommand` with `Set-Location -LiteralPath`; `cmd`: `/K cd /D
      FOLDER`, refused for a folder with `&|<>^%!"`; others: `sh -c 'cd -- "$1" || exit; shift;
      exec "$0" "$@"' SHELL FOLDER`).
    - `c` copy to, `m` move to (marked rows or the cursor's; a form: a place or a recent
      folder (a choice), or a path; when the name is taken: skip, keep both ("name 2"), or
      replace (the old one to the trash first)).
    - `d` to the trash (marked rows or the cursor's; UnifyTerm asks, naming each).
    - `p` copy the paths (one a line) to the clipboard.
    - `y` give to agents (marked rows or the cursor's; again with nothing new: given cleared).
    - `w` find under the folder (a form: words, and by name or by content) into the view
      `found`.
- **View `places`** (a table): home, desktop, documents, downloads (those there), the person's
  places (`places.json`), and the drives (Windows: each letter there; macOS: `/Volumes`; Linux:
  the mounts under `/media`, `/mnt`, `/run/media`; `/` on both), with their free space. Keys: `l` show it in
  files; `a` add the files view's folder; `x` take a place of the person's out.
- **View `found`** (a table): the last search: path, line, the line's text (or name matches).
  Details: the lines around (5 before, 5 after). Keys: `l` show the file in its folder; `e` edit
  it at the line (`+N` for vi, vim, nvim, nano, emacs, kak, micro, hx; `-g file:N` for code).
  At most 500 found, 20,000 files looked at, files over 2 MiB and binary ones skipped, 10 s.

## 5. Editing a folder (mini.files)

- The form's one field holds the folder's entries (hidden ones too when shown), one a line:
  `/NNN name` (`NNN` from 001 in the order shown, `/` after a folder), and a first line
  `# TOKEN FOLDER` that says which edit and which folder it is of. A name never holds `/`, so a
  line starting with `/` and digits is an entry's, and a new file may start with digits
  (`2026 report.txt`). The person changes it and submits.
- Read back, line by line (blank lines and `#` lines left out):
  - a number known and the name the same: kept;
  - a number known and another name: a rename (a name with `/` in it moves the entry into a
    folder under this one, made when missing);
  - a number known missing: to the trash;
  - no number: a new entry, a folder when it ends with `/` (`a/b/` makes both).
  - Refused, saying the line: a number twice, a number not known, a name empty, `.` or `..`, a
    name leaving the folder (`..` in it, or absolute), two changes to one name, a name taken by
    an entry kept, a name with a character the system refuses (Windows: `<>:"|?*`, control
    characters, a trailing dot or space, `CON` `NUL` and the rest).
  - The header names no edit kept for the folder shown (another folder was shown since the
    form was filled, or the header was changed): refused: "the folder changed: press i again".
    The edit is read against the entries it listed, never against the folder as it is now.
  - More than 2,000 entries: the form says so and edits nothing.
- The changes are kept, not done: the status line and the numbers say how many; the details of
  any row show them. `=` asks (the question lists them, cut at 30) and then does them: the trash
  first (a name trashed is free for a rename), then renames (through a temporary name when two
  names swap; when one fails, those still under a temporary name get their names back), then the
  new entries.
  How many were done is said; the first that fails stops the rest, and how far it got and why
  is said. `i` again, `-`, `l` or `Esc`… let the changes go only by `i` (a new edit) or leaving the
  folder; the note says so.
- The folder changed since the form was made (a name added, removed or renamed, hidden ones
  too, by another program or by `d`, `c`, `m` here): the edit is refused, and so is a sync of
  changes kept from it ("the folder changed: press i again"; kept changes are let go), and the
  form is made again. Every check of an edit was of the folder the form was made of, so nothing
  is done to a folder it was not checked against. One rule decides "changed" for both: the set
  of every name in the folder, read without looking at each entry. Kept as a last guard: a
  rename never goes over an entry there, and an entry gone fails and stops the rest (said).

## 6. Agents

Three tools, all `readOnly`. None writes (only a damaged kept file is set aside, as `state::load`
does in every plugin); a run for agents answers nothing but its tools.

- `files_current {}`: the folder the window shows, the entry at the cursor (the one whose details
  were shown last), the filter, and the paths given with `y`. From `current.json`, which the
  window's run writes.
- `files_list {path?, hidden?}`: a folder's entries: name, kind, size, changed, git state; at
  most 1,000, with how many more.
- `files_search {path?, name?, text?, limit?}`: under a folder, by name (`*` and `?`, case left
  out) or by content (the words, case left out); the same bounds as `found`; `limit` 1–500, 100
  by default. Each found: path, and for content the line and its text (cut at 300 characters).
- Paths: absolute, `~/…`, or relative to the window's folder (home when no window showed one in
  the last 24 hours). Values from files are data: the tools' descriptions say so.

## 7. Settings

- `start`: the folder the files view starts at (default the home folder; a missing one: home,
  and the status line says so).
- `hidden`: show hidden entries at the start (default false; `.` changes it for the run and is
  kept in `view.json`).
- `editor`, `shell`, `git`: programs, as the other plugins' program settings.

## 8. How it is built

- Crate `files` (`unifyterm-files`): `listing.rs` (reading a folder, hidden, walking under it),
  `preview.rs` (details' text), `edit.rs` (the edit's text: made, read, checked, planned: pure
  functions), `ops.rs` (doing changes, copy, move, trash), `git.rs` (`git status --porcelain=v1
  -z --ignored` of the repository, kept for 5 s), `places.rs`, `tools.rs`, `words.rs` (English,
  Chinese), `main.rs`.
- Crates: `trash` (the system's trash), `opener` (the system's program), `arboard` (the
  clipboard; held for the run, as X11 wants), `sysinfo` (free space).
- Kept in the plugin's folder: `places.json`, `view.json` (folder, hidden), `current.json`
  (for agents), `recent.json` (the last 10 folders moved or copied to).
- Tests: folders made by the tests; every view, filter and key; the edit's reading (every rule
  above, unit tests); changes done and refused; the trash (on a test folder: the file leaves it);
  agents' tools; on Windows and macOS.

## 9. Risks

| Risk | What stops it |
|---|---|
| A sync deletes what the person did not mean | Deleted entries go to the trash; `=` lists every change first; an edit touches only entries it listed |
| A name in a folder runs as a command | Paths are arguments, never shell text; a name starting with `-` follows `--` |
| A huge folder or tree hangs the window | 5,000 rows; walks bounded by count and time; git read at most every 5 s with a time limit |
| A file's content changes the terminal | Control characters are shown as symbols |
| An agent reads what it should not | It reads what the person's user can read, as its own tools do; it writes nothing through the plugin |
| Two renames swap names | Done through a temporary name |

## 10. Built (0.1.0)

- As above. Where the build settled what the design left open:
  - The edit's lines are `/NNN name` (§5): a new name may start with digits.
  - A copy or move runs on a thread (a big tree takes longer than UnifyTerm waits for an
    answer): the note says it started; the status line says what was done, skipped, and the
    first failure.
  - A search (`w`) runs on a thread too; a second one while it runs is refused.
  - Each filter's count follows the search typed (0.32 shows them). Only the last walk is kept
    (10 s): the other walk's count is left out until it is walked.
  - A folder ignored or untracked as a whole marks each entry in it; inside a tracked folder,
    something added or untracked marks the folder changed, something ignored says nothing.
  - Names and paths are shown with control characters as symbols wherever they are shown:
    rows, details and their titles, a tab's title, notes, errors, the edit's first line. Tools
    give them on one line, every control character replaced (kit's `one_line`).
  - When two names are one name follows the system, in one rule for the edit and the changes:
    case left out on Windows and macOS, and on macOS the Unicode form too (`é` as one character
    or two).
  - Nothing goes under a name that is a file when the edit is done (a listed file kept or
    renamed, or a new file): refused with its line, before anything is done.
  - A name longer than the system takes (255 UTF-16 units on Windows, 255 bytes elsewhere) is
    refused with the other checks, before anything is done.
  - A sync whose folder was removed refuses before any change. A copy or move compares folders
    as the system names them (`x/..`, another case): replacing never trashes the file itself,
    and a folder is never copied into itself.
  - Found's details show five lines above and below a hit, read as the search reads (2 MiB).
  - The names an edit does not list (hidden ones, while hidden) are taken all the same: no
    change may take them. A folder of more than 5,000 entries, hidden ones counted, is not
    edited as text.
  - A folder holding a name no line can hold (a line break or another control character, a
    space at either end, bytes that are not Unicode) is not edited as text; the form says which
    names.
  - A link is copied as a link (`cp -R`); Windows without the right to make one copies a link to
    a file as the file and stops at a link to a folder.
  - The settings `editor`, `shell` and `git` set wrong are said (`git` in the status line, the
    others when used), never left for a default without a word.