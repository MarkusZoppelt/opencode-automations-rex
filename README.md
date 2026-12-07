# automations-rex

Your OpenCode automations, at home in [Rex](https://www.superlogical.com/rex): a dashboard pane
that draws, a group of actions in Rex's command palette, native notifications, and short
summaries written on demand by a cheap model.

![The overview: two automations need you, each with the reason and a button](docs/wide.png)

![Every automation by project, and one in full with its summary, its week and its code](docs/automations.png)

<p>
  <img src="docs/narrow.png" width="38%" alt="On a phone: big buttons, and the pages on a bar at the bottom">
  <img src="docs/light.png" width="60%" alt="The light theme, with a failing automation open">
</p>

The screenshots use `--demo`: made-up automations, nothing from a real setup.

## What needs you

The overview answers one question. Each thing that needs you is listed with the reason and what to
do about it; when there's nothing, it says so.

- **An agent is waiting** for a permission or an answer: *Answer in OpenCode* opens its session.
- **A run failed**, or the agent it prompted did. OpenCode calls a prompt "fired" once it's sent, so
  the dashboard also looks at the session it went to.
- **A run was missed**: skipped, disabled, or more than ten minutes overdue.

*Fix in OpenCode* starts a session in the automation's folder with the problem, what the automation
runs and its last output, and opens it in a new tab. The agent starts right away, with your usual
permissions, and is told to ask before it pushes, sends or deletes anything or changes the
automation. While it works, the problem says so. *Dismiss* hides a problem until the automation runs
again. What you paused yourself isn't a problem, so it isn't listed.

## What Rex shows that a terminal can't

- **Drawings in the pane.** Rex speaks the Kitty graphics protocol, so the parts worth seeing are
  pixels, not block characters: whether anything needs you, in Inter, a timeline of every
  automation's runs over the next day or week (with the last run, and what failed), and each
  automation's name and state. The rest stays terminal text you can select and scroll. The pane
  sets its own colours, light or dark as macOS is, so the text and the drawings match.
- **The command palette.** `rex/automations.lua` adds an **Automations** group, built from Rex's
  own pickers and text fields, so it works from any Rex app, the iPhone one included:
  - *Manage…* picks an automation, then what to do with it: fix, show, explain, pause or resume,
    open its session in a new tab, or delete it after you confirm.
  - *New Automation…* asks for a name, when (presets, or a cron line, `every 2 hours`,
    `in 20 minutes`, `2027-01-02T10:00`), which folder, which session (or a new one), and the
    prompt, then shows what it will create.
  - *Explain Automation…* and *Brief Me* show the model's summary right in the palette.
  - *Pause or Resume…* ticks the automations that should run, all at once.
  - *Glance* floats the dashboard over the window; Esc closes it.
- **Notifications.** When an automation runs or fails while the dashboard is open, Rex shows a
  desktop notification (turn on *Settings › Notifications › Terminal notifications* in Rex).
- **Status on the tab.** The pane reports through the program status protocol (OSC 7501): the
  next run on the tab, failing automations as errors, waiting agents as blocked, and runs you haven't looked at as done
  until you select them.
- **Coming back.** It reports how to start it again (OSC 7577), and the Lua module trusts exactly
  this binary, so Rex brings the dashboard back after a restart.

It adapts to the pane: the list and the details side by side from 100 columns. Below 64 columns, as
in Rex on an iPhone, it's laid out for a thumb: one column, big buttons, the pages on a bar at the
bottom. Nothing there needs the keyboard; Rex's *Settings › Keyboard › Open Keyboard Manually* keeps
a tap from opening it.

All data comes from the running OpenCode service through `opencode api`, so the service's own
login is used and nothing here stores a password. Summaries go through OpenCode's stateless
`generate/text` endpoint, so no session is created. They, the fixes
you started and what you dismissed are kept in
`~/Library/Caches/automations-rex/summaries.json` (mode 600); a summary written before the
automation last changed is marked as such. The palette talks to the running pane over a Unix
socket (mode 0600) in `$XDG_RUNTIME_DIR` or `$TMPDIR`.

## Use

```sh
nix develop -c cargo build --release
./target/release/automations-rex --opencode "$(command -v opencode2)"
```

`--model provider/model#variant` picks the model for summaries; the default is
`claude-agent/haiku#low`. `--dark` or `--light` fix the theme, `--no-pixels` keeps to text,
`--no-notify` stays quiet. `--demo` shows made-up automations and never talks to OpenCode.

Keys: `tab` or `1`/`2`/`3` switch pages. On the overview, `↑↓` select a problem, `f` fix or answer,
`enter` details, `d` dismiss, `b` brief me. On the schedule, `w` day or week. In the list, `↑↓`/`jk`
select, `enter` open (in a narrow pane), `F` fix or answer, `p` pause
or resume, `s` explain, `o` open its session, `c` copy its ID, `x` delete, `f` filter, `/` search,
`J`/`K` scroll the details. Everywhere, `r` refresh, `q` quit. Everything is
clickable too. It refreshes every ten seconds on its own.

In `~/.config/rex/init.lua`:

```lua
package.path = "/path/to/automations-rex/rex/?.lua;" .. package.path
require("automations").setup{
  bin      = "/path/to/automations-rex/target/release/automations-rex",
  opencode = "~/.nix-profile/bin/opencode2",   -- if Rex's PATH doesn't have it
  model    = "claude-agent/haiku#low",         -- optional
  theme    = "auto",                           -- optional: "auto", "dark" or "light"
  key      = "cmd+shift+a",                    -- optional, opens the dashboard
}
```

Then `rex config reload`. The actions also run from a shell: `rex do automations_open`,
`rex do automations_manage id=aut_…`, `rex do automations_new`, `rex do automations_brief`.

The binary does the palette's work and can be scripted the same way: `automations-rex summary`,
`explain ID`, `fix ID`, `brief`, `sessions`, `schedule TEXT`, `pause|resume|toggle ID`, `delete ID`, and
`create`, which reads `{name, directory, schedule, prompt, session?}` as JSON on standard input.
The running pane takes `automations-rex send select ID`, `send explain ID`, `send brief`,
`send page list`, `send filter paused`, `send refresh`.

## Checking a screen

`--snap` draws one frame from live data and prints it as text, `--ansi` adds colour, and
`--png FILE` draws it the way Rex shows it, drawings included, in a window:

```sh
automations-rex --demo --snap --png docs/wide.png --size 120x30
automations-rex --demo --snap --png docs/automations.png --size 150x46 --select aut_demo02releasewatch
automations-rex --demo --snap --png docs/narrow.png --size 48x44
automations-rex --demo --snap --png docs/light.png --light --size 110x36 --select aut_demo03linkcheck --page list
```

`--cell WxH` sets the cell size in pixels (14x28 by default). The grid is drawn with the system's
monospace font.

Inter, in `assets/fonts`, is under the SIL Open Font License.
