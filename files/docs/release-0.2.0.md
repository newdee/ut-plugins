The files plugin for [UnifyTerm](https://github.com/newdee/unifyterm), 0.2.0: icons in color and files shown in the details, with UnifyTerm 0.38.

## New

- Icons in color (UnifyTerm 0.38): a Nerd Font icon has the color of its kind, apart from the name: folders blue, Rust red, pictures magenta, shell scripts green, plain text in the words' color. In *Files*, *Places* and *Found*. Emoji keep their own colors.
- Pictures and PDFs in the details (UnifyTerm 0.38): a PNG, JPEG, GIF, WebP or BMP picture, or a PDF's first page, is shown at the right in place of its bytes.
- Markdown and JSON in the details (UnifyTerm 0.38): a `.md` file is drawn as Markdown, a `.json` file laid out and colored as `jq` does. A file over 256 KiB or 2,000 lines keeps the numbered text.

## Changed

- With UnifyTerm 0.38, sorting by name and the search read the name alone, not the icon before it.
- Older UnifyTerm versions see the names, the icons and the details as before.

## Needs

- UnifyTerm 0.30.0 or later; 0.32.0 for the counts beside the filters; 0.35.0 for `x` through UnifyTerm; 0.36.0 for `h` and for `icons = "auto"` to see the font; 0.38.0 for the colors and for pictures, PDFs, Markdown and JSON in the details.

## Install

With UnifyTerm 0.30.0 or later: `ut plugin install files` (or `ut plugin update files`).

By hand: download the program for your system and check it against `SHA256SUMS.txt`. On macOS and Linux, make it runnable (`chmod +x`); on macOS, remove the quarantine mark first: `xattr -d com.apple.quarantine <the program>`. Then:

```
ut plugin check -- /path/to/unifyterm-files-0.2.0-<target>
ut plugin add files -- /path/to/unifyterm-files-0.2.0-<target>
```

Acceptance record: [`docs/acceptance-files-0.2.0.md`](https://github.com/newdee/ut-plugins/blob/files-v0.2.0/docs/acceptance-files-0.2.0.md).
