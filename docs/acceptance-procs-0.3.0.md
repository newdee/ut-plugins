# procs 0.3.0: the machine's network and disks

What was asked: a panel of the host's resources, top-like. Three things were chosen:

- the network as a chart;
- the disks as a chart;
- the rates in the status line.

They are built on procs, which already had the processes table and the CPU and memory charts.

What changed:

- `sample.rs`: `IoReader` reads sysinfo's networks and disks. `rates` gives bytes a second from what moved since the reading before.
  - Loopback is left out.
  - Each device is counted once.
  - A disk new since the reading before is not counted, the one time.
  - Readings closer than 250 ms keep the rate before.
  - The first sample looks twice (this fixes the CPU at 100%).
- `charts.rs`: the charts `network` (down, up) and `disk` (read, write), bytes, kept 6 hours.
- `main.rs`: `status_of`.
- `words.rs`.
- sysinfo features `disk` and `network`. These are features of the crate already used, so there is no new dependency.

## Where the numbers come from (measured before the code)

A probe in a scratch folder, sysinfo 0.40.5 alone, and the system's own tools over the same seconds, with 200 MB written meanwhile.

| | sysinfo | the system | difference |
|---|---|---|---|
| Windows disk read | 26,720,397 B/s | PerfMon 26,704,192 B/s | 0.06% |
| Windows disk write | 34,361,791 B/s | PerfMon 34,370,694 B/s | 0.03% |
| Windows Ethernet down | 6,854 B/s | `Get-NetAdapterStatistics` 6,850 B/s | 0.06% |
| macOS disk (read + written, one volume) | 35.3 MiB/s | `iostat` 35.4 MB/s over 6 s | 0.3% |
| macOS en0 down | 247,515 B/s | `netstat -ib` ≈ 247,980 B/s | 0.2% |
| macOS en0 up | 7,375 B/s | `netstat -ib` ≈ 7,449 B/s | 1% |

What this showed:

- **Windows** lists only the interfaces with a hardware address: not Tailscale, FlClash or loopback. It does list WSL's vEthernet.
- **macOS** lists its `utun`/`feth` tunnels. It gives `/` and `/System/Volumes/Data` the same counts, because sysinfo walks up to the drive's `IOBlockStorageDriver`. Added up, the two volumes would count the drive twice.
- **Dedupe**: it was first planned by equal totals. That was dropped: the two volumes' rates differed (673,041 and 630,805 B/s), because sysinfo reads them one after another within one refresh. Under load their totals differ too.
  - Dedupe is now by device: the name on macOS and Linux ("Macintosh HD"; `/dev/sda2`).
  - On Windows it is the mount point, because a volume label may be empty or shared.

## Round 1 (counted, then reset by round 2): tests, the mechanism alive

- **Test**: fmt 0, clippy 0, `cargo test --workspace`: 194 passed, 0 failed, 7 ignored.
- **Mutations**: 8 made, 8 caught. P5 did not apply at first, because rustfmt had changed the line; it was rerun with the line as it stands, and caught.
  - P1: loopback counted.
  - P2: each volume counted.
  - P3: readings too close give none.
  - P4: rates never recorded.
  - P5: rates never told.
  - P6: status line without rates.
  - P7: disk chart refused.
  - P8: a rate over the wrong time.

## Round 2 (not counted): the real plugin against the system's tools

- **Windows**: the release binary, started as UnifyTerm 0.16 starts it, for 16 s, with 300 MB written.
  - The burst's window said `written 145.1 MiB/s`.
  - The 9 status lines add up to about 379e6 B written in 18 s. PerfMon says 367e6 B in 15 s; the 3 s more, at 3–5 MiB/s in the background, are the difference. This is an inference: the windows are not aligned.
  - Down was about 5,150 B/s, Ethernet's only. All adapters together gave 7,422 B/s, Tailscale and FlClash included.
- **macOS** (the branch at 648039a, built in `/tmp` with its own `CARGO_HOME`):
  - Tests: 10 + 6 passed.
  - The live run's burst window said read 2.2 + written 152.0 MiB/s, where `iostat` said 159.1 MB/s.
  - The 8 windows add up to 326 MiB, where `iostat` adds up to 335 MiB: 3%, with the windows offset. Counted twice it would be about 650 MiB.
