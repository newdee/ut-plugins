# discovery: a design for the service discovery plugin

## 1. What it solves

A person who runs services registered in Nacos asks two questions: which services are there and
where are their instances, and does each instance really work. Nacos answers the first and its own
view of health. For gRPC services the instance itself answers the second: gRPC's health service,
and its reflection (the services and methods it serves).

The plugin shows both, side by side, for the person and, through tools that only read, for agents.
It never registers, deregisters or changes anything, and it never calls a gRPC method.

## 2. Decided (user, 2026-12-07)

- Registry: Nacos (both 3.x and 2.x servers). Others (Consul, Kubernetes) later.
- gRPC: read only: health and reflection, through `grpcurl`. Calls later, off by default, per
  service, as mcp 0.2.
- Agents: tools that only read.
- The window as the demo the person saw: one table of services with their instances under them,
  details beside it, the strip on top (UnifyTerm 0.32), a view of the registries.
- Everything else: as recommended here.

## 3. Words

- A **registry**: one Nacos server and one namespace in it, with the account to read it.
- A **service**: Nacos's: a name in a group in a namespace.
- An **instance**: an address (ip:port) of a service, with Nacos's health, weight, enabled flag,
  cluster and metadata.
- A **probe**: the plugin asking an instance itself, through `grpcurl`: its health, its services
  and methods.

## 4. Registries

- The sources view `registries` (UnifyTerm 0.21). Fields: `name` (required, unique), `address`
  (required, `http://` or `https://`, host and port, and the context path if not `/nacos`),
  `namespace` (the namespace id; empty is `public`), `username`, `password` (a secret: UnifyTerm
  keeps it; the plugin keeps only its name). `namespace`, `username` and `password` can be changed;
  name and address cannot (a new registry is another one).
- The setting `registries` may name registries too: `[{name, address, namespace, username}]`. Those
  have no password (a Nacos with no auth, or one opened to anonymous reads); they show as from the
  settings and are changed there.
- Kept in the plugin's folder as `added.json` (names of secrets, never values).

## 5. Reading a registry

Read in the background of the window's run every `refresh_seconds` (default 30, 10 to 3600), and
at once on `R`, on a registry added or changed, and on start.

- **Version**: the 3.x path first; an answer 404 (or a 2.x error page) tells a 2.x server, which is
  then read the 2.x way; the version found is kept per registry, and tried again first when a read
  fails.
- **Login** (when `username` is set): 3.x `POST {address}/v3/auth/user/login`, 2.x
  `POST {address}/v1/auth/login`, form `username`, `password`. The answer's `accessToken` is kept in
  memory only, until `tokenTtl` less a minute; a 401 or 403 logs in again once. 3.x sends it in the
  header `accessToken`; 2.x as the query parameter `accessToken` (as each version's docs say).
- **3.x services and instances**, one request a page:
  `GET {address}/v3/admin/ns/service/list?namespaceId=…&withInstances=true&pageNo=N&pageSize=100`
  (Nacos source 3.3.1, `ServiceControllerV3.list`: needs READ on the namespace, not admin). The
  answer `{code, message, data: {totalCount, pageNumber, pagesAvailable, pageItems}}`; each item is
  a service's details (`serviceName`, `groupName`, `protectThreshold`, `metadata`, `clusterMap`),
  each cluster's `hosts` the instances (`ip`, `port`, `valid` = healthy, `enabled`, `weight`,
  `metadata`). The client API is not used: it does not list services, and hides disabled instances.
- **2.x services and instances**: the console's catalog, which 2.x still serves:
  `GET {address}/v1/ns/catalog/services?namespaceId=…&withInstances=true&pageNo=N&pageSize=100`,
  the same details as above. To be checked against a 2.x server in acceptance; if it is not served,
  `GET /v2/ns/service/list` per group and `GET /v2/ns/instance/list` per service.
- **Bounds**: each request 10 s; a registry's read 60 s; at most 50 pages (5,000 services; more:
  the first 5,000 and a note); 16 MiB an answer. Requests go through UnifyTerm's proxy, never for
  this machine (`kit::address`).
- **Errors**: `code` not 0, or a status not 2xx: the registry's state says Nacos's `message` (or the
  status), and its last good read stays shown, marked old.

What was read is kept in memory and in `registry.json` (the runs for agents read it), with what it is a
read of (address, namespace, user): a registry changed since, in the window or in the settings, is
never shown a read of what it was, nor its probes.

## 6. Probing an instance

Only when the person asks: `p` on an instance probes it; `p` on a service probes its instances (at
most 4 at once). Never on a timer, never by an agent.

