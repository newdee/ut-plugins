The process plugin for [UnifyTerm](https://github.com/newdee/unifyterm): the machine's network and disks, over time and in the status line.

## New

- **Network chart** (UnifyTerm 0.16). The machine's network, bytes a second: down and up, over 15 minutes, 1 hour or 6 hours. Every interface is added but loopback.
- **Disks chart** (UnifyTerm 0.16). The machine's disks, bytes a second: read and written. Each drive is counted once.
- **The status line** now says the network and the disks too: `CPU 31% · memory 18.4 / 32.0 GiB · ↓ 1.2 MiB/s ↑ 80.0 KiB/s · disks read 4.0 MiB/s written 12.5 MiB/s · 412 processes`. This works with UnifyTerm 0.15 too.

The values are what moved between two samples (every `refresh_seconds`, 2 by default), divided by the time between them. They are the system's own counts. Here they matched the system's tools within 1%: PerfMon and `Get-NetAdapterStatistics` on Windows, `iostat` and `netstat` on macOS. Like the CPU, they are kept in memory for 6 hours, from when the plugin starts.

## Fixed

- **The first reading of the CPU.** When the plugin started, its first sample read the CPU once. The status line said `CPU 100%` for 2 seconds, the CPU chart began with a point at 100%, and the processes' CPU of that sample was not measured. The first sample now reads the CPU twice, 0.3 s apart, as a CPU reading needs.

## Good to know

- A virtual interface is counted: a VPN tunnel, WSL's or Docker's adapter. What goes through one also goes through the real interface, so it is counted twice.
- macOS gives each APFS volume its whole drive's counts. The volumes of one drive (`/` and `/System/Volumes/Data`) are counted once, under the drive's name.
- A disk plugged in or mounted counts from the sample after it is first seen: its first reading would hold all its device moved before.
- UnifyTerm writes the values as bytes (KiB, MiB); the axis title says "a second".

## Not changed

The processes table, its details, ending processes (`x`, `X`), the CPU and memory charts, and the tool are as in 0.2.0.

## Needs

UnifyTerm 0.15.0 or later; 0.16.0 or later for the charts.

## Install

With UnifyTerm 0.15.0 or later: `ut plugin update procs`, or `ut plugin install procs`.

By hand: download the program for your system and check it against `SHA256SUMS.txt`. On macOS and Linux, make it runnable (`chmod +x`); on macOS, remove the quarantine mark first: `xattr -d com.apple.quarantine <the program>`. Then:

```
ut plugin check -- /path/to/unifyterm-procs-0.3.0-<target>
ut plugin add procs -- /path/to/unifyterm-procs-0.3.0-<target>
```

Tested: the tests pass on Windows 11 x64 here and on Windows, macOS and Linux on GitHub Actions, with UnifyTerm 0.19's own reading of the protocol (and as UnifyTerm 0.15 and 0.16 start it), against each system's real processes, network and disks.

Acceptance record: [`docs/acceptance-procs-0.3.0.md`](https://github.com/newdee/ut-plugins/blob/procs-v0.3.0/docs/acceptance-procs-0.3.0.md).
