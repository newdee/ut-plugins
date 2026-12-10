# unifyterm-discovery

Service discovery in [UnifyTerm](https://github.com/newdee/unifyterm) ("服务发现" in Chinese): the
services of your Nacos registries, each with its instances under it, as Nacos sees them (healthy,
weight, enabled, cluster, metadata); and for gRPC instances, whether each really serves and what it
serves, asked of the instance itself (gRPC's health service and reflection, through `grpcurl`).
And the configs of the same registries (Nacos's config center): each config's content, and who
changed it, when, and how, each change as a diff. Agents read the same through four tools.

The plugin reads and tells. It never changes a registry (no register, no deregister, no weight, no
config published, rolled back or deleted), and it calls no gRPC method but the health check and reflection. It probes an instance only when
you press `p`.

## Needs

- UnifyTerm 0.15.0 or later (tables); 0.21.0 for registries added in the window; 0.25.0 for the
  tree and the numbers above the table; 0.38.0 for a JSON config laid out and colored; 0.40.0 for
  the wider details of configs. `ut plugin install` needs 0.13.0.
- A Nacos 3.x or 2.x server. 3.x is read through its admin API (`/v3/admin/ns/service/list`, which
  needs only READ on the namespace); 2.x through its console's catalog
  (`/v1/ns/catalog/services`). The version is found by itself. For configs, the account needs READ
  on the namespace's configs too; without it the services stay and the configs view says why.
- For probing gRPC: [`grpcurl`](https://github.com/fullstorydev/grpcurl) on PATH, or named in the
  setting `grpcurl`. Without it, everything but probing works.

## Install

With UnifyTerm 0.15.0 or later: `ut plugin install discovery`.

By hand: download the program for your system from the
[releases](https://github.com/newdee/ut-plugins/releases) and check it against `SHA256SUMS.txt`,
or build it (`cargo build --release -p unifyterm-discovery`); on macOS and Linux `chmod +x` it, and
on macOS remove the quarantine mark (`xattr -d com.apple.quarantine unifyterm-discovery-*`). Then:

```
ut plugin check -- /path/to/unifyterm-discovery
ut plugin add discovery -- /path/to/unifyterm-discovery
```

The settings, all optional:

```toml
[plugins.discovery.settings]
refresh_seconds = 30   # how often the registries are read (10 to 3600, default 30)
probe_seconds = 5      # each grpcurl step's time (1 to 30, default 5)
grpcurl = "/usr/local/bin/grpcurl"   # else found on PATH; or ["program", "first", "arguments"]
locale = "zh-CN"       # over UnifyTerm's language
# Registries named here (no password: for a Nacos with no login, or one open to anonymous reads).
# Registries with a password are added in the window (Registries view): UnifyTerm keeps the password.
registries = [
  { name = "dev", address = "http://192.0.2.10:8848", namespace = "dev" },
]
```

To show the plugin without a Nacos server (a pretend registry on this machine, a pretend
grpcurl), see [demo/](demo/).

## What it does

| In UnifyTerm | What the plugin does |
|---|---|
| Services | A tree: with one registry, its services at the top and their instances under them; with more, each registry a row with its services under it. Columns: name, group, Nacos (a service: healthy of all; an instance: healthy, unhealthy, disabled), gRPC (the last probe's health, or "not probed" for an instance that looks like gRPC), weight, cluster, metadata, when probed. Filters: All, Trouble (an instance unhealthy, disabled, or found by its last probe not serving or not reachable), gRPC, No instances. A search finds a service by name, group, an instance's address or metadata. |
| Details | A registry: its state, address, namespace, user, Nacos version, when read, and why its last read failed (the services shown are then from the last good read). A service: namespace, group, healthy of all, protect threshold, metadata, and the methods its probe found. An instance: Nacos's fields, where it is probed (and whether over TLS), the probe's health and when, and its services and methods. |
| Numbers (UnifyTerm 0.25) | Services, instances, unhealthy, disabled, gRPC not probed. |
| `p` Probe gRPC | On an instance: probes it. On a service: probes its instances, four at a time. In the background: the row says "probing", then what came of it. |
| `R` Read again | Reads every registry now, and a config's content again when it is next shown. |
| Configs | A tree: group, then each config (its data id). Columns: name, group, type, app, md5 (first 8), modified (once the config was read: Nacos 3.1's list gives none). Filters: All, YAML, Properties, JSON, Text, Other, each with its count. A search finds a config by data id, group or app. At most 5,000 configs a registry; the registry row says when some are left out. |
| Details of a config | Registry, namespace, group, type, app, md5, modified, by, description, then the content: JSON laid out (UnifyTerm 0.38), other types in a block of their type, so the lines stay. Read from Nacos when the cursor stops on it, and held while the list's md5 is the same (200 configs in memory, never in a file). At most 1 MiB, said when cut. A config deleted since the list was read says so. |
| `v` Versions | On a config: its history (the last 100 changes Nacos keeps), in the History view: when, added / changed / deleted, by, from (source IP). Details of a change: what it changed, as a diff; an add, the content added. |
| Registries (UnifyTerm 0.21) | Add a registry: a name, its address (`http://host:8848`; `/nacos` is added when no path is given), a namespace (its ID; empty is `public`), a username and a password (UnifyTerm keeps it as a secret). Change its namespace, user or password (what was read, probed and logged in for it before is dropped, and it is read again); remove it. Each shows whether its last read went well, when, and how many services. |
| Agents | `ut mcp` gives agents `discovery_services` (the services with their instances and states), `discovery_methods` (a gRPC service's methods and health from the last probe), `discovery_configs` (data id, group, type, app, md5; never contents) and `discovery_config` (one config's content, or with `history` its changes). All only read. Before the first content in a run, UnifyTerm asks you: configs often hold passwords and keys. |

## A probe

For each instance, at its gRPC port (the metadata's `gRPC_port` or `grpc.port`, else its port),
plain or over TLS (when the metadata says `tls`, `secure` or `ssl` is `true`; certificates are
checked):

1. `grpcurl -plaintext -max-time 5 -import-path … -proto health.proto -d {} -- ADDRESS grpc.health.v1.Health/Check`:
   `SERVING`, `NOT_SERVING`, `UNKNOWN`, "no health service", or why it could not be asked. The
   plugin gives `grpcurl` its own copy of the health service's proto, so a server without
   reflection is asked all the same.
2. `grpcurl … -- ADDRESS list`: its services, by reflection, or "no reflection".
3. `grpcurl … -- ADDRESS describe SERVICE` for each (at most 20): its methods.

An instance that cannot be reached is asked nothing more. What was found is kept in the plugin's
folder (`probes.json`), over restarts, until the instance leaves the registry or the registry is
changed (another address, namespace or user).

Which instances look like gRPC: those whose metadata says `protocol` is `grpc`, `tri` or `triple`,
or names a gRPC port, and those a probe found answering. Any instance can be probed.

## Safe by default

- Nothing is written to a registry; no gRPC method but health and reflection is called.
- A config's content is read when you look at it, held in memory only, and given to an agent only
  after you said yes to it once in that run (no: refused; when you cannot be asked: refused).
- An address and a service's name go to `grpcurl` after `--`: whatever a registry or a server says,
  `grpcurl` never reads it as an option.
- Passwords are UnifyTerm's secrets; the plugin keeps their names only, and a login's token in
  memory only. No password or token is shown, kept in a file, or given to agents.
- A run for agents only reads: it refuses to probe or to change the registries, whatever it is
  asked, and writes no file (only a damaged kept file is set aside, by whichever run reads it
  first). When the window's run has read a registry, as it is now, within two rounds, it answers
  from that; else it reads it itself, within 7 s.
- Names, metadata, method names and reasons come from others: each is put on one line without
  control characters and cut (a registry's names 512 characters, its metadata 64 entries of 1,024
  characters, a gRPC server's names 200, reasons 300); at most 20 services of 200 methods are kept
  of an instance, and 5,000 services of a registry.
- Each request to a registry has 10 s and a registry's read 60 s; an answer at most 16 MiB.
  Requests go through UnifyTerm's proxy, but never for this machine.

## Not in this version

- Consul, etcd, Kubernetes and other registries.
- Calling a gRPC method, registering or deregistering an instance, changing a weight.
- Publishing, rolling back, deleting or listening to configs.
