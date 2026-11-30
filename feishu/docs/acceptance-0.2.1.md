# feishu 0.2.1: acceptance record

0.2.1 does not change the plugin's code. It adds release by CI (`.github/workflows/release.yml`,
`ci.yml`), `cargo xtask check|catalog`, and `plugins.json` for UnifyTerm's plugin source
(UnifyTerm `docs/plan-plugins.md`, "插件源").

Rule: each round is one review plus the full tests. A round that finds a problem does not count.
Acceptance needs three clean rounds in a row, each from a different side.

Environment: Windows 11 x64, Rust 1.100.1; macOS aarch64 (Rust 1.96.0, UnifyTerm 0.12.0); GitHub
Actions windows-latest, macos-latest, ubuntu-latest with Rust 1.100.1.

| Round | Side | Found | Counts |
|---|---|---|---|
| 1 | Independent review of the workflows, xtask and docs | 2 bugs: a rerun after a failed push to main stopped at `gh release create` (the Release existed); the notes said the Intel macOS program was tested (no test runs on Intel). 5 risks: `ut plugin install` is in no released UnifyTerm yet (docs said nothing of the version); a queued release could be cancelled by the concurrency group; the workflow named the package, program and notes by a convention of its own while xtask read them from cargo metadata; Rust stable not fixed, so a new lint could stop a release; a macOS program from a browser is quarantined. Nits: unknown fields of plugins.json dropped; a misspelled option taken | No |
| 2 | Mechanisms alive | None. 10 mutations of xtask (sha padding, order, newer version, options, two programs for one key, tag version, unknown fields, homepage, old sums counted, format), 10 caught. Full tests 26 + 23 + 9 pass. `catalog` twice: plugins.json and SHA256SUMS.txt the same bytes; sha256 the same as `Get-FileHash` | Yes (1) |
| 3 | Real systems | 1 bug: the check step piped `cargo xtask check` to `tee` in bash without pipefail (GitHub's default `bash -e`), so a bad tag passed. Fixed (`set -o pipefail`). CI's first run on e7f94a3: fmt, clippy, tests pass on Ubuntu (77 s), macOS (109 s), Windows (131 s). On the Mac: 26 + 23 tests pass; the release program is `Mach-O arm64` and answers the greeting; the Mac has no Rosetta | No |
| 4 | Edge inputs | None. 13 odd calls of xtask (no command, no tag, `feishu`, an unknown plugin, another version, `-rc1`, no dist, a missing dist, an empty dist, a broken plugins.json, format 2, a missing folder, an unknown command): each refused with why; the broken plugins.json not touched. In bash: the check step without pipefail exits 0 on a bad tag, with it 1; a good tag 0 | Yes (1) |
| 5 | Logic and invariants | None. The push to main against local repositories, with another release pushed between fetch and push: attempt 1 refused, attempt 2 rebuilt plugins.json from the new main and pushed; both entries kept; a rerun changes nothing | Yes (2) |
| 6 | Static consistency | None. Both workflows parse; the 5 outputs of `check` are each declared and used; each claim in the README files and the notes matches a step; every `[package.metadata.ut-plugin]` field is read. Full tests 26 + 23 + 9 pass | Yes (3) |

## The release run

Tag `feishu-v0.2.1` on 284c3c7; the Release workflow passed every job (check, tests on three
systems, four builds, release) and committed ec276ae `plugins.json: feishu 0.2.1`.

- The programs: `PE32+ x86-64`; `Mach-O arm64`; `Mach-O x86_64`; Linux `ELF x86-64, static-pie`.
  Each answered the greeting on its runner; the Intel macOS one under Rosetta.
- The four downloaded programs have the sums in `SHA256SUMS.txt` and in `plugins.json`
  (4 of 4). `https://raw.githubusercontent.com/newdee/ut-plugins/HEAD/plugins.json` answers 200
  with feishu 0.2.1 and its 4 builds.
- `ut plugin check` (0.12.0) with the downloaded programs: Windows x64 here, hello 29 ms; macOS
  Apple silicon on the Mac, after `shasum -c` OK, hello 3062 ms the first time (macOS checks a new
  program), then 4 ms and 3 ms. Both show the view, 2 actions and 4 tools.

## Left as they are

- The Intel macOS program ran only under Rosetta on GitHub Actions; no Intel Mac ran it.
## Later: newer actions (737eadf)

The workflows moved to `actions/checkout@v7`, `upload-artifact@v7` and `download-artifact@v8`,
which run on Node 24 (the v4 ones made GitHub warn). A workflow on a branch of its own, deleted
after, used them as release.yml does: two programs uploaded from Windows and Linux came down flat
and unchanged (2 of 2), and a push with checkout's credentials went in on attempt 1, by
github-actions[bot]. CI on 737eadf passed on the three systems with no Node warning.
- When writing plugins.json fails, SHA256SUMS.txt is already written. Its sums are those of the
  programs in the folder, so it is not wrong.
- A release of an older line (0.1.x after 0.2.x) stops at `catalog`: plugins.json would go back
  a version.
