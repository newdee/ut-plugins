The Docker plugin for [UnifyTerm](https://github.com/newdee/unifyterm). A fix found by its first run against a real engine.

## Fixed

- **No `docker stats` left running.** When UnifyTerm stopped the plugin, the `docker stats` it keeps running (and any log it was following) went on running on its own. With a container running, it soon ended by itself; with none running it writes nothing, never learned, and stayed — one more each time the plugin was started. The plugin now ends every program it started before it ends.

## Checked against a real engine

Kiri 0.2.1 (Docker API 27.5.1, through the `kiri` docker context), read only: the table in about a second after the start, each container's details in under a millisecond with the environment's names only, a stopped container's log opened in 41 ms and told as ended, both tools answered; nothing left running after.

## Needs

- UnifyTerm 0.15.0 or later.
- The docker command, and an engine it reaches (Docker Desktop, Kiri, a remote engine, …).

## Install

With UnifyTerm 0.15.0 or later: `ut plugin update docker`, or `ut plugin install docker`.

By hand: download the program for your system and check it against `SHA256SUMS.txt`. On macOS and Linux, make it runnable (`chmod +x`); on macOS, remove the quarantine mark first: `xattr -d com.apple.quarantine <the program>`. Then:

```
ut plugin check -- /path/to/unifyterm-docker-0.1.1-<target>
ut plugin add docker -- /path/to/unifyterm-docker-0.1.1-<target>
```

Tested: the tests pass on Windows 11 x64 here and on Windows, macOS and Linux on GitHub Actions, with UnifyTerm 0.15's own reading of the protocol and a pretend docker; and the check above against Kiri.

Acceptance record: [`docs/acceptance-docker-procs-0.1.0.md`](https://github.com/newdee/ut-plugins/blob/docker-v0.1.1/docs/acceptance-docker-procs-0.1.0.md) (its last part).