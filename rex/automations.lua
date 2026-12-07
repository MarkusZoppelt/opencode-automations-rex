-- OpenCode automations in Rex: an "Automations" group in the command palette, and the dashboard.
--
-- In ~/.config/rex/init.lua:
--
--   package.path = "/path/to/automations-rex/rex/?.lua;" .. package.path
--   require("automations").setup{
--     bin      = "/path/to/automations-rex",       -- the binary; Rex's PATH may not have it
--     opencode = "~/.nix-profile/bin/opencode2",   -- optional, if Rex's PATH doesn't have it
--     model    = "claude-agent/haiku#low",         -- optional, writes the summaries
--     theme    = "auto",                           -- optional: "auto", "dark" or "light"
--     notify   = true,                             -- optional: a notification when one runs
--     key      = "cmd+shift+a",                    -- optional, opens the dashboard
--     resume   = true,                             -- optional, false stops Rex bringing it back
--   }
--
-- Actions:
--   automations_open      Automations: Open Dashboard        a pane to the right, or focus the open one
--   automations_manage    Automations: Manage…               pick one, then what to do with it
--   automations_new       Automations: New Automation…       name, schedule, folder, session, prompt
--   automations_explain   Automations: Explain Automation…   a short summary, right in the palette
--   automations_brief     Automations: Brief Me              what's coming and what needs a look
--   automations_pause     Automations: Pause or Resume…      tick the ones that should run
--   automations_session   Automations: Open Session…         an automation's session, in a new tab
--   automations_glance    Automations: Glance                the dashboard, floating; Esc closes it
--   automations_refresh   Automations: Refresh

local M = {}

local SHELL = "com.superlogical.terminal.shell"
local ICONS = { code = "code", prompt = "document", shell = "terminal" }

local SCHEDULES = {
  { id = "0 8 * * *", title = "Every morning", subtitle = "08:00", icon = "clock" },
  { id = "0 9 * * 1-5", title = "Weekday mornings", subtitle = "09:00, Monday to Friday", icon = "clock" },
  { id = "0 18 * * *", title = "Every evening", subtitle = "18:00", icon = "clock" },
  { id = "0 9 * * 1", title = "Mondays", subtitle = "09:00", icon = "clock" },
  { id = "every 1 hour", title = "Every hour", icon = "clock" },
  { id = "in 1 hour", title = "Once, in an hour", icon = "clock" },
}

local function expand(p)
  if p and p:sub(1, 2) == "~/" then
    return (os.getenv("HOME") or "") .. p:sub(2)
  end
  return p
end

