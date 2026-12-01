# automations-rex

Your OpenCode automations as a [Rex](https://www.superlogical.com/rex) pane: a dashboard of what
runs next and what needs a look, every automation in full, and short summaries written on demand
by a cheap model.

- **Overview.** Counts, the next runs, what failed or is paused, what ran in the last two days,
  your projects, and an **AI briefing**: one click and the model reads every automation and
  writes a few lines on what's coming and what deserves a look.
- **Automations.** Every automation by project, soonest first, with filters and search. Select
  one for everything OpenCode's API has on it: schedule, next and last run, outcome, session,
  where its prompt goes, the code, prompt or command it runs, its args, last output and saved
  state. Buttons (and keys) pause or resume it, **Explain** it, open its session in a new Rex
  tab, copy its ID, or delete it after you confirm.
- **In Rex.** `rex/automations.lua` adds an **Automations** group to the command palette, with
  Rex's own picker for choosing an automation. The pane uses your terminal theme, reports its
  state through the program status protocol (OSC 7501): the next run on the tab, failing
  automations as errors, and automations that ran while you weren't looking as done until you
  select them. It also reports how to start it again (OSC 7577), and the Lua module trusts
  exactly this binary, so Rex brings the dashboard back after a restart.

All data comes from the running OpenCode service through `opencode api`, so the service's own
login is used and nothing here stores a password. Summaries go through OpenCode's stateless
`generate/text` endpoint, so no session is created. They are kept in
`~/Library/Caches/automations-rex/summaries.json` (mode 600) until you ask again; a summary
written before the automation last changed is marked as such. The palette talks to the running
pane over a Unix socket (mode 0600) in `$XDG_RUNTIME_DIR` or `$TMPDIR`.

## Use

```sh
nix develop -c cargo build --release
./target/release/automations-rex --opencode "$(command -v opencode2)"
```

`--model provider/model#variant` picks the model for summaries; the default is
`claude-agent/haiku#low`. `--page list`, `--select ID`, `--explain`, `--brief` and `--glance` set
where it starts.

Keys: `tab` or `1`/`2` switch pages, `↑↓`/`jk` select, `enter` open (in a narrow pane), `p` pause
or resume, `s` explain, `o` open its session, `c` copy its ID, `x` delete, `f` filter, `/` search,
`J`/`K` scroll the details, `b` brief me, `r` refresh, `q` quit. Everything is clickable too.
It refreshes every ten seconds on its own.

In `~/.config/rex/init.lua`:

```lua
package.path = "/path/to/automations-rex/rex/?.lua;" .. package.path
require("automations").setup{
  bin      = "/path/to/automations-rex/target/release/automations-rex",
  opencode = "~/.nix-profile/bin/opencode2",   -- if Rex's PATH doesn't have it
  model    = "claude-agent/haiku#low",         -- optional
  key      = "cmd+shift+a",                    -- optional, opens the dashboard
}
```

Then `rex config reload`. The actions also run from a shell: `rex do automations_open`,
`rex do automations_explain id=aut_…`, `rex do automations_brief`, `rex do automations_glance`.

The running pane takes commands too: `automations-rex send select ID`, `send explain ID`,
`send brief`, `send page list`, `send filter paused`, `send refresh`. `automations-rex summary`
prints what the palette lists, and `automations-rex toggle ID` pauses or resumes one.

## Checking a screen

`--snap` draws one frame from live data and prints it as text:

```sh
automations-rex --snap --size 140x50 --select aut_…
```
