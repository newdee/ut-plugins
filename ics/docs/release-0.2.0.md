The ICS calendar plugin for [UnifyTerm](https://github.com/newdee/unifyterm): the calendars get a view of their own.

## New

- **A Calendars view (UnifyTerm 0.21 or later).** It lists every calendar: its name, its color, where it comes from (the settings, or added here), how its last read went (with the reason when it failed), when it was last read, and how many events it has. In it, UnifyTerm's own keys work: `a` adds a calendar, `e` changes the color of one added here, and `x` removes one. A calendar from the settings is shown but not changed there, and its link is not shown.
- **A calendar added in the Calendars view is read first.** A link that cannot be read, or reads no ICS calendar, is refused at once, and UnifyTerm deletes the link it kept. Before, a wrong link was found only at the next read.

## Changed

- With UnifyTerm 0.21 or later, the `x` remove action of the calendar view is gone: removing is done in the Calendars view. UnifyTerm then deletes the calendar's sealed link. The `a` add action of the calendar view stays.
- A refusal says why in the plugin's own words, in Chinese or English. UnifyTerm 0.21 shows it on the form as written. A calendar that reads no ICS file is said so in the plugin's words in the status line too, and so is one whose link UnifyTerm does not have, with what to do: remove it and add it again.

## Not changed

With UnifyTerm 0.20 or older, the plugin is as in 0.1.2: `a` adds, `x` removes, and there is no Calendars view. Calendars added in 0.1.x keep their sealed links under the same names: nothing has to be done. A calendar's name is not changed in place, because it names its kept copy: remove it and add it again. Reading the calendars, the agenda, the answers to invitations and the agents' tool are as before.

## Going back to 0.1.x

A calendar added in the Calendars view keeps its link under a name UnifyTerm made. ics 0.1.x looks for it under `url:<name>` only, so it cannot read that calendar: remove it there and add it again with `a`. Calendars from the settings, and those added with `a`, are read as before.

## Needs

- UnifyTerm 0.11.0 or later; 0.13.0 for `ut plugin install`; 0.14.0 for the key Ctrl-Alt-C; 0.20.0 for the filters changed at once; 0.21.0 for the Calendars view.

## Install

With UnifyTerm 0.13.0 or later: `ut plugin update ics`, or `ut plugin install ics`.

By hand: download the program for your system and check it against `SHA256SUMS.txt`. On macOS and Linux, make it runnable (`chmod +x`); on macOS, remove the quarantine mark first: `xattr -d com.apple.quarantine <the program>`. Then:

```
ut plugin check -- /path/to/unifyterm-ics-0.2.0-<target>
ut plugin add ics -- /path/to/unifyterm-ics-0.2.0-<target>
```

Tested: the tests pass on Windows 11 x64 here and on Windows, macOS and Linux on GitHub Actions, with UnifyTerm 0.21's own client and its own sealed secrets, and calendars served by the tests' own web server; as UnifyTerm 0.21 starts it, and as 0.14 does.

Acceptance record: [`docs/acceptance-sources-0.21.md`](https://github.com/newdee/ut-plugins/blob/ics-v0.2.0/docs/acceptance-sources-0.21.md).