local function tilde(p)
  local home = os.getenv("HOME") or ""
  if home ~= "" and p:sub(1, #home) == home then
    return "~" .. p:sub(#home + 1)
  end
  return p
end

-- Text as palette rows: one per paragraph or bullet, the rest of a long one beneath it.
local function text_items(text)
  local items = {}
  for line in (text .. "\n"):gmatch("(.-)\n") do
    line = line:gsub("^%s+", ""):gsub("%s+$", "")
    if line ~= "" then
      local title, rest = line, nil
      if #line > 90 then
        local cut = line:sub(1, 90):match("^.*()%s") or 90
        title, rest = line:sub(1, cut - 1), line:sub(cut + 1)
      end
      items[#items + 1] = { id = "line" .. #items, title = title, subtitle = rest }
    end
  end
  return items
end

function M.setup(opts)
  opts = opts or {}
  local o = {
    bin = expand(opts.bin) or "automations-rex",
    opencode = expand(opts.opencode),
    model = opts.model,
    theme = opts.theme,
    notify = opts.notify,
    width = opts.width or 0.5,
    label = opts.label or "Automations",
  }

  local function common(a)
    if o.opencode then
      a[#a + 1] = "--opencode"
      a[#a + 1] = o.opencode
    end
    if o.model then
      a[#a + 1] = "--model"
      a[#a + 1] = o.model
    end
    return a
  end

  local function argv(extra)
    local a = common({ o.bin })
    if o.theme == "dark" or o.theme == "light" then
      a[#a + 1] = "--" .. o.theme
    end
    if o.notify == false then
      a[#a + 1] = "--no-notify"
    end
    for _, x in ipairs(extra or {}) do
      a[#a + 1] = x
    end
    return a
  end

  -- Runs the binary and reads its JSON answer, or logs why not.
  local function call(args, input, timeout)
    local a = { o.bin }
    for _, x in ipairs(args) do
      a[#a + 1] = x
    end
    common(a)
    local r = rex.exec(a, { timeout = timeout or 30, stdin = input })
    if not (r and r.ok) then
      local why = (r and r.stderr ~= "" and r.stderr) or "it didn't run"
      rex.log("error", "automations: " .. args[1] .. ": " .. why)
      return nil, why
    end
    return rex.json.decode(r.stdout)
  end

  local function block(extra, label)
    return rex.layout.block{
      flavor = SHELL,
      label = label or o.label,
      -- Started through the login shell, not shell = "none": that way the dashboard itself is the
      -- pane's process, which Rex checks before it trusts the resume report.
      options = { cwd = os.getenv("HOME"), command = argv(extra) },
    }
  end

  -- The dashboard in this session, if one is open.
  local function find()
    local r = rex.session.list_blocks{}
    for _, b in ipairs((r and r.blocks) or {}) do
      if b.label == o.label and b.placement == "placed" then
        return b.block_id
      end
    end
  end

  local function send(cmd)
    local r = rex.exec({ o.bin, "send", cmd }, { timeout = 5 })
    return r and r.ok
  end

  -- Opens the dashboard beside the current pane, or goes to the open one.
  local function open(ctx, extra)
    local id = find()
    if id then
      rex.session.focus_block{ block_id = id }
      return id, false
    end
    local r, err = rex.session.new_split{
      anchor_id = ctx.block_id,
      direction = "horizontal",
      side = "after",
      ratio = 1 - o.width,
      focus = true,
      layout = block(extra),
    }
    if not r then
      rex.log("error", "automations: " .. tostring(err))
      return nil
    end
    return r.block_ids and r.block_ids[1], true
  end

  local function show(ctx, id)
    local _, fresh = open(ctx, { "--select", id })
    if not fresh then send("select " .. id) end
  end

  local function summary()
    return call({ "summary" }, nil, 20)
  end

  local function counts(s)
    local t = string.format("%d active", s.active or 0)
    if (s.paused or 0) > 0 then t = t .. string.format(" · %d paused", s.paused) end
    if (s.failing or 0) > 0 then t = t .. string.format(" · %d failing", s.failing) end
    return t
  end

  -- Asks which automation, unless the caller said. Returns its id and what the summary knows.
  local function choose(args, title, confirm, keep)
    local s = summary()
    if not s then return nil end
    local byid, items = {}, {}
    for _, a in ipairs(s.items or {}) do
      byid[a.id] = a
      if not keep or keep(a) then
        items[#items + 1] = { id = a.id, title = a.title, subtitle = a.subtitle, detail = a.detail, icon = ICONS[a.kind] or "clock" }
      end
    end
    if args and args.id then
      return args.id, byid[args.id], s
    end
    local id = rex.ui.pick{ title = title .. " · " .. counts(s), placeholder = "Filter automations", confirm = confirm, items = items }
    return id, id and byid[id], s
  end

  local function open_session(a)
    if not (a and type(a.session) == "string") then
      rex.log("warn", "automations: no session to open")
      return
    end
    rex.session.new_window{
      layout = rex.layout.block{
        flavor = SHELL,
        label = a.title,
        options = { cwd = a.directory, command = { o.opencode or "opencode2", "--session", a.session, a.directory } },
      },
    }
  end

  -- A summary, in the palette. Choosing a line shows the automation in the dashboard.
  local function explain(ctx, id, fresh)
    local args = { "explain", id }
    if fresh then args[#args + 1] = "--fresh" end
    local r = call(args, nil, 90)
    if not r then return end
    local items = text_items(r.text)
    items[#items + 1] = { id = "again", title = "Ask again", subtitle = "A new summary from " .. r.model, icon = "star" }
    local pick = rex.ui.pick{
      title = r.name .. " · " .. r.model .. ", " .. r.ago,
      placeholder = "Summary",
      confirm = "Show in dashboard",
      items = items,
    }
    if pick == "again" then
      return explain(ctx, id, true)
    elseif pick then
      show(ctx, id)
    end
  end

  local function toggle(id, status)
    local verb = status == "active" and "pause" or "resume"
    local r = rex.exec(common({ o.bin, verb, id }), { timeout = 20 })
    if not (r and r.ok) then
      rex.log("error", "automations: " .. verb .. " failed: " .. ((r and r.stderr) or "not run"))
    end
  end

  rex.action{
    name = "automations_open",
    title = "Automations: Open Dashboard",
    category = "Automations",
    keywords = "opencode automation schedule cron timer reminder",
    description = "Your OpenCode automations in a pane to the right, or go to it if it is open.",
    run = function(ctx)
      open(ctx)
    end,
  }

  rex.action{
    name = "automations_manage",
    title = "Automations: Manage…",
    category = "Automations",
    keywords = "opencode automation schedule cron pause resume delete explain session",
    description = "Pick an automation, then what to do with it.",
    args = { id = "string?" },
    run = function(ctx, args)
      local id, a = choose(args, "Automations", "Choose")
      if not (id and a) then return end
      local actions = {}
      if type(a.fix) == "string" then
        actions[1] = { id = "fix", title = a.fix, subtitle = a.why, icon = "star" }
      end
      for _, x in ipairs{
        { id = "show", title = "Show in dashboard", subtitle = a.subtitle, icon = "star" },
        { id = "explain", title = "Explain", subtitle = "A few lines on what it does", icon = "document" },
      } do
        actions[#actions + 1] = x
      end
      if a.status == "active" then
        actions[#actions + 1] = { id = "toggle", title = "Pause", subtitle = "Next run " .. (a.detail or ""), icon = "clock" }
      elseif a.status == "paused" then
        actions[#actions + 1] = { id = "toggle", title = "Resume", subtitle = "It's paused", icon = "clock" }
      end
      if type(a.session) == "string" then
        actions[#actions + 1] = { id = "session", title = "Open its session", subtitle = "In a new tab", icon = "terminal" }
      end
      actions[#actions + 1] = { id = "delete", title = "Delete…", subtitle = "Asks first" }
      local what = rex.ui.pick{ title = a.title, placeholder = "What to do", confirm = "Do it", items = actions }
      if what == "show" then
        show(ctx, id)
      elseif what == "fix" then
        local session = a.fixSession
        if type(session) ~= "string" then
          local r = call({ "fix", id }, nil, 30)
          session = r and r.session
        end
        if session then
          open_session{ title = a.title, session = session, directory = a.directory }
        end
      elseif what == "explain" then
        explain(ctx, id)
      elseif what == "toggle" then
        toggle(id, a.status)
      elseif what == "session" then
        open_session(a)
      elseif what == "delete" then
        local sure = rex.ui.pick{
          title = "Delete “" .. a.title .. "”?",
          confirm = "Choose",
          items = {
            { id = "keep", title = "Keep it" },
            { id = "delete", title = "Delete it", subtitle = "It stops for good. This can't be undone." },
          },
        }
        if sure == "delete" then
          call({ "delete", id }, nil, 20)
        end
      end
    end,
  }

  rex.action{
    name = "automations_new",
    title = "Automations: New Automation…",
    category = "Automations",
    keywords = "opencode automation schedule cron create add reminder",
    description = "Name it, say when, where and what, and OpenCode runs it on schedule.",
    run = function(ctx)
      local name = rex.ui.input{ title = "New automation", placeholder = "What to call it", confirm = "Next: when" }
      if not name or name:match("^%s*$") then return end

      local when, why
      local title = "When should “" .. name .. "” run?"
      for _ = 1, 3 do
        local pick = rex.ui.pick{
          title = title,
          placeholder = "Pick, or type: 30 7 * * 1-5 · every 2 hours · in 20 minutes · 2027-01-02T10:00",
          confirm = "Next: where",
          items = SCHEDULES,
          allow_other = true,
        }
        if not pick then return end
        local text = type(pick) == "table" and pick.text or pick
        local r = call({ "schedule", text }, nil, 5)
        if r then
          when = { text = text, words = r.text }
          break
        end
        title = "Can't read “" .. text .. "”. When should it run?"
      end
      if not when then return end

      local s = summary() or { items = {} }
      local dirs, seen = {}, {}
      for _, a in ipairs(s.items or {}) do
        if not seen[a.directory] then
          seen[a.directory] = true
          dirs[#dirs + 1] = { id = a.directory, title = tilde(a.directory), icon = "folder" }
        end
      end
      local dir = rex.ui.pick{
        title = "Where does it work?",
        placeholder = "Pick a folder, or type a path",
        confirm = "Next: session",
        items = dirs,
        allow_other = true,
      }
      if not dir then return end
      if type(dir) == "table" then dir = expand(dir.text) end

      local sessions = { { id = "new", title = "A new session", subtitle = "Its own conversation in " .. tilde(dir), icon = "plus" } }
      for _, x in ipairs(call({ "sessions" }, nil, 20) or {}) do
        if x.directory == dir then
          sessions[#sessions + 1] = { id = x.id, title = (x.title ~= "" and x.title) or x.id, subtitle = x.id, icon = "terminal" }
        end
      end
      local session = rex.ui.pick{ title = "Which session does it talk to?", confirm = "Next: what", items = sessions }
      if not session then return end

      local prompt = rex.ui.input{
        title = "What should it do each time?",
        placeholder = "The prompt it sends, like: Check … and tell me …",
        confirm = "Next: check",
      }
      if not prompt or prompt:match("^%s*$") then return end

      local ok = rex.ui.pick{
        title = "Create “" .. name .. "”?",
        confirm = "Choose",
        items = {
          { id = "create", title = "Create it", subtitle = when.words .. " · " .. tilde(dir), icon = "plus" },
          { id = "cancel", title = "Cancel" },
        },
      }
      if ok ~= "create" then return end
      local made = call({ "create" }, rex.json.encode{
        name = name,
        directory = dir,
        schedule = when.text,
        prompt = prompt,
        session = session ~= "new" and session or nil,
      }, 30)
      if made then show(ctx, made.id) end
    end,
  }

  rex.action{
    name = "automations_explain",
    title = "Automations: Explain Automation…",
    category = "Automations",
    keywords = "opencode automation summary ai haiku what does",
    description = "A few lines on what one automation does, written by the model you set.",
    args = { id = "string?" },
    run = function(ctx, args)
      local id = choose(args, "Explain", "Explain")
      if id then explain(ctx, id) end
    end,
  }

  rex.action{
    name = "automations_brief",
    title = "Automations: Brief Me",
    category = "Automations",
    keywords = "opencode automation summary ai haiku overview today",
    description = "What's coming up and what needs a look, across every automation.",
    run = function(ctx)
      local fresh = false
      while true do
        local args = { "brief" }
        if fresh then args[#args + 1] = "--fresh" end
        local r = call(args, nil, 120)
        if not r then return end
        local items = text_items(r.text)
        items[#items + 1] = { id = "again", title = "Ask again", subtitle = "A new briefing from " .. r.model, icon = "star" }
        local pick = rex.ui.pick{ title = "Briefing · " .. r.model .. ", " .. r.ago, placeholder = "Briefing", confirm = "Open dashboard", items = items }
        if pick ~= "again" then
          if pick then open(ctx) end
          return
        end
        fresh = true
      end
    end,
  }

  rex.action{
    name = "automations_pause",
    title = "Automations: Pause or Resume…",
    category = "Automations",
    keywords = "opencode automation stop start disable enable",
    description = "Tick the automations that should run; untick the ones to pause.",
    run = function()
      local s = summary()
      if not s then return end
      local items, status = {}, {}
      for _, a in ipairs(s.items or {}) do
        if a.status ~= "done" then
          status[a.id] = a.status
          items[#items + 1] = {
            id = a.id,
            title = a.title,
            subtitle = a.subtitle,
            detail = a.detail,
            icon = ICONS[a.kind] or "clock",
            selected = a.status == "active",
          }
        end
      end
      local on = rex.ui.pick{ title = "Which should run? · " .. counts(s), placeholder = "Filter automations", confirm = "Apply", multiple = true, items = items }
      if not on then return end
      local want = {}
      for _, id in ipairs(on) do want[id] = true end
      for id, st in pairs(status) do
        if (st == "active") ~= (want[id] == true) then
          toggle(id, st)
        end
      end
    end,
  }

  rex.action{
    name = "automations_session",
    title = "Automations: Open Session…",
    category = "Automations",
    keywords = "opencode automation session chat",
    description = "The OpenCode session an automation belongs to, in a new tab.",
    args = { id = "string?" },
    run = function(_, args)
      local _, a = choose(args, "Open session", "Open in a new tab", function(x)
        return type(x.session) == "string"
      end)
      open_session(a)
    end,
  }

  rex.action{
    name = "automations_glance",
    title = "Automations: Glance",
    category = "Automations",
    keywords = "opencode automation quick look next",
    description = "What runs next and what needs a look, floating over this window. Esc closes it.",
    run = function()
      local r, err = rex.session.new_layer{
        bounds = { x = 0.38, y = 0.06, w = 0.58, h = 0.66 },
        focus = true,
        layout = block({ "--glance" }, o.label .. " Glance"),
      }
      if not r then
        rex.log("error", "automations: " .. tostring(err))
      end
    end,
  }

  rex.action{
    name = "automations_refresh",
    title = "Automations: Refresh",
    category = "Automations",
    run = function() send("refresh") end,
  }

  -- The dashboard reports how to start it again (OSC 7577). Trust exactly this binary, with the
  -- flags it reports, so Rex brings it back after a restart without asking.
  if opts.resume ~= false and o.bin:sub(1, 1) == "/" then
    rex.set("resume.trust.automations-rex", {
      command = { o.bin },
      flags = {
        ["--opencode"] = { "keep", values = 1 },
        ["--model"] = { "keep", values = 1 },
        ["--dark"] = "keep",
        ["--light"] = "keep",
        ["--no-notify"] = "keep",
        ["--no-pixels"] = "keep",
      },
    })
  end

  if opts.key then
    rex.bind(opts.key, "automations_open")
  end
  if opts.glance_key then
    rex.bind(opts.glance_key, "automations_glance")
  end
  if opts.manage_key then
    rex.bind(opts.manage_key, "automations_manage")
  end
end

return M
