# ut-plugins: UnifyTerm plugins

This repository holds plugins written for [UnifyTerm](https://github.com/newdee/unifyterm). It is
mainly UnifyTerm's own plugin collection. The name follows UnifyTerm's command, `ut`
(`ut plugin add …`).

Each plugin is a program of its own that speaks UnifyTerm's plugin protocol (JSON-RPC 2.0 on
standard input and output). Each plugin has a folder of its own and is released under its own
tags (`feishu-v0.1.0`).

| Plugin | What it shows |
|---|---|
| [feishu](feishu/) | Feishu (Lark) chats, through lark-cli |

The protocol is in UnifyTerm: [`docs/plan-plugins.md`](https://github.com/newdee/unifyterm/blob/main/docs/plan-plugins.md),
and its crate `crates/plugin` for the exact fields.

## License

MIT. See [LICENSE](LICENSE).
