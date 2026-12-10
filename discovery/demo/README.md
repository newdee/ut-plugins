# Demo: the plugin with a made-up registry

Use this to show or record the plugin without a Nacos server. The plugin runs as usual: it reads
a pretend Nacos on this machine (127.0.0.1), and its `grpcurl` setting names `fake_grpcurl`
(the pretend grpcurl of the tests) to probe the instances. Nothing leaves this machine.

- [`services.json`](services.json) is what the pretend Nacos answers: namespace `dev` with 6
  services and 11 instances, all names and addresses made up:
  - `order-service`: 2 gRPC instances; a probe finds one SERVING (with its methods,
    `shop.v1.Orders`) and one NOT_SERVING though Nacos calls it healthy.
  - `payment-service`: one unhealthy instance in Nacos; one probed at the gRPC port its metadata
    names (`gRPC_port`); one over TLS (`tls=true`).
  - `inventory-service`: 2 clusters (`bj`, `sh`); one instance has no health service.
  - `user-service`: 3 HTTP instances, one disabled (not probed: not gRPC).
  - `notify-service`: no instances. `report-job` (group `BATCH`): nothing answers at its port.
- [`configs.json`](configs.json) holds 4 made-up configs (YAML, properties, JSON in
  `DEFAULT_GROUP`; XML in `BATCH`) and the history of two: `order-service.yaml` was added, its
  port changed from 8080 to 9090, then its timeout from 3s to 5s; `feature-flags.json` turned
  `newCheckout` on.
- [`nacos.ps1`](nacos.ps1) is the pretend Nacos (3.x): it answers the plugin's reads (services,
  configs, a config's content, its history) from these two files, read again each time, so an
  edit (an instance going unhealthy, a config changed) shows at the plugin's next read (30 s, or
  `R`).
- `fake_grpcurl` answers by port: 50051 SERVING, 50052 NOT_SERVING, 50054 no health service,
  50055 TLS only, any other nothing listening. The addresses (10.0.x.x) are never connected to.

Warning: while the settings name the pretend registry and `fake_grpcurl`, the plugin shows none
of your registries, and probes of your own instances answer as the pretend one does. Remove the
settings to go back.

1. Build the pretend grpcurl: `cargo build --example fake_grpcurl -p unifyterm-discovery`.
   It is `target/debug/examples/fake_grpcurl` (`fake_grpcurl.exe` on Windows).
2. Start the pretend Nacos in a terminal of its own (PowerShell 7, `pwsh`, on any system); it
   ends after an hour, or on Ctrl-C:

   ```sh
   pwsh discovery/demo/nacos.ps1
   ```

3. Set the plugin's settings in UnifyTerm's settings:

   ```toml
   [plugins.discovery.settings]
   grpcurl = "/path/to/target/debug/examples/fake_grpcurl"
   registries = [
     { name = "dev", address = "http://127.0.0.1:8848", namespace = "dev" },
   ]
   ```

4. Restart the plugin (or UnifyTerm). The services show with their instances under them; the
   Trouble filter shows the unhealthy and disabled ones. `p` on a service probes its instances
   (a second); the details of `order-service` then list its methods.
5. The Configs view shows the 4 configs by group. The details of `feature-flags.json` show its
   JSON laid out (UnifyTerm 0.38); `v` on `order-service.yaml` shows its 3 changes in the History
   view, each one's details a diff (the newest: `-  timeout: 3s`, `+  timeout: 5s`).
6. To start again, remove the plugin's `probes.json` (in its data folder).
