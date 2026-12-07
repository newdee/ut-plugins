The service discovery plugin for [UnifyTerm](https://github.com/newdee/unifyterm) ("服务发现"), its first release: the services of your Nacos registries with their instances, and whether each gRPC instance really serves and what it serves, for you and for agents.

## New

- **Services**: a tree of your registries' services with their instances under them (one registry: its services at the top; more: each registry a row). Columns: name, group, Nacos's health (a service: healthy of all; an instance: healthy, unhealthy, disabled), gRPC health from the last probe, weight, cluster, metadata, when probed. Filters: All, Trouble, gRPC, No instances. A search finds a service by name, group, an instance's address or metadata.
- **Nacos 3.x and 2.x**: 3.x through its admin API (READ on the namespace is enough), 2.x through its console's catalog. The version is found by itself and remembered. Logins with a username and password; a token the server no longer takes is replaced by one new login. More than 100 services are read page by page (up to 5,000).
- **`p` Probe gRPC** on an instance, or on a service for all its instances (four at a time), through `grpcurl`: gRPC's health check (with the plugin's own copy of its proto, so servers without reflection are asked too), then the services and methods by reflection. The gRPC port and TLS come from the instance's metadata. Results are kept over restarts until the instance leaves the registry.
- **`R` Read again** reads every registry now; otherwise every 30 s (`refresh_seconds`).
- **Details**: a registry's state, version, when read and why a read failed; a service's protect threshold, metadata and methods; an instance's fields, where it was probed, its health and its methods.
- **Registries** (UnifyTerm 0.21): add a registry by name, address, namespace, username and password (kept by UnifyTerm as a secret); change its namespace, user or password (what was read, probed and logged in for it before is dropped, and it is read again); remove it. Registries without a password can also be named in the setting `registries`.
- **Agents**: `ut mcp` gives `discovery_services` (services, instances and their states) and `discovery_methods` (a gRPC service's methods and health from the last probe).
- With UnifyTerm 0.25: numbers above the table (services, instances, unhealthy, disabled, gRPC not probed).

## Safe by default

- Read only: nothing is written to a registry, and no gRPC method but health and reflection is called. An instance is probed only when you press `p`.
- No password or token is shown, kept in a file or given to agents. A run for agents only reads, refuses to probe or to change the registries, and writes no file (only a damaged kept file is set aside).
- What registries and servers say is put on one line without control characters and cut; what is kept of a registry and of an instance has bounds. An address or a service's name goes to `grpcurl` after `--`, so it is never read as an option.

## Needs

- UnifyTerm 0.15.0 or later; 0.21.0 for registries added in the window; 0.25.0 for the tree and the numbers.
- For probing: `grpcurl` on PATH or named in the setting `grpcurl`.

## Install

With UnifyTerm 0.15.0 or later: `ut plugin install discovery`.

By hand: download the program for your system and check it against `SHA256SUMS.txt`. On macOS and Linux, make it runnable (`chmod +x`); on macOS, remove the quarantine mark first: `xattr -d com.apple.quarantine <the program>`. Then:

```
ut plugin check -- /path/to/unifyterm-discovery-0.1.0-<target>
ut plugin add discovery -- /path/to/unifyterm-discovery-0.1.0-<target>
```
