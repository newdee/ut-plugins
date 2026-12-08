The files plugin for [UnifyTerm](https://github.com/newdee/unifyterm), its first release: your folders run with the keys, a file's text beside the list, a folder edited as text and synced (as mini.files), copies, moves and the trash for many files at once, and a terminal or an editor where you are, for you and for agents.

## New

- **Files**: the folder, folders first, then files by name. Columns: name (with an icon), size, changed, git (`M`, `A`, `?`, `!`). Hidden and ignored entries are faint. **`l`** goes into a folder, **`-`** up, the cursor on the folder you left; **`.`** shows or hides hidden entries.
- **Filters**: *Here*, *Recent* (the newest files under the folder), *Large* (the largest), with bounded walks that skip `.git`, `node_modules`, `target` and hidden folders.
- **Details**: a file's text with line numbers, a binary file's first bytes in hex, a folder's entries; kind, size, permissions, link target, git state.
- **`i` Edit as text, `=` Do the changes**: the folder as numbered lines. Rename by changing a name (a `/` moves it into a folder), trash by deleting a line, make a file or folder by adding one. Every line is checked first; `=` lists every change, then does them in order (names may swap). The first failure stops the rest.
- **`c` Copy to, `m` Move to**: the marked rows to a folder used lately, a place, or a typed path; skip, keep both, or replace when the name is taken.
- **`d`** to the trash (asks first), **`p`** paths to the clipboard, **`x`** open with the system, **`e`** your editor in a tab, **`T`** a terminal in a tab, in this folder.
- **`w` Find**: by name (`*`, `?`) or by words in the files, into **Found**; `l` shows a result in its folder, `e` opens it at the line.
- **Places**: home, Desktop, Documents, Downloads, folders you add, and drives with their free space.
- **Agents**: `ut mcp` gives `files_current` (the folder shown, the entry at the cursor, the paths you gave with `y`), `files_list` and `files_search`.
- With UnifyTerm 0.25: numbers above the table (entries, size, changes waiting, given to agents). With UnifyTerm 0.32: the number of rows beside each filter.

## Safe by default

- Nothing is deleted for good: the system's trash, after a question. A sync lists every change first and touches only the entries the edit listed; nothing is written over a file there.
- When the folder changes after you start an edit (another program, or a copy here), the edit and its sync are refused and you press `i` again: nothing is done to a folder the edit was not checked against. A path under a file, or a name longer than the system takes, is refused before anything is done.
- A move goes by copy and remove only across disks; a file another program holds is not left copied.
- The git column never takes git's index lock, so a `git commit` of yours at the same moment does not fail.
- Paths go to programs as arguments, never in shell text.
- File text and names are shown with control characters as symbols.
- A run for agents only reads (only a damaged kept file is set aside).
- Reads have bounds: 256 KiB of text, 5,000 rows, walks of 20,000 files and 5 or 10 s.

## Needs

- UnifyTerm 0.30.0 or later.
- `git` on PATH for the git column (optional).
- macOS: the trash goes through Finder (Put Back works); the first time, macOS may ask whether UnifyTerm may control Finder.

## Install

With UnifyTerm 0.30.0 or later: `ut plugin install files`.

By hand: download the program for your system and check it against `SHA256SUMS.txt`. On macOS and Linux, make it runnable (`chmod +x`); on macOS, remove the quarantine mark first: `xattr -d com.apple.quarantine <the program>`. Then:

```
ut plugin check -- /path/to/unifyterm-files-0.1.0-<target>
ut plugin add files -- /path/to/unifyterm-files-0.1.0-<target>
```
