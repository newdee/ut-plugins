The files plugin for [UnifyTerm](https://github.com/newdee/unifyterm), 0.3.0: files shown whole, videos in the details, and wider details (UnifyTerm 0.40).

## New

- `l` on a file shows it whole in place of the list (UnifyTerm 0.40): a PDF with all its pages (`j`/`k`, PgDn/PgUp or Space turn them; `g`/`G` go to the first and the last), a picture fit to the window, a video played (no sound; Space pauses), Markdown, JSON or text scrolled. `h` or Esc comes back to the same row. `l` on a folder still goes into it.
- A video's first frame in the details (MP4, M4V, MKV, WebM, MOV, AVI, WMV, FLV, MPG). UnifyTerm draws it with ffmpeg, and says how to install ffmpeg when it is missing.
- The details take half the width in *Files* and *Found*, since they show the file itself. `<` widens them, `>` narrows them, or drag the line between them. *Places* keeps the narrow details.

## Changed

- The key list names `l` "Open folder or preview file" with UnifyTerm 0.40 (before: "Open folder").

## Unchanged with an older UnifyTerm

- Before 0.40, `l` on a file says "Not a folder: x opens it, e edits it", as before. A video's details show its first bytes in hex, as before, and the details keep their width.

## Needs

- UnifyTerm 0.30.0 or later; 0.32.0 for the counts beside the filters; 0.35.0 for `x` through UnifyTerm; 0.36.0 for `h` and for `icons = "auto"` to see the font; 0.38.0 for the colors and for pictures, PDFs, Markdown and JSON in the details; 0.40.0 for the whole-file preview, videos in the details and the wider details.

## Install

With UnifyTerm 0.30.0 or later: `ut plugin install files` (or `ut plugin update files`).

By hand: download the program for your system and check it against `SHA256SUMS.txt`. On macOS and Linux, make it runnable (`chmod +x`); on macOS, remove the quarantine mark first: `xattr -d com.apple.quarantine <the program>`. Then:

```
ut plugin check -- /path/to/unifyterm-files-0.3.0-<target>
ut plugin add files -- /path/to/unifyterm-files-0.3.0-<target>
```

Acceptance record: [`docs/acceptance-files-0.3.0.md`](https://github.com/newdee/ut-plugins/blob/files-v0.3.0/docs/acceptance-files-0.3.0.md).
