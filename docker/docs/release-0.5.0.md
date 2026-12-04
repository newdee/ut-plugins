The Docker plugin for [UnifyTerm](https://github.com/newdee/unifyterm): CPU colored by its value, each container's last minute of CPU, and a log's lines counted over time.

## New (UnifyTerm 0.26 or later)

- **A container's CPU is red from 10% of the engine** (one core of a 4-core engine is 25%). A project's row too: its containers' CPU added up.
- **A column "Last minute"** beside a container's CPU draws its CPU of the last 60 seconds as a small line (a point each 2 seconds, from the `docker stats` already running). A project's row has none: its containers' points are not taken at one time.
- **The numbers above the table:** the CPU added up is yellow from 60% and red from 85% of the engine. It and the memory each have a small line of their last 30 readings, kept by UnifyTerm.
- **The CPU charts** (the CPU view and the chart below the table) draw the 10% line, and the points above it in red.
- **A log has bars above it**: its lines over time, errors red, warnings yellow. `H` and `L` choose a bar and show its first line; `G` goes back to the newest.

## Not changed

- With UnifyTerm 0.25 or older: nothing of the above is sent; the manifest, the rows and the numbers are as in 0.4.0.
- Memory takes no color: the same gigabytes mean another thing on another machine.
- The keys: `l` still opens a container's logs. `H` and `L` are UnifyTerm's on a log's lines only.

## Needs

- UnifyTerm 0.15.0 or later; 0.16.0 or later for the charts; 0.17.0 or later for logs opened from a row only; 0.23.0 for the chart below the table; 0.25.0 for the projects' rows and the numbers; 0.26.0 for the colors, the lines and the log's bars.
- The docker command, and an engine it reaches (Docker Desktop, a remote engine, …).

## Install

With UnifyTerm 0.13.0 or later: `ut plugin update docker`, or `ut plugin install docker`.

By hand: download the program for your system and check it against `SHA256SUMS.txt`. On macOS and Linux, make it runnable (`chmod +x`); on macOS, remove the quarantine mark first: `xattr -d com.apple.quarantine <the program>`. Then:

```
ut plugin check -- /path/to/unifyterm-docker-0.5.0-<target>
ut plugin add docker -- /path/to/unifyterm-docker-0.5.0-<target>
```

Tested: the tests pass on Windows 11 x64 and macOS on Apple silicon here, and on Windows, macOS and Linux on GitHub Actions, with UnifyTerm 0.26's own client and a pretend docker; as UnifyTerm 0.26, 0.25, 0.24, 0.23, 0.22, 0.16 and 0.15 start it.

Acceptance record: [`docs/acceptance-rules-0.26.md`](https://github.com/newdee/ut-plugins/blob/docker-v0.5.0/docs/acceptance-rules-0.26.md).
