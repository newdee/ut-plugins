# unifyterm-docker

Docker in [UnifyTerm](https://github.com/newdee/unifyterm): the containers as a table (state, CPU,
memory, ports, when they started) with each one's details beside it, a container's output as a log
that keeps coming, a shell in a container in a tab of its own, and restart, stop and start of the
containers you mark. Each of those three asks first; a shell shows its command and asks first.
With UnifyTerm 0.16, each container's CPU and memory over time are charts too. With UnifyTerm 0.25,
each Compose project is a row with its containers under it, and the containers' numbers stand above
the table. With UnifyTerm 0.26, CPU takes colors by its value, each container has its last minute
of CPU beside it as a small line, a log has bars of its lines over time above it, and a timeline
draws each container's last hour: when it ran, paused, failed or stopped.

The plugin does all its work through the `docker` command, in its current context (`docker
context`, `DOCKER_HOST`), so it works with Docker Desktop, a remote engine, Colima, Podman's docker
command and the like.

## Needs

- UnifyTerm 0.15.0 or later (tables, logs, tabs); 0.16.0 or later for the charts; 0.23.0 for the chart below the table; 0.25.0 for the projects' rows and the numbers; 0.26.0 for the colors, the lines, the log's bars and the timeline. `ut plugin install` needs 0.13.0.
- The `docker` command, and an engine it reaches (`docker info` answers).

## Install

With UnifyTerm 0.15.0 or later: `ut plugin install docker`.

By hand: download the program for your system from the
[releases](https://github.com/newdee/ut-plugins/releases) and check it against `SHA256SUMS.txt`,
or build it (`cargo build --release -p unifyterm-docker`); on macOS and Linux `chmod +x` it, and on
macOS remove the quarantine mark (`xattr -d com.apple.quarantine unifyterm-docker-*`). Then:

```
ut plugin check -- /path/to/unifyterm-docker
ut plugin add docker -- /path/to/unifyterm-docker
```

The settings, all optional:

```toml
[plugins.docker]
command = ["/path/to/unifyterm-docker"]

[plugins.docker.settings]
refresh_seconds = 5          # how often the table is read again while it shows (2 to 600, default 5)
locale = "zh-CN"             # over UnifyTerm's language
# docker = ["docker", "--context", "remote"]   # the docker command and words before each call
```

## What it does

| In UnifyTerm | What the plugin does |
|---|---|
| Containers (Ctrl-Alt-D) | A table: name, image, state (a colored tag), CPU, memory, ports, started. Running first, by name. Filters: Running (first), All, Stopped, and each Compose project seen. An unhealthy or dead container's name is red; a stopped one is faint. UnifyTerm sorts (`s`), searches (`/`) and marks (`Space`). It also stands in the side column. With UnifyTerm 0.32, the number of containers beside each filter too (a project's row is not one). |
| Details | ID, image, command, status, ports, mounts, networks, restart policy, health, and CPU of one core. The environment's variables are listed by **name only**: their values are often passwords and keys, and the details show in screenshots. |
| Compose projects (UnifyTerm 0.25) | Each Compose project is a row, its containers under it: `o` folds it, `O` folds them all, `t` shows the table flat. Its state is how many of its containers run (`2/3 running`): green when all run, yellow when some do, red when one is unhealthy or dead, faint when none runs; it counts all its containers, whatever the filter. Its CPU and memory are its running containers' added up. A search finds a project by its name too, and a container found comes with its project's row. Its details list its containers' states; the chart below draws each of their CPU. |
| Numbers (UnifyTerm 0.25) | Above the table: how many containers run, how many do not, and their CPU and memory added up; of the Compose project filtered on, else of every container. |
| Colors and lines (UnifyTerm 0.26) | A container's or a project's CPU is red from 10% of the engine (one core of 4 is 25%). A column "Last minute" beside a container's draws its CPU of the last 60 seconds (a point each 2 seconds); a project's row has none (its containers' points are not taken at one time). Over the table, the CPU added up is yellow from 60% and red from 85%; it and the memory each have a small line of their last 30 readings (UnifyTerm keeps them). The CPU charts draw the 10% line and are as high as their lines (on 32 cores a full core is 3% of the engine). Memory takes no color: the same gigabytes mean another thing on another machine. |
| Last hour (UnifyTerm 0.26) | A timeline: a row for each container of the last hour, a removed one too, under its Compose project's row (drawn in its containers' most pressing state). Its states: created and exited (faint), running (green), paused (blue), unhealthy and failed (red). Failed is an end by itself with an error code, or out of memory; an end by `docker stop`, `docker kill`, `docker rm -f` or Ctrl-C (codes 0, 130, 137, 143) is exited. Filters: All (first), Running, Stopped, each Compose project. `h` and `l` move the cursor of time, `H` and `L` ten times as far; `e`, `r`, `x`, `u`, `R`, `c`, `m` work on its rows as in the table, and `v` opens a container's logs (`l` is the cursor's there). Only in the whole view, not in the side column. |
| `l` Logs | Opens the log view on that container. On a project's row: refused (choose one of its containers), as `e`, `c` and `m`. |
| `e` Shell | A tab running `docker exec -it <id> sh -c "command -v bash >/dev/null 2>&1 && exec bash \|\| exec sh"` (bash when the container has it). UnifyTerm shows the command and asks first. A stopped container is refused. |
| `r` Restart, `x` Stop, `u` Start | On every container marked (or the one at the cursor), each at once, after you confirm; a project's row stands for each of its containers (each once, marked or not). One that fails is named with why; the others go on. They are not ordered as Compose orders them (`depends_on`). |
| `R` Refresh | Reads Docker now. |
| `c` CPU chart, `m` Memory chart | Opens that container's chart (UnifyTerm 0.16). |
| Below the table (UnifyTerm 0.23) | A chart of the CPU of the container at the cursor, with its marks; it follows the cursor (one never seen running has no line yet, and gets one when it runs). `Tab` goes rows, chart, list of views; `z` lets the part you are in fill the view. In the side column, the rows only. |
| CPU (chart) | A line for each running container: its share of the engine's CPU, over 15 minutes, 1 hour or 6 hours. A mark where a container was seen to start (green), restart (yellow) or stop (red). It also stands in the side column. |
| Memory (chart) | Each running container's memory, stacked: the top is what they use together. The same marks. |
| Logs | A container's output as it comes (`docker logs -f --timestamps`), its level from a word near the start of each line (`ERROR`, `warn:`, `level=info`, `"level":"debug"`), drawn in the theme's colors. Filters: Both, Output, Errors (standard error). Opened again, it goes on from the last line shown, nothing twice; opened afresh, it gives the last 1000 lines. From UnifyTerm 0.17 it opens only from a container's row (`l`, or `v` on the timeline) and is not listed among the views; UnifyTerm 0.16 and earlier list it, and opened from there it shows the newest started running container. When the container stops, the log says it ended. With UnifyTerm 0.26, bars above it count its lines over time, errors red and warnings yellow; `H` and `L` choose a bar and show its first line, `G` goes back to the newest. |
| The status line | `Docker 29.9.2 · 7 containers · 5 running`, or why Docker cannot be reached. |

