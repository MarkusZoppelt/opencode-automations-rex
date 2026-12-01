-- OpenCode automations in Rex: an "Automations" group in the command palette.
--
-- In ~/.config/rex/init.lua:
--
--   package.path = "/path/to/automations-rex/rex/?.lua;" .. package.path
--   require("automations").setup{
--     bin      = "/path/to/automations-rex",       -- the binary; Rex's PATH may not have it
--     opencode = "~/.nix-profile/bin/opencode2",   -- optional, if Rex's PATH doesn't have it
--     model    = "claude-agent/haiku#low",         -- optional, writes the summaries
--     key      = "cmd+shift+a",                    -- optional, opens the dashboard
--     resume   = true,                             -- optional, false stops Rex bringing it back
--   }
--
-- Actions:
--   automations_open      Automations: Open Dashboard        a pane to the right, or focus the open one
--   automations_goto      Automations: Go to Automation…     every automation, with when it runs next
--   automations_explain   Automations: Explain Automation…   a short summary of one, written by the model
--   automations_brief     Automations: Brief Me              a few lines across all of them
--   automations_toggle    Automations: Pause or Resume…
--   automations_session   Automations: Open Session…         the session an automation belongs to, in a new tab
--   automations_glance    Automations: Glance                what's next and what needs a look, floating
--   automations_refresh   Automations: Refresh

local M = {}

local SHELL = "com.superlogical.terminal.shell"
local ICONS = { code = "code", prompt = "document", shell = "terminal" }

local function expand(p)
  if p and p:sub(1, 2) == "~/" then
    return (os.getenv("HOME") or "") .. p:sub(2)
  end
  return p
end

function M.setup(opts)
  opts = opts or {}
  local o = {
    bin = expand(opts.bin) or "automations-rex",
    opencode = expand(opts.opencode),
    model = opts.model,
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
    for _, x in ipairs(extra or {}) do
      a[#a + 1] = x
    end
    return a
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

  local function summary()
    local r = rex.exec(common({ o.bin, "summary" }), { timeout = 20 })
    if not (r and r.ok) then
      rex.log("error", "automations: summary failed: " .. ((r and r.stderr) or "not run"))
      return nil
    end
    return rex.json.decode(r.stdout)
  end

  -- Asks which automation, unless the caller said.
  local function choose(args, title, confirm, keep)
    if args and args.id then
      return args.id, nil
    end
    local s = summary()
    if not s then return nil end
    local items, byid = {}, {}
    for _, a in ipairs(s.items or {}) do
      if not keep or keep(a) then
        items[#items + 1] = {
          id = a.id,
          title = a.title,
          subtitle = a.subtitle,
          detail = a.detail,
          icon = ICONS[a.kind] or "clock",
        }
        byid[a.id] = a
      end
    end
    local counts = string.format("%d active", s.active or 0)
    if (s.paused or 0) > 0 then counts = counts .. string.format(" · %d paused", s.paused) end
    if (s.failing or 0) > 0 then counts = counts .. string.format(" · %d failing", s.failing) end
    local id = rex.ui.pick{
      title = title .. " · " .. counts,
      placeholder = "Filter automations",
      confirm = confirm,
      items = items,
    }
    return id, id and byid[id]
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
    name = "automations_goto",
    title = "Automations: Go to Automation…",
    category = "Automations",
    keywords = "opencode automation schedule cron",
    args = { id = "string?" },
    run = function(ctx, args)
      local id = choose(args, "Automations", "Show")
      if not id then return end
      local _, fresh = open(ctx, { "--select", id })
      if not fresh then send("select " .. id) end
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
      if not id then return end
      local _, fresh = open(ctx, { "--select", id, "--explain" })
      if not fresh then send("explain " .. id) end
    end,
  }

  rex.action{
    name = "automations_brief",
    title = "Automations: Brief Me",
    category = "Automations",
    keywords = "opencode automation summary ai haiku overview today",
    description = "What's coming up and what needs a look, across every automation.",
    run = function(ctx)
      local _, fresh = open(ctx, { "--brief" })
      if not fresh then send("brief") end
    end,
  }

  rex.action{
    name = "automations_toggle",
    title = "Automations: Pause or Resume…",
    category = "Automations",
    keywords = "opencode automation stop start disable enable",
    args = { id = "string?" },
    run = function(_, args)
      local id = choose(args, "Pause or resume", "Pause or resume", function(a)
        return a.status ~= "done"
      end)
      if not id then return end
      local r = rex.exec(common({ o.bin, "toggle", id }), { timeout = 20 })
      if not (r and r.ok) then
        rex.log("error", "automations: toggle failed: " .. ((r and r.stderr) or "not run"))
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
      local id, a = choose(args, "Open session", "Open in a new tab", function(x)
        return type(x.session) == "string"
      end)
      if not id then return end
      if not a then
        local s = summary()
        for _, x in ipairs((s and s.items) or {}) do
          if x.id == id then a = x end
        end
      end
      if not (a and type(a.session) == "string") then
        rex.log("warn", "automations: " .. id .. " has no session")
        return
      end
      rex.session.new_window{
        layout = rex.layout.block{
          flavor = SHELL,
          label = a.title,
          options = {
            cwd = a.directory,
            command = { o.opencode or "opencode2", "--session", a.session, a.directory },
          },
        },
      }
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
        bounds = { x = 0.42, y = 0.06, w = 0.54, h = 0.62 },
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

  -- The dashboard reports how to start it again (OSC 7577). Trust exactly this binary,
  -- with the two flags it reports, so Rex brings it back after a restart without asking.
  if opts.resume ~= false and o.bin:sub(1, 1) == "/" then
    rex.set("resume.trust.automations-rex", {
      command = { o.bin },
      flags = {
        ["--opencode"] = { "keep", values = 1 },
        ["--model"] = { "keep", values = 1 },
      },
    })
  end

  if opts.key then
    rex.bind(opts.key, "automations_open")
  end
  if opts.glance_key then
    rex.bind(opts.glance_key, "automations_glance")
  end
  if opts.goto_key then
    rex.bind(opts.goto_key, "automations_goto")
  end
end

return M
