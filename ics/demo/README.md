# Demo: the plugin with made-up calendars

Use this to show or record the plugin without your own calendar links. The plugin runs as usual
and reads two made-up calendars from a small server on this machine (127.0.0.1). Nothing is
asked of Google, Outlook or iCloud.

- [`work.ics`](work.ics) ("Work"): a daily stand-up at 09:30 on weekdays (one Friday left out),
  a design review you have not answered yet (with people invited, a meeting link and an agenda),
  a 1:1, sprint planning (tentative), a retro (declined) and a two-day offsite (all day).
- [`home.ics`](home.ics) ("Home"): gym on Tuesdays and Thursdays, a dentist, a dinner, a holiday.
- The times have no time zone: each shows at the same hour in any zone (09:30 is 09:30 for you).
- The events are in the week of 2026-12-07 to 12-15 (the repeats go on). On a later day, move
  the dates in the two files (`2026120…`, `2026121…`) to the week of the demo.
- [`serve.ps1`](serve.ps1) serves this folder's `.ics` files at `http://127.0.0.1:8765/NAME.ics`,
  to this machine only. It reads each file again on every request, so an edit shows after `R`.
- Every name, place and address in them is made up; `you@example.com` is "you".

Warning: while the settings name the made-up calendars, the agenda shows none of yours. Remove
them (or add yours back) to go back. Links added with `a` stay in UnifyTerm's secrets: remove a
demo one with `x` after the demo.

1. Start the server in a terminal of its own (PowerShell 7, `pwsh`, on any system); it ends after
   an hour, or on Ctrl-C:

   ```sh
   pwsh ics/demo/serve.ps1
   ```

2. Set the plugin's settings in UnifyTerm's settings:

   ```toml
   [plugins.ics.settings]
   email = "you@example.com"
   calendars = [
     { name = "Work", url = "http://127.0.0.1:8765/work.ics", color = "blue" },
     { name = "Home", url = "http://127.0.0.1:8765/home.ics", color = "green" },
   ]
   ```

3. Restart the plugin (or UnifyTerm) and open its agenda on 2026-12-09 (or the day you moved the
   dates to): stand-up, the design review "waiting for your answer", the dentist. The filters
   show one calendar at a time; an event's details list who is invited and their answers.
