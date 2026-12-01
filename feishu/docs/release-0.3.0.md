The Feishu plugin for [UnifyTerm](https://github.com/newdee/unifyterm), now with your Feishu calendar.

## New

- **The calendar (日程).** A second view shows the events of your primary Feishu calendar by day or week (UnifyTerm 0.11 or later; Tab or a number switches views): time, title, place, your answer (accepted, tentative, declined, or waiting for your answer), and under the event its organizer and description. All-day events stand above the hours. It only reads.
- **It opens at once.** lark-cli takes seconds to give a week (2.7 to 6.7 in our runs), so the plugin reads this week when the window starts and keeps the weeks it read. A kept week shows at once and is read again in the background after `poll_seconds`. A week Feishu is slow to give shows when it comes. `R` in the calendar reads it again.
- **A tool for agents:** `calendar_events {from?, days?}` lists your events from a day for 1 to 31 days, with your answer to each. It only reads.
- **The demo has events:** seven made-up meetings and an all-day event around today.

## Changed

- The setting `calendar = false` (in `[plugins.feishu.settings]`) leaves out the calendar view and its tool.

## Needs a new scope

The calendar reads with the scope `calendar:calendar.event:read`. Add it once:

```
lark-cli auth login --scope "calendar:calendar.event:read"
```

Without it, the calendar says this command, and the chats work as before.

## Warning

With `agents = "send"`, a message `send_reply` sends comes from your Feishu account. Anyone who writes to you can put instructions in a message, and anyone who invites you to an event can put them in its title or place; an agent that reads them (`read_chat`, `calendar_events`) may follow them. Allow it only for agents you trust with that.

## Fixed

- In what the agents' tools give, a name, title or place someone else wrote can no longer make a line (or, in `recent_chats`, a column) of its own: line breaks and tabs in it become spaces. Before, a chat name or an author's name with a line break could read as a line of its own in `recent_chats` or `read_chat`.

## Needs

- UnifyTerm 0.10.0 or later; 0.11.0 for the calendar, the agents' tools, the side column and the longer reply wait; 0.12.0 for `send_reply`; 0.13.0 for `ut plugin install`; 0.14.0 for the key Ctrl-Alt-F. UnifyTerm 0.10 leaves out the calendar and shows the chats.
- lark-cli 1.0 or later, signed in as a user. Scopes: `im:chat:read`, `im:message:readonly`, `search:message` to read chats; `im:message.send_as_user` to reply; `calendar:calendar.event:read` for the calendar.

## Install

With UnifyTerm 0.13.0 or later: `ut plugin install feishu`, or `ut plugin update feishu`.

By hand: download the program for your system and check it against `SHA256SUMS.txt`. On macOS and Linux, make it runnable (`chmod +x`). On macOS, a program downloaded by a browser is quarantined and is not notarized, so remove the mark first: `xattr -d com.apple.quarantine <the program>`. Then:

```
ut plugin check -- /path/to/unifyterm-feishu-0.3.0-<target>
ut plugin add feishu -- /path/to/unifyterm-feishu-0.3.0-<target>
```

Tested: the tests pass on Windows 11 x64 here and on Windows, macOS and Linux on GitHub Actions, with UnifyTerm 0.14's own reading of the protocol and a pretend lark-cli. Against the real Feishu: a week read before it is asked shows in under a millisecond, one not read before in 2.4 to 3.3 seconds (3 runs); `ut plugin check` (UnifyTerm 0.13) shows both views and the tool. Not yet tested with real events: the calendar used for the test had none, so the events' shape follows lark-cli's source and Feishu's API schema.

Acceptance record: [`feishu/docs/acceptance-0.3.0.md`](https://github.com/newdee/ut-plugins/blob/feishu-v0.3.0/feishu/docs/acceptance-0.3.0.md).
