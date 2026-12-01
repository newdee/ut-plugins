The Docker plugin for [UnifyTerm](https://github.com/newdee/unifyterm): the log view belongs to a container.

## Changed (UnifyTerm 0.17)

- **Logs open from a container's row only.** With UnifyTerm 0.17 the Logs view is no longer listed among the plugin's views or in the plugins' panel: `l` on a container opens it, and it shows in the list of views as "Logs · <the container's name>" until you go to another view. A log only means something for one container, so it no longer stands beside the containers table as a view of its own.

## Not changed

- With UnifyTerm 0.15 and 0.16, which do not know this, Logs is listed as before, and opened from there it shows the newest started running container, as in 0.2.0.
- The containers table, the CPU and memory charts and the tools are as in 0.2.0.

## Needs

- UnifyTerm 0.15.0 or later; 0.16.0 or later for the charts; 0.17.0 or later for logs opened from a row only.
- The docker command, and an engine it reaches (Docker Desktop, Kiri, a remote engine, …).

## Install

With UnifyTerm 0.15.0 or later: `ut plugin update docker`, or `ut plugin install docker`.

By hand: download the program for your system and check it against `SHA256SUMS.txt`. On macOS and Linux, make it runnable (`chmod +x`); on macOS, remove the quarantine mark first: `xattr -d com.apple.quarantine <the program>`. Then:

```
ut plugin check -- /path/to/unifyterm-docker-0.2.1-<target>
ut plugin add docker -- /path/to/unifyterm-docker-0.2.1-<target>
```

Tested: the tests pass on Windows 11 x64 here and on Windows, macOS and Linux on GitHub Actions, with UnifyTerm 0.17's own reading of the protocol (and as UnifyTerm 0.15 and 0.16 start it) and a pretend docker.

Acceptance record: [`docs/acceptance-docker-procs-0.2.0.md`](https://github.com/newdee/ut-plugins/blob/docker-v0.2.1/docs/acceptance-docker-procs-0.2.0.md) (its last part).
