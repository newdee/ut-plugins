The service discovery plugin for [UnifyTerm](https://github.com/newdee/unifyterm) ("服务发现"), 0.2.0: the configs of your Nacos registries (Nacos's config center), read only, beside the services.

## Added: configs

- **View Configs**: each registry's configs as a tree, group then data id, with type, app, md5 and when modified. Filters: All, YAML, Properties, JSON, Text, Other, each with its count; a search by data id, group or app. Read with the services, every `refresh_seconds`, from the same server with the same account. At most 5,000 configs a registry, and the registry row says when some are left out.
- **Details of a config**: who changed it and when, then its content: JSON laid out and colored (UnifyTerm 0.38), other types in a block of their type so their lines stay. Read when the cursor stops on it, held in memory only (never in a file) while the list's md5 is the same. At most 1 MiB, said when cut. A config deleted since the list was read says Nacos has no such config.
- **`v` Versions**: a config's history (the last 100 changes Nacos keeps) in the new History view: when, added / changed / deleted, by whom, from where. The details of a change show what it changed as a diff; an add shows the content added.
- **Agents**: `discovery_configs` lists configs (never their contents); `discovery_config` gives one config's content, or with `history: true` its changes. Configs often hold passwords and keys, so UnifyTerm asks you before the first content an agent gets in a run; no, or no way to ask you, refuses it.
- Works with Nacos 3.x (admin API) and 2.x (console API), as the services do; checked against Nacos 3.1.1 and 2.5.1.

## Not changed

Services, instances and gRPC probes work as in 0.1.1. Nothing is ever published, rolled back or deleted.

## Needs

- UnifyTerm 0.15.0 or later; 0.21.0 for registries added in the window; 0.25.0 for the tree and the numbers; 0.38.0 for JSON configs laid out; 0.40.0 for the wider details of configs.
- For configs: an account that may read the namespace's configs. Without it the services stay, and the Configs view says why.
- For probing: `grpcurl` on PATH or named in the setting `grpcurl`.

## Install

With UnifyTerm 0.15.0 or later: `ut plugin install discovery`.

By hand: download the program for your system and check it against `SHA256SUMS.txt`. On macOS and Linux, make it runnable (`chmod +x`); on macOS, remove the quarantine mark first: `xattr -d com.apple.quarantine <the program>`. Then:

```
ut plugin check -- /path/to/unifyterm-discovery-0.2.0-<target>
ut plugin add discovery -- /path/to/unifyterm-discovery-0.2.0-<target>
```

Acceptance record: [`docs/acceptance-batch-1210.md`](https://github.com/newdee/ut-plugins/blob/discovery-v0.2.0/docs/acceptance-batch-1210.md).