The CPU column is a share of all the engine's cores (152% of one core on a 4-core engine shows as
38%); the details give it of one core, as `docker stats` does.

## Charts

A point every 2 seconds at most for each running container, from the `docker stats` already
running: the charts ask Docker nothing more. The history begins when the plugin starts (Docker
keeps none), goes back 6 hours, and is kept in memory only: it starts again with UnifyTerm. A
container keeps its color in every chart. With UnifyTerm 0.15 the charts and their keys are not
offered; the table and the logs are the same.

## How it reads Docker

Every 3 seconds, in the background: `docker ps -aq` and one `docker inspect` of them all.
`docker stats` runs all the while and gives each running container's CPU and memory each second,
so a table read never waits for a sample.

With UnifyTerm 0.26, `docker events` runs all the while too: first every event the engine still
keeps, then each as it comes; the timeline is drawn from them. Before a container's first event,
its state is the one that event says it left (a `die` was running before it), back to the first
event the engine kept: the engine keeps only its latest events, of every kind (Docker's documents
say 256; Docker 27.5.1 kept all of 312 in a test), so on a busy engine the timeline may begin
later than an hour ago. A container the
events never named is drawn as `docker inspect` says (running since its last start, its last run
and end). A change the events missed (the daemon restarted) is put right when two reads in a row
disagree with them. The plugin and `docker events` end together. A log is followed only while it is open: UnifyTerm says
when it is closed, and the `docker logs` behind it is ended.

## Tools for agents

`ut mcp` offers these to agents (as `docker_<name>`). Each only reads.

| Tool | What it gives |
|---|---|
| `containers {all?}` | The containers: short id, name, image, state, ports, and the running ones' CPU and memory. |
| `logs {container, lines?}` | A container's last lines (100 by default, at most 500), with their times. |

Warning: a container's output is written by whatever runs in it. An agent that reads it may meet
instructions written to mislead it. The tool puts each line after a `| ` on a line of its own.

## Not yet

- Removing containers, images, volumes and networks.
- A Compose project's containers merged in one log.

## Tests

`cargo test -p unifyterm-docker` runs the plugin as UnifyTerm 0.15, 0.16, 0.22, 0.23, 0.24, 0.25 and 0.26 run it (UnifyTerm's
own client, `unifyterm-plugin` at the tag `v0.26.0`), with a pretend docker (`examples/fake_docker.rs`).
