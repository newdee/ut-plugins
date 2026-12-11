The message queues plugin for [UnifyTerm](https://github.com/newdee/unifyterm) ("消息队列"), 0.2.0: its last release. It is split into one plugin a product: **kafka**, **rabbitmq** and **rocketmq**. Install the ones you use instead.

## What changed

- The status line ends with "Split: install the kafka, rabbitmq or rocketmq plugin instead (this one gets no more releases)" (in Chinese: "已拆分：请改装 kafka、rabbitmq 或 rocketmq 插件（本插件不再更新）").
- Nothing else: the window, the keys, the settings and the agents' tools are those of 0.1.2. Your connections keep working here until you move them.
- Wording: a connection whose engine is not one of the three says "No engine {name}: kafka, rabbitmq or rocketmq"; an address that does not fit says the form its engine takes; the address and user hints name each engine's own.

## Moving to the new plugins

1. Install the plugin of each product you use: `ut plugin install kafka` (or `rabbitmq`, `rocketmq`).
2. Connections in the settings: copy each `[[plugins.queues.settings.connections]]` to `[[plugins.<product>.settings.connections]]` of its engine. The `engine` line may stay or go.
3. Connections added in this window: add them again in the new plugin's window, with their passwords (they were UnifyTerm secrets of this plugin).
4. Remove this plugin when nothing is left in it: `ut plugin remove queues`. This also takes `[plugins.queues.settings]` out of the settings: copy what you need first.

Each new plugin carries only its own product's client, so it is smaller and builds without the other two's libraries.

## Needs

- UnifyTerm 0.30.0 or later, as before.

## Install

Installed copies update to it as usual. By hand: download the program for your system and check it against `SHA256SUMS.txt`. On macOS and Linux, make it runnable (`chmod +x`); on macOS, remove the quarantine mark first: `xattr -d com.apple.quarantine <the program>`. Then:

```
ut plugin check -- /path/to/unifyterm-queues-0.2.0-<target>
ut plugin add queues -- /path/to/unifyterm-queues-0.2.0-<target>
```

Acceptance record: [`docs/acceptance-batch-1211.md`](https://github.com/newdee/ut-plugins/blob/queues-v0.2.0/docs/acceptance-batch-1211.md).
