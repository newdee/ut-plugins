The Docker plugin for [UnifyTerm](https://github.com/newdee/unifyterm): the containers under their Compose projects, under the containers' numbers.

## New (UnifyTerm 0.25 or later)

- **Each Compose project is a row, its containers under it.** `o` folds a project, `O` folds them all, `t` shows the table flat. A project's state is how many of its containers run (`2/3 running`): green when all run, yellow when some do, red when one is unhealthy or dead, faint when none runs. It counts all its containers, whatever the filter. Its CPU and memory are its running containers' added up.
- **A search finds a project by its name**, and a container found comes with its project's row above it.
- **Numbers above the table:** how many containers run, how many do not, and their CPU and memory added up. With a project's filter, they are that project's.
- **A project's row acts for its containers.** Restart, stop and start on it act on each of its containers, each once (marked with some of them too). They run at once, not in Compose's `depends_on` order. Its details list its containers' states. The chart below draws the CPU of each of its containers. Logs, the shell and the charts (`l`, `e`, `c`, `m`) refuse a project's row, and say to choose one of its containers.

## Fixed

- **CPU and memory with Docker 27.** Docker 27 ends each line of `docker stats` with a terminal code (`ESC[K`). The plugin read nothing from such a line, so the CPU and memory columns and the charts stayed empty. It now reads the JSON on the line and passes over the codes before and after it. Found on Docker 27.5.1 here; the plugin had passed over codes before the JSON only.
- A blank Compose project label (`com.docker.compose.project` set to spaces) is no project: it made an empty filter.

## Not changed

- With UnifyTerm 0.24 or older: no project rows and no numbers; the table is as in 0.3.0. (An older UnifyTerm would draw a project's row as one more container.)
- The Compose projects are still filters, as before.
- In the side column, the table shows its rows only, flat.
- The CPU and Memory charts, the logs and the tools are as in 0.3.0.

## Needs

- UnifyTerm 0.15.0 or later; 0.16.0 or later for the charts; 0.17.0 or later for logs opened from a row only; 0.23.0 for the chart below the table; 0.25.0 for the projects' rows and the numbers.
- The docker command, and an engine it reaches (Docker Desktop, a remote engine, …).

## Install

With UnifyTerm 0.13.0 or later: `ut plugin update docker`, or `ut plugin install docker`.

By hand: download the program for your system and check it against `SHA256SUMS.txt`. On macOS and Linux, make it runnable (`chmod +x`); on macOS, remove the quarantine mark first: `xattr -d com.apple.quarantine <the program>`. Then:

```
ut plugin check -- /path/to/unifyterm-docker-0.4.0-<target>
ut plugin add docker -- /path/to/unifyterm-docker-0.4.0-<target>
```

Tested: the tests pass on Windows 11 x64 and macOS on Apple silicon here, and on Windows, macOS and Linux on GitHub Actions, with UnifyTerm 0.25's own client and a pretend docker; as UnifyTerm 0.25, 0.24, 0.23, 0.22, 0.16 and 0.15 start it.

Acceptance record: [`docs/acceptance-docker-0.25.md`](https://github.com/newdee/ut-plugins/blob/docker-v0.4.0/docs/acceptance-docker-0.25.md).