- **Finding (bug from before this change, 0.2.0)**: the first status line said `CPU 100%`.
  - Cause: the watch's first sample read the CPU once, and sysinfo's CPU is the difference of two readings. The CPU chart's first point was 100% too.
  - `Plugin::sample` already looked twice when it had nothing kept; the watch did not.
  - Kind: an edge case of the common assumption "a first reading is a measurement".
  - Fixed at the root: `Sampler::sample` looks twice the first time, for every caller, and `Plugin::sample`'s own copy is gone.
  - Test: the first sample takes `SECOND_LOOK` or more and has rates. Mutation P9 (one look) was caught.
  - After the fix, the first line said `CPU 11%` on Windows and `CPU 27%` on macOS.
- **Docs fixed with it**: "rates from the second sample on" is no longer so, because the first sample has them now.

## Round A (not counted): docs against code

- **Test**: fmt 0, clippy 0; 194 passed.
- Every new word is used: 10 of 10, one place each.
- **Finding**: the root README's procs line still said "the CPU and memory as charts". Fixed.

## Round B (not counted): boundaries

- **Test**: 195 passed.
- **New interfaces**: they start at 0 on Linux, macOS and Windows. In sysinfo's source a new entry has `old = current`.
- **Finding (new disks)**: a new disk entry starts with `old_read_bytes = 0` (Linux `new_disk`).
  - So its first reading gives all its device moved since it was attached, or on macOS the whole drive's counts since boot.
  - A drive plugged in, or a volume mounted (a Time Machine snapshot), would put a spike of up to hundreds of GB in the chart. Under the drive's name, it could also be the volume counted for the drive.
  - Fix: a disk entry listed for the first time (by mount point) adds nothing that reading.
  - Tests: a new snapshot listed first with 300 GB, and a drive plugged in: only the drive listed before counts.
  - Mutation P10 (new counted): caught.
  - Mutation P11 (the list never updated): **not caught** at first. A test was added: all disks taken as new give 0, and are listed after. P11 was then caught.

## Round C (clean 1): the code, its paths, its locks

- **Test**: fmt 0, clippy 0; 195 passed, 0 failed, 7 ignored.
- **Review**:
  - Sampler and charts are each behind their own lock, and neither is taken inside the other.
  - In a watched run, a row's read takes the kept sample, so two callers never sample at once.
  - With no networks or disks readable, `io` is none: the status line has no rates, and the charts' series are empty.
  - Memory: 4 series × 6 h / 2 s = 10,800 points each, about 0.7 MB.

## Round D (clean 2): the same thing again, and on macOS

- **Windows**: `cargo test -p unifyterm-procs` 3 times. All exit 0, and the result lines are the same, times taken out.
- **macOS** at 47884c3: the same tests twice, 11 + 6 passed each time, the same lines. The live run's first status line had its rates and `CPU 27%`.
- The first try on macOS ran the old commit. `git pull` into a shallow clone refuses to merge, so the check script was at fault, not the code. With `git fetch --depth 1` and `reset --hard FETCH_HEAD`, only that item was run again.

## Round E (clean 3): the change as a whole

- **Test**: fmt 0, clippy 0; 195 passed, 0 failed, 7 ignored.
- Cargo.lock changes procs' version only.
- Private names, ids and addresses in the diff: 0.
- **Claims checked against the code or the measurements**: 9 of 9.
  - Loopback is left out.
  - Each drive is counted once.
  - New disks are not counted the first time.
  - The status line's form is as the README shows.
  - The rates are in the status line with UnifyTerm 0.15 too.
  - The ranges are 15m, 1h and 6h.
  - Linux's sources are `/sys/class/net` and `/proc/diskstats` (sysinfo's source).
  - Windows lists no VPN tunnel here.
  - The second look is 0.3 s.

Accepted: rounds C, D and E clean in a row.

## Left as they are

- **A virtual interface (VPN, WSL, Docker) is counted**, and what goes through it is counted twice. Telling virtual from real differs by system and has no sure sign in sysinfo. Said in the README and the notes.
- **The axis shows bytes, not bytes a second**: UnifyTerm's y kinds are number, bytes, share and duration. The axis title says "a second". A `bytes a second` kind would be UnifyTerm's to add.
- **A row read before the watch's first sample is kept** samples by itself. The watch's sample right after it reads the CPU less than 200 ms later. This was so in 0.2.0 too, and it lasts one sample.
