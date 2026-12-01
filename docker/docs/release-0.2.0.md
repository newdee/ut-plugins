The Docker plugin for [UnifyTerm](https://github.com/newdee/unifyterm): each container's CPU and memory over time, as UnifyTerm 0.16's charts.

## New (UnifyTerm 0.16)

- **CPU chart.** A line for each running container: its share of the whole engine's CPU, over 15 minutes, 1 hour or 6 hours. It also stands in the side column, as a small line a container.
- **Memory chart.** Each running container's memory, stacked: the top is what they use together.
- **Marks.** Where the plugin saw a container start (green), restart (yellow) or stop (red), a line with its name, on both charts. A container made and started, or removed while running, is marked too.
- **From the table.** `c` on a container opens its CPU chart, `m` its memory chart: that container alone.
- A container keeps its color in every chart, and its name after it is gone.

The points come from the `docker stats` the plugin already runs, one every 2 seconds at most for each container: the charts ask Docker nothing more. The history begins when the plugin starts (Docker keeps none), goes back 6 hours, and is kept in memory only.

## Not changed

With UnifyTerm 0.15 the charts and their keys are not offered; the table, the logs and the tools are as in 0.1.1.

## Needs

- UnifyTerm 0.15.0 or later; 0.16.0 or later for the charts.
- The docker command, and an engine it reaches (Docker Desktop, Kiri, a remote engine, …).

## Install

With UnifyTerm 0.15.0 or later: `ut plugin update docker`, or `ut plugin install docker`.

By hand: download the program for your system and check it against `SHA256SUMS.txt`. On macOS and Linux, make it runnable (`chmod +x`); on macOS, remove the quarantine mark first: `xattr -d com.apple.quarantine <the program>`. Then:

```
ut plugin check -- /path/to/unifyterm-docker-0.2.0-<target>
ut plugin add docker -- /path/to/unifyterm-docker-0.2.0-<target>
```

Tested: the tests pass on Windows 11 x64 here and on Windows, macOS and Linux on GitHub Actions, with UnifyTerm 0.16's own reading of the protocol (and as UnifyTerm 0.15 starts it) and a pretend docker.

Acceptance record: [`docs/acceptance-docker-procs-0.2.0.md`](https://github.com/newdee/ut-plugins/blob/docker-v0.2.0/docs/acceptance-docker-procs-0.2.0.md).
