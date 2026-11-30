# Demo: the plugin with made-up chats

Use this to show or record the plugin without a Feishu account. The plugin runs as usual, but
its `lark_cli` setting names `fake_lark` (the pretend lark-cli of the tests) in place of lark-cli.
Nothing goes to Feishu.

- [`world.json`](world.json) has 5 chats in Chinese: 2 groups (产品组, 发布小组), 2 people
  (王五, 赵六) and a bot (构建机器人). 3 chats have unread messages. All names are made up.
- Each time is written `today HH:MM`, so the chats are always of the day you show them. The
  times are 07:58 to 10:20: show the demo after 10:20, or make the times earlier.
- The calendar has 7 made-up events from yesterday to 3 days on (`today-1 16:00`,
  `today+2`…): meetings you accepted, one that waits for your answer, one maybe, one declined,
  and an all-day one.
- A reply you send is added to the folder's `world.json` as your own message (by `me_name`,
  "我"), with the time of the send. The real lark-cli is not run.

Warning: while the setting names `fake_lark`, the plugin shows no real chats. Remove the setting
to go back to Feishu.

1. Build the pretend lark-cli: `cargo build --example fake_lark -p unifyterm-feishu`.
   It is `target/debug/examples/fake_lark` (`fake_lark.exe` on Windows).
2. Copy `feishu/demo/world.json` to a new, empty folder, for example `~/feishu-demo/`.
   A reply changes that copy, not the file in the repository.
3. Set the plugin's settings in UnifyTerm's settings:

   ```toml
   [plugins.feishu.settings]
   lark_cli = ["/path/to/target/debug/examples/fake_lark", "--fake-dir", "/home/you/feishu-demo"]
   locale = "zh-CN"
   ```

4. Restart the plugin (or UnifyTerm). With UnifyTerm 0.14, open the chats with Ctrl-Alt-F;
   the calendar is the plugin's second view (Tab).
5. To start again, copy `world.json` over the folder's copy and delete its `calls.jsonl`.

The plugin keeps which chats you opened in its data folder. The demo chats have ids of
their own (`oc_demo_…`), so they do not change what the real chats show.