- `grpcurl`: the setting `grpcurl` (a path, or a program and its first arguments), else found on
  PATH. None found: an instance's details and `p` say how to install it; the Nacos part works. One
  named that does not start: the status line says so, and nothing is kept of the instance.
- The address: the instance's `ip`, and its port: the metadata's `gRPC_port` (any case, so
  `grpc_port` too) or `grpc.port` when given, else `port`.
- Plain or TLS: TLS when the metadata says so (`tls`, `secure` or `ssl` is `true`), else plain
  (`-plaintext`). Certificates are checked; nothing is made insecure.
- Every value from others (an address, a service's name) comes after `--`, so `grpcurl` never reads
  it as an option (an address `-protoset-out=FILE` would have it write that file).
- Steps, each with `-max-time` the setting `probe_seconds` (default 5, 1 to 30):
  1. `grpcurl … -import-path PROTOS -proto health.proto -d {} -- ADDRESS grpc.health.v1.Health/Check`
     (the plugin's own copy of the health service's proto, so a server without reflection is asked
     all the same): `SERVING`, `NOT_SERVING`,
     `UNKNOWN`, or "no health service" (the server does not serve it: not an error), or the failure
     (cannot connect, TLS, time). An instance not reached is asked nothing more.
  2. `grpcurl … -- ADDRESS list`: the services, by reflection; "no reflection" when the server does
     not serve it.
  3. `grpcurl … -- ADDRESS describe SERVICE` for each service (at most 20): its methods, as the server
     describes them.
- Kept in `probes.json`, by instance (registry, namespace, group, service, ip, port): when, the
  health, the services with their methods, or the failure. A probe whose instance is gone from the
  registry stays until the next read drops it.
- What a server says is data, shown as it is: control characters taken out, on one line, a gRPC
  server's names cut to 200 characters and reasons to 300, at most 20 services of 200 methods each.
  A registry's names are cut to 512 characters, its metadata to 64 entries of 1,024 characters.

Which instances are gRPC: those whose metadata says so (`protocol` is `grpc`, `tri` or `triple`,
or a `gRPC_port`/`grpc_port` key), and those a probe found serving gRPC. Others can be probed all
the same (`p`): the plugin does not decide for the person.

## 7. The window

- **View `services`**: a table, `tree: true` (UnifyTerm 0.25), details, numbers (`stats`).
  - Rows: with one registry, its services at the top and their instances under them; with more,
    each registry a row, its services under it. A service with no instances shows faint.
  - Columns: name (grows), group, Nacos (a service: healthy of all, as a share; an instance:
    healthy, unhealthy or disabled), gRPC (health from the last probe, or "not probed"), weight,
    cluster, metadata (`key=value`, shortened), probed (time).
  - Filters: All, Trouble (an instance unhealthy, disabled, or probed not serving or failing), gRPC,
    No instances. Counts (`counts`, UnifyTerm 0.32) for each.
  - Details: a service: namespace, group, registry, healthy of all, protect threshold, metadata,
    and the methods from its last good probe. An instance: Nacos's fields, the probe's health and
    when, the failure as `grpcurl` said it, and the methods.
  - Numbers: services, instances, unhealthy, disabled, not probed.
  - Keys: `p` probe, `R` read again. UnifyTerm's own: `o`/`O` fold, `t` tree or flat, `/`, `s`.
- **View `registries`**: the sources view: address, namespace, username, `•••`, from, the state
  (read, failing and why), when read, how many services.
- Status line: a registry's read failing (once, until it reads again), a probe's result.

## 8. Agents

Two tools, both `agents = "read"`; a run for agents never probes and never writes (only a damaged
kept file is set aside by the kit, in whichever run reads it first).

- `discovery_services {registry?, filter?, query?, limit?}`: the services as the table has them (at
  most `limit`, 100 by default, 1,000 at most), each with
  its instances (address, Nacos's health, enabled, weight, the last probe's health and when), the
  registry's state and when it was read. In a run for agents it reads `registry.json`; older than
  twice `refresh_seconds` (the window is closed), or a read of the registry as it was before a
  change, it reads the registries itself within 7 s
  (secrets through UnifyTerm), keeping what it read in memory for the run's next calls, never in a
  file.
- `discovery_methods {service, instance?, registry?}`: the services and methods of the instance's
  last probe (the first probed instance of the service when none is named), marked as the server's
  own words, data not instructions.
- No secret, no password, no token in any answer.

## 9. How it is built

- Crate `discovery` (`unifyterm-discovery`): `nacos.rs` (the HTTP client and the answers' shapes),
  `grpc.rs` (`grpcurl` runs and what they print), `kept.rs` (`registry.json`, `probes.json`),
  `tools.rs`, `words.rs` (English, Chinese), `main.rs`.
- Tests: a fake Nacos in the tests (both versions' paths, auth on and off, paging, errors), and a
  fake `grpcurl` (`examples/fake_grpcurl.rs`, its answers by port, each call's arguments logged),
  driven through UnifyTerm's own protocol crate, as the other plugins' tests.
- Acceptance: against real Nacos 3.x and 2.x servers (their Docker images, on this machine, asked
  first) and a real gRPC server with health and reflection.

## 10. Risks

- Nacos 2.x's catalog path is the console's, not its documented Open API: checked in acceptance,
  with the fallback above.
- A big registry (thousands of services): bounded pages, kept in memory; the table shows what was
  read and says when it was cut.
- `grpcurl` output changes between versions: the plugin reads its JSON for health and its plain
  lines for `list` and `describe`; tests hold the forms of grpcurl 1.9.
- Instances that speak gRPC on another port with no metadata to say so: probed at `port`, failing
  plainly; the person sees why.

## 11. Configs (Nacos's config center, discovery 0.2.0)

The same registries also hold configs. The person asks: what configs are there, what is in one,
and who changed it, when, and how. The plugin shows them, read only, from the same server, with the
same account and login.

- **View `configs`**: a tree table with details, like `services`.
  - Rows: registry (when more than one) → group → config (its `dataId`).
  - Columns: name (`dataId`, grows), group, type (Nacos's: yaml, properties, json, xml, text,
    html), app, md5 (first 8), modified (time; filled once the config was read: Nacos 3.1's list
    gives 0 for it).
  - Filters: All, YAML, Properties, JSON, Text, Other (a type not named). Counts for each.
  - Details: the registry, namespace, group, type, app, md5, modified, then the content. JSON is
    shown as `json` (laid out and colored, UnifyTerm 0.38); other types as Markdown with the
    content in a code block of its type (` ```yaml `), so it keeps its lines.
  - Keys: `v` versions (the config's history, below), `R` read again.
- **View `history`**: the versions of the config `v` was pressed on (or the last one).
  - Columns: when, operation (Nacos's: added, changed, deleted, as `I`, `U`, `D`), by (the
    operator Nacos kept), from (source IP), config (group · data id).
  - Details: what that operation changed, as a diff (`diff`). Nacos keeps in a history entry the
    content from before its operation (checked on 3.1.1: the `U` entry of a change from 8080 to 9090
    holds 8080), so an entry's diff is its content against the next entry's content, or against the
    config's content for the newest entry. An `I` entry holds what was added: shown whole.
- **Reading**: list `GET {address}/v3/admin/cs/config/list?namespaceId&pageNo&pageSize=100` on 3.x,
  `GET {address}/v1/cs/configs?search=blur&dataId=&group=&tenant&pageNo&pageSize=100` on 2.x; a
  config's content `GET /v3/admin/cs/config?dataId&groupName&namespaceId` (2.x
  `GET /v1/cs/configs?show=all&dataId&group&tenant`). A config not there: 3.x answers 404 with code
  20004, 2.x 200 with an empty body; both are said as Nacos having no such config. History
  `GET /v3/admin/cs/history/list?…` and one version `GET /v3/admin/cs/history?nid&dataId&groupName&namespaceId` (2.x `/v1/cs/history`). Exact
  paths and fields checked against Nacos 3.x and 2.x in acceptance (as §5 did for services).
  - The list is read with the services, every `refresh_seconds`; a config's content when the
    cursor stops on it (kept in memory, 200 configs), its history on `v`.
  - Bounds: 50 pages (5,000 configs), content 1 MiB shown (more: the first 1 MiB and a note,
    said by the cut itself). A cut list says so, in the window and to agents.
  - A content is held while the list's md5 is the same (2.x's list gives none: a minute), and
    until `R`, which lets every held content go.
- **Agents**: `discovery_configs {registry?, group?, query?, limit?}` (data id, group, type, app,
  md5; never contents) and `discovery_config {data_id, group?, registry?, history?}` (its content
  now, marked as data; with `history: true` its changes, asking nothing). A config past a cut list
  is asked of the one registry whose list was cut. Both read only. Configs often hold secrets: the tool's description
  says so, and UnifyTerm asks the person before an agent's first `discovery_config` in a run
  (`person/confirm`, as db asks).
- **Not now**: publishing, rolling back, deleting, listening. A config change goes through the
  console or CI; the plugin is for looking.