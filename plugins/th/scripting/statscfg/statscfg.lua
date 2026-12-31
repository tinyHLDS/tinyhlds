-- Turns the announcements and statistics on and off, from the console or a menu.

hl.plugin{ name = "Statistics settings", version = "1.0", author = "th" }

local store = hl.store("th_statscfg")
local PREFIX = "th_stats_"

-- The switches the announcements made, by their short names.
local function switches()
  local out = {}
  for _, c in ipairs(hl.cvars("miscstats")) do
    if c.name:sub(1, #PREFIX) == PREFIX then out[#out + 1] = c.name:sub(#PREFIX + 1) end
  end
  table.sort(out)
  return out
end

local function known(key)
  for _, name in ipairs(switches()) do
    if name == key then return true end
  end
  return false
end

local function is_on(key) return hl.cvar_number(PREFIX .. key) ~= 0 end

local function set(key, on) hl.set_cvar(PREFIX .. key, on and 1 or 0) end

local function save()
  local out = {}
  for _, key in ipairs(switches()) do
    out[#out + 1] = key .. "=" .. (is_on(key) and 1 or 0)
  end
  store:set("switches", table.concat(out, " "))
end

local function load()
  local text = store:get("switches")
  if not text then return false end
  for key, value in tostring(text):gmatch("([%w_]+)=([01])") do
    if known(key) then set(key, value == "1") end
  end
  return true
end

hl.on_map_start(function() load() end)

local function report(admin, what, ...)
  hl.log_admin(admin, what, ...)
  hl.show_activity(admin, "changed")
end

hl.command{ name = "th_statscfg", right = "config", places = { "console", "server", "chat" },
  args_min = 1, usage = "<on|off> <name> | list | save | load",
  help = "Switch announcements on and off.", run = function(admin, args)
    local what = args[1]:lower()
    if what == "on" or what == "off" then
      local key = (args[2] or ""):lower()
      if not known(key) then
        hl.reply(admin, hl.t(admin, "unknown", key))
        return true
      end
      set(key, what == "on")
      report(admin, "statscfg %s %s", what, key)
      hl.reply(admin, key .. ": " .. what)
    elseif what == "list" then
      for _, key in ipairs(switches()) do
        hl.reply(admin, key .. ": " .. (is_on(key) and "on" or "off"))
      end
    elseif what == "save" then
      save()
      report(admin, "statscfg save")
      hl.reply(admin, hl.t(admin, "saved"))
    elseif what == "load" then
      local found = load()
      if found then report(admin, "statscfg load") end
      hl.reply(admin, hl.t(admin, found and "loaded" or "nothing"))
    else
      hl.reply(admin, hl.t(admin, "unknown", what))
    end
    return true
  end }

local function show(admin, page)
  local items = {}
  for _, key in ipairs(switches()) do
    items[#items + 1] = { text = key .. ": " .. (is_on(key) and "on" or "off"),
      right = "config",
      on_select = function(by, _, index)
        local on = not is_on(key)
        set(key, on)
        report(by, "statscfg %s %s", on and "on" or "off", key)
        show(by, math.ceil(index / 7))
      end }
  end
  items[#items + 1] = { text = hl.t(admin, "save"), right = "config", on_select = function(by)
    save()
    report(by, "statscfg save")
    hl.reply(by, hl.t(by, "saved"))
  end }
  hl.menu{ title = hl.t(admin, "title"), items = items }:show(admin, 60, page)
end

hl.command{ name = "th_statscfgmenu", right = "config", places = { "console", "chat" },
  help = "Switch announcements from a menu.", run = function(admin)
    show(admin)
    return true
  end }
