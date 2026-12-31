-- Pauses plugins, and remembers which.

hl.plugin{ name = "Plugin pausing", version = "1.0", author = "th" }

local store = hl.store("th_pause")
-- Without these nobody could get the others back.
local ALWAYS = { pausecfg = true, admin = true }

local function set_of(key) return hl.json.decode(store:get(key) or "") or {} end
local function put(key, set) store:set(key, next(set) and hl.json.encode(set) or nil) end

local function reply(player, key, ...) hl.reply(player, hl.t(player, key, ...)) end

local function find(text)
  local wanted = (text or ""):lower()
  for _, plugin in ipairs(hl.plugins()) do
    if plugin.name:lower() == wanted or (plugin.title or ""):lower() == wanted then
      return plugin
    end
  end
end

local function kept(plugin)
  local keep = set_of("keep")
  return ALWAYS[plugin.name] or keep[plugin.name]
end

local function pause(admin, plugin, on)
  if on and kept(plugin) then return reply(admin, "kept", plugin.name) end
  if on then hl.pause_plugin(plugin.name) else hl.unpause_plugin(plugin.name) end
  hl.log_admin(admin, on and 'pause plugin "%s"' or 'enable plugin "%s"', plugin.name)
  hl.show_activity(admin, on and "paused" or "enabled", plugin.name)
  return true
end

local function all(admin, on)
  for _, plugin in ipairs(hl.plugins()) do
    local wrong = on and "running" or "paused"
    if plugin.status == wrong and not (on and kept(plugin)) then
      if on then hl.pause_plugin(plugin.name) else hl.unpause_plugin(plugin.name) end
    end
  end
  hl.log_admin(admin, on and "pause all plugins" or "enable all plugins")
  hl.show_activity(admin, on and "all_paused" or "all_enabled")
end

local function list(admin)
  reply(admin, "head")
  local saved = set_of("saved")
  for _, plugin in ipairs(hl.plugins()) do
    hl.reply(admin, string.format("%-16s %-8s %s", plugin.name, plugin.status,
      saved[plugin.name] and "saved" or ""))
  end
end

local ACTIONS = {
  list = list,
  pause = function(admin, plugin) pause(admin, plugin, true) end,
  enable = function(admin, plugin)
    local saved = set_of("saved")
    saved[plugin.name] = nil
    put("saved", saved)
    pause(admin, plugin, false)
  end,
  -- Paused now and after every start.
  stop = function(admin, plugin)
    if not pause(admin, plugin, true) then return end
    local saved = set_of("saved")
    saved[plugin.name] = true
    put("saved", saved)
  end,
  save = function(admin)
    local saved = {}
    for _, plugin in ipairs(hl.plugins()) do
      if plugin.status == "paused" then saved[plugin.name] = true end
    end
    put("saved", saved)
    hl.log_admin(admin, "save paused plugins")
    reply(admin, "saved")
  end,
  clear = function(admin)
    put("saved", {})
    hl.log_admin(admin, "forget paused plugins")
    reply(admin, "cleared")
  end,
  add = function(admin, plugin)
    local keep = set_of("keep")
    keep[plugin.name] = true
    put("keep", keep)
    hl.log_admin(admin, 'never pause "%s"', plugin.name)
    reply(admin, "kept", plugin.name)
  end,
}
local NEEDS_PLUGIN = { pause = true, enable = true, stop = true, add = true }

local function command(name, places, args_min, usage, help, run)
  hl.command{ name = name, right = "config", places = places, args_min = args_min,
    usage = usage, help = help, run = function(admin, args)
      run(admin, args)
      return true
    end }
end
local ANYWHERE = { "console", "chat", "server" }

command("th_pausecfg", ANYWHERE, 1, "<list|pause|enable|stop|save|clear|add> [plugin]",
  "Pause plugins and remember it.", function(admin, args)
    local action = ACTIONS[args[1]:lower()]
    if not action then return reply(admin, "what", args[1]) end
    local plugin
    if NEEDS_PLUGIN[args[1]:lower()] then
      plugin = find(args[2])
      if not plugin then return reply(admin, "no_plugin", args[2] or "") end
    end
    action(admin, plugin)
  end)

command("th_off", ANYWHERE, 0, "", "Pause all plugins.", function(admin) all(admin, true) end)
command("th_on", ANYWHERE, 0, "", "Enable all plugins.", function(admin) all(admin, false) end)

command("th_pausecfgmenu", { "console", "chat" }, 0, "", "Pause plugins from a menu.",
  function(admin)
    local items = {}
    for _, plugin in ipairs(hl.plugins()) do
      if plugin.status ~= "failed" and not kept(plugin) then
        local paused = plugin.status == "paused"
        items[#items + 1] = { text = plugin.name .. (paused and " (off)" or " (on)"),
          right = "config", on_select = function(by)
            hl.fake_command(by, "th_pausecfg", paused and "enable" or "pause", plugin.name)
          end }
      end
    end
    hl.menu{ title = hl.t(admin, "title"), items = items }:show(admin, 30)
  end)

hl.on_configs_loaded(function()
  local saved = set_of("saved")
  for _, plugin in ipairs(hl.plugins()) do
    if saved[plugin.name] and plugin.status == "running" and not kept(plugin) then
      hl.pause_plugin(plugin.name)
    end
  end
end)
