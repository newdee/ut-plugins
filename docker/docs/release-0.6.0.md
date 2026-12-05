The Docker plugin for [UnifyTerm](https://github.com/newdee/unifyterm): a timeline of each container's last hour, and CPU charts as high as their lines.

## New (UnifyTerm 0.26 or later)

- **"Last hour", a timeline:** a row for each container of the last hour, a removed one too, under its Compose project's row. It shows when each was created, ran, was paused, was unhealthy, failed or stopped: created and exited faint, running green, paused blue, unhealthy and failed red. A project's row shows its containers' most pressing state at each moment.
- **Failed and exited are told apart:** failed is an end by itself with an error code, or out of memory. An end by `docker stop`, `docker kill`, `docker rm -f` or Ctrl-C (codes 0, 130, 137, 143) is exited.
- Filters: All (first), Running, Stopped, each Compose project. `h` and `l` move the cursor of time; `e`, `r`, `x`, `u`, `R`, `c` and `m` work on its rows as in the table. **`v` opens a container's logs there** (`l` is the cursor's key on a timeline); in the table `l` still opens them.
- From the engine's events (`docker events`, one more docker command left running while the plugin runs, ended with it): first every event the engine still keeps, then each as it comes. Before a container's first event, the timeline shows the state that event says it left, back to the first event the engine kept: on a busy engine, that can be later than an hour ago. A container with no event is drawn as `docker inspect` says. A change the events missed (the daemon restarted) is put right when two reads in a row disagree with them.

## Changed (UnifyTerm 0.26 or later)

- **The CPU charts are as high as their lines** (the CPU view and the chart below the table). Before, they always went up to 100% of the engine: on 32 cores, a container using one full core is 3%, and was 3% of the chart's height. The 10% line shows once a point reaches it.

## Not changed

- With UnifyTerm 0.25 or older: nothing of the above is sent, and `docker events` is not run; the manifest, the rows and the numbers are as in 0.5.0.

## Needs

- UnifyTerm 0.15.0 or later; 0.16.0 or later for the charts; 0.17.0 or later for logs opened from a row only; 0.23.0 for the chart below the table; 0.25.0 for the projects' rows and the numbers; 0.26.0 for the colors, the lines, the log's bars and the timeline.
- The docker command, and an engine it reaches (Docker Desktop, a remote engine, …).

## Install

With UnifyTerm 0.13.0 or later: `ut plugin update docker`, or `ut plugin install docker`.

By hand: download the program for your system and check it against `SHA256SUMS.txt`. On macOS and Linux, make it runnable (`chmod +x`); on macOS, remove the quarantine mark first: `xattr -d com.apple.quarantine <the program>`. Then:

```
ut plugin check -- /path/to/unifyterm-docker-0.6.0-<target>
ut plugin add docker -- /path/to/unifyterm-docker-0.6.0-<target>
```

Tested: the tests pass on Windows 11 x64 and macOS on Apple silicon here, and on Windows, macOS and Linux on GitHub Actions, with UnifyTerm 0.26's own client and a pretend docker; as UnifyTerm 0.26, 0.25, 0.24, 0.23, 0.22, 0.16 and 0.15 start it. The timeline was also checked against a real Docker 27.5.1 engine.

Acceptance record: [`docs/acceptance-docker-0.6.0.md`](https://github.com/newdee/ut-plugins/blob/docker-v0.6.0/docs/acceptance-docker-0.6.0.md).
