The Docker plugin for [UnifyTerm](https://github.com/newdee/unifyterm): containers, their logs and a shell in them, through the docker command. First release; it needs UnifyTerm 0.15.

## New

- **Containers (Ctrl-Alt-D).** A table of every container: name, image, state, CPU, memory, ports, when it started; running first. Filters: running, all, stopped, and each Compose project. An unhealthy container is red, a stopped one faint. Beside it, the container's details: ID, image, command, ports, mounts, networks, restart policy, health; the environment's variables by name only, never their values. It also stands in the side column.
- **Logs.** `l` opens a container's output as it comes, each line's level drawn in the theme's colors, standard output and standard error apart or together. Opened again, it goes on from the last line shown; when the container stops, the log says it ended.
- **A shell in a tab.** `e` opens a tab running `docker exec -it` with bash when the container has it, else sh. UnifyTerm shows the command and asks first.
- **Restart, stop, start** (`r`, `x`, `u`) every container marked, each at once, after you confirm; one that fails is named with why.
- **Light on Docker:** the containers are read every 3 seconds in the background; their CPU and memory come from `docker stats` left running, so the table never waits for a sample. A log is followed only while it is open.
- **Tools for agents** (`ut mcp`, read only): `docker_containers`, `docker_logs`.

## Warning

A container's output is written by whatever runs in it; an agent that reads it through `docker_logs` may meet instructions written to mislead it. The tool only reads and sets each line apart.

## Needs

- UnifyTerm 0.15.0 or later.
- The docker command, and an engine it reaches. It follows the docker command's own context (`docker context`, `DOCKER_HOST`).

## Install

With UnifyTerm 0.15.0 or later: `ut plugin install docker`.

By hand: download the program for your system and check it against `SHA256SUMS.txt`. On macOS and Linux, make it runnable (`chmod +x`); on macOS, remove the quarantine mark first: `xattr -d com.apple.quarantine <the program>`. Then:

```
ut plugin check -- /path/to/unifyterm-docker-0.1.0-<target>
ut plugin add docker -- /path/to/unifyterm-docker-0.1.0-<target>
```

Tested: the tests pass on Windows 11 x64 here and on Windows, macOS and Linux on GitHub Actions, with UnifyTerm 0.15's own reading of the protocol and a pretend docker.

Acceptance record: [`docs/acceptance-docker-procs-0.1.0.md`](https://github.com/newdee/ut-plugins/blob/docker-v0.1.0/docs/acceptance-docker-procs-0.1.0.md).
