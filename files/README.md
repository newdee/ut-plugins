# unifyterm-files

Your folders in [UnifyTerm](https://github.com/newdee/unifyterm), run with the keys: walk them,
see the text of the file at the cursor beside the list, edit a folder as text and sync it (as
[mini.files](https://github.com/echasnovski/mini.files) does in Neovim), copy, move and trash many
files at once, and open a terminal or an editor where you are. Git's state is beside each name.
Agents read the folder you show and the files you give them, through three tools.

Nothing is changed until you say so: an edit is kept until `=`, which lists every change first;
deleting puts files in the system's trash, after a question. When the folder changes after you
start an edit, the edit and its sync are refused and you press `i` again: nothing is done to a
folder the edit was not checked against.

## Needs

- UnifyTerm 0.30.0 or later. With 0.32, the number of rows beside each filter; with 0.35, `x` opens files through UnifyTerm (below); with 0.36, `h` goes up a folder and the icons follow the font (below); with 0.38, each icon in its own color, and pictures, PDFs, Markdown and JSON shown in the details; with 0.40, `l` on a file shows it whole (PDF pages turned, a video played), a video's first frame in the details, and the details half the width.
- `git` on PATH for the git column (optional).
- macOS: the trash goes through Finder, so Finder's Put Back works; the first time, macOS may
  ask whether UnifyTerm may control Finder (System Settings › Privacy & Security › Automation).
  Refused, the trash fails and says so; nothing is deleted another way.

## Install

With UnifyTerm 0.30.0 or later: `ut plugin install files`.

By hand: download the program for your system from the
[releases](https://github.com/newdee/ut-plugins/releases) and check it against `SHA256SUMS.txt`,
or build it (`cargo build --release -p unifyterm-files`); on macOS and Linux `chmod +x` it, and on
macOS remove the quarantine mark (`xattr -d com.apple.quarantine unifyterm-files-*`). Then:

```
ut plugin check -- /path/to/unifyterm-files
ut plugin add files -- /path/to/unifyterm-files
```

The settings, all optional:

```toml
[plugins.files.settings]
start = "~/projects"       # the folder it starts at (default your home folder); after that, the last one shown
hidden = false             # show hidden entries at the start (. changes it, and it is kept)
icons = "auto"             # default: a Nerd Font's icons (as keepane's) when UnifyTerm 0.36 says its font draws them, else emoji; "nerd" or "emoji" whatever the font
editor = "nvim"            # for e; else VISUAL, EDITOR, else notepad (Windows) or vi; or ["program", "arguments"]
shell = "pwsh"             # for T; else pwsh or powershell (Windows), SHELL or sh elsewhere
git = "/usr/bin/git"       # else found on PATH
locale = "zh-CN"           # over UnifyTerm's language
```

## What it does

| In UnifyTerm | What the plugin does |
|---|---|
| Files | The folder: folders first, then files, by name (case left out). Columns: name (an icon, the name, `/` after a folder; with UnifyTerm 0.38 a Nerd Font icon has the color of its kind: folders blue, Rust red, pictures magenta, scripts green), size, changed, git (`M` changed, `A` added, `?` untracked, `!` ignored). Hidden entries (a leading dot; Windows' hidden or system attribute) and ignored ones are faint. At most 5,000 rows. |
| Filters | *Here*: the folder. *Recent*: the files under it, newest first. *Large*: the files under it, largest first. Under it: at most 200 shown, 20,000 files looked at, 5 s; `.git`, `node_modules`, `target` and hidden folders are skipped; the status line says when the walk stopped early. |
| Details | Kind, size, changed, permissions, where a link points, git state; then a file's text with line numbers (the first 256 KiB, at most 2,000 lines), a binary file's first 512 bytes in hex, or a folder's entries. With UnifyTerm 0.38: a picture (PNG, JPEG, GIF, WebP, BMP) or a PDF's first page is shown itself, and Markdown and JSON are drawn as such (whole, within the same bounds). With UnifyTerm 0.40: a video's first frame (MP4, MKV, WebM, MOV, AVI and others; UnifyTerm needs ffmpeg, and says how to install it), and the details take half the width; `<` widens them, `>` narrows them, or drag the line. |
| Numbers (UnifyTerm 0.25) | Entries, size of the files here, changes waiting, paths given to agents. |
| `l` / `h` or `-` | Into a folder / up a folder, the cursor on the folder you left. With UnifyTerm 0.40, `l` on a file shows it whole in place of the list: a PDF's pages (`j`/`k`, PgDn/PgUp, Space turn them; `g`/`G` first and last), a picture, a video (no sound; Space pauses), Markdown, JSON or text; `h` or Esc comes back to the same row. `h` with UnifyTerm 0.36 or later (before, `h` is UnifyTerm's), also from an empty folder; on the row of views `h` stays UnifyTerm's view before, which `?` notes. |
| `.` | Show or hide hidden entries. |
| `i` Edit as text | A form with the folder as lines `/001 name`. Change a name: renamed (a `/` in it moves it into a folder, made when missing). Delete a line: to the trash. Add a line with no number: a new file, a folder when it ends with `/`. Every line is checked first: numbers twice or unknown, empty names, `.` and `..`, names that leave the folder, two entries with one name, a path under a file, names your system refuses. A folder holding a name with a line break or a control character, a space at either end, or bytes that are not Unicode, is not edited as text. |
| `=` Do the changes | Asks, listing every change (at most 30 named), then does them: the trash, renames (through a temporary name when names swap), new entries. The first failure stops the rest, and says how far it got. Another folder, or `i` again, lets kept changes go. |
| `x` | Opens the file with your system's program. With UnifyTerm 0.35 or later UnifyTerm opens it, so it stays open when the plugin stops; before 0.35 the plugin opens it, and the program may close when UnifyTerm stops the plugin (on Windows it does). |
| `e` | Your editor in a UnifyTerm tab (in Found: at the line, for vi, vim, nvim, nano, emacs, kak, micro, helix and code). |
| `T` | A terminal in a UnifyTerm tab, in this folder. |
| `c` Copy to, `m` Move to | The marked rows (or the one at the cursor) to a folder: one you used lately or a place, or a path typed. When the name is taken: skip, keep both (`name 2.txt`), or replace (the old one to the trash). Done in the background; the status line says what was done. |
| `d` | The marked rows (or the one at the cursor) to the trash; UnifyTerm asks first, naming each. |
| `p` | The paths, one a line, to the clipboard. |
| `y` | Give the marked rows (or the one at the cursor) to agents; `y` on the same ones takes them back. |
| `w` Find | Under the folder, by name (`*` and `?`) or by words in the files, into Found. |
| Places | Home, Desktop, Documents, Downloads, the folders you added, and the drives with their free space. `l` shows one in Files, `a` adds the folder Files shows, `x` takes one you added out. |
| Found | The last search: file, line, text; the details show the lines around it. `l` shows the file in its folder. At most 500 found, 20,000 files looked at, files over 2 MiB and binary ones skipped, 10 s. |

## Agents

With `ut mcp`, agents get three tools that only read:

- `files_current {}`: the folder the window shows, the entry whose details were shown last, the
  filter, and the paths you gave with `y`.
- `files_list {path?, hidden?}`: a folder's entries with kind, size, when changed and git state
  (at most 1,000).
- `files_search {path?, name?, text?, limit?}`: files under a folder by name, or the lines that
  hold the words (`limit` 1 to 500, 100 by default).

A path is absolute, `~/…`, or relative to the folder the window shows. A run for agents reads
the folders itself and what the window's run kept (`current.json`); it moves, renames, deletes and
writes nothing (only a damaged kept file is set aside, as every plugin does).

## Safe by default

- Deleting is never for good: files go to the system's trash, after a question. A sync lists
  every change before it does any, and touches only the entries the edit listed.
- A rename, a copy or a new entry never goes over a file there; replacing puts the old one in the
  trash first.
- A path goes to a program as an argument, never in shell text: `T` gives PowerShell the folder
  inside an encoded command, a POSIX shell as `$1` of `cd -- "$1"`, and `cmd` only a folder it
  cannot misread (no `&|<>^%!"`; else it asks for `pwsh`). On Windows, other shells are refused.
- A file's text, names and lines found are shown with control characters as symbols, so nothing
  in a file can move the cursor or change the terminal; agents get them on one line each.
- What is read has bounds: 256 KiB of a file's text, 5,000 rows, walks of 20,000 files and 5 or
  10 s, `git status` at most every 5 s with a time limit.
