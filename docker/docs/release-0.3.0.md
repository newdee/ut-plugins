The Docker plugin for [UnifyTerm](https://github.com/newdee/unifyterm): the CPU of the container at the cursor, drawn below the table.

## New (UnifyTerm 0.23 or later)

- **A chart below the containers table.** It draws the CPU of the container at the cursor, with the marks where it was seen to start, stop or restart. It follows the cursor. A container never seen running has an empty line under its name, which fills as soon as it runs. `Tab` goes rows, chart, list of views; `z` lets the part you are in fill the view.

## Not changed

- In the side column, the table shows its rows only, as before.
- The CPU and Memory charts, `c` and `m` on a container, the logs and the tools are as in 0.2.2.
- With UnifyTerm 0.22 or older, the table is drawn alone, as before.

## Needs

- UnifyTerm 0.15.0 or later; 0.16.0 or later for the charts; 0.17.0 or later for logs opened from a row only; 0.23.0 for the chart below the table.
- The docker command, and an engine it reaches (Docker Desktop, Kiri, a remote engine, …).

## Install

With UnifyTerm 0.13.0 or later: `ut plugin update docker`, or `ut plugin install docker`.

By hand: download the program for your system and check it against `SHA256SUMS.txt`. On macOS and Linux, make it runnable (`chmod +x`); on macOS, remove the quarantine mark first: `xattr -d com.apple.quarantine <the program>`. Then:

```
ut plugin check -- /path/to/unifyterm-docker-0.3.0-<target>
ut plugin add docker -- /path/to/unifyterm-docker-0.3.0-<target>
```

Tested: the tests pass on Windows 11 x64 here and on Windows, macOS and Linux on GitHub Actions, with UnifyTerm 0.23's own client and a pretend docker; as UnifyTerm 0.23, 0.22, 0.16 and 0.15 start it.

Acceptance record: [`docs/acceptance-chart-below-0.23.md`](https://github.com/newdee/ut-plugins/blob/docker-v0.3.0/docs/acceptance-chart-below-0.23.md).
