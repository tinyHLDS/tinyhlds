-- Menus of the plugins' settings and commands. A value or the arguments are typed in the
-- message line of the client, which runs th_changecvar or th_executecmd.

hl.plugin{ name = "Plugin menus", version = "1.0", author = "th" }

local PENDING_SECONDS = 60
local pending = {} -- by userid
hl.on_map_start(function() pending = {} end)

local function userid(player)
  local info = hl.player_info(player)
  return info and info.userid
end

local function ask(admin, kind, name, console)
  local id = userid(admin)
  if not id then return end
  pending[id] = { kind = kind, name = name, till = hl.time() + PENDING_SECONDS }
  hl.chat(admin, hl.t(admin, "type", name))
  hl.client_command(admin, "messagemode", console)
end

local function take(admin, kind)
  local id = userid(admin)
  local entry = id and pending[id]
  if not entry or entry.kind ~= kind or entry.till < hl.time() then
    return hl.reply(admin, hl.t(admin, "nothing"))
  end
  pending[id] = nil
  return entry.name
end

local function show(admin, title, items)
  if #items == 0 then return hl.reply(admin, hl.t(admin, "empty")) end
  hl.menu{ title = title, items = items }:show(admin, 30)
end

-- A list of the plugins that have something; `open(by, name)` shows it.
local function plugins(admin, title, has, open)
  local items = {}
  for _, plugin in ipairs(hl.plugins()) do
    if has(plugin.name) then
      items[#items + 1] = { text = plugin.title ~= "" and plugin.title or plugin.name,
        on_select = function(by) open(by, plugin.name) end }
    end
  end
  show(admin, hl.t(admin, title), items)
end

local function settings_of(name) return hl.cvars(name) end

-- What `admin` may run: the commands of each plugin, by its name. The list of all commands is
-- built once, not once for each plugin.
local function commands_by_plugin(admin)
  local lists = {}
  for _, command in ipairs(hl.commands("console")) do
    local right = command.right ~= "" and command.right or nil
    if not right or hl.has_right(admin, right) then
      local list = lists[command.plugin] or {}
      list[#list + 1] = command
      lists[command.plugin] = list
    end
  end
  return lists
end

local function command(name, right, args_min, usage, help, run)
  hl.command{ name = name, right = right, args_min = args_min, usage = usage, help = help,
    places = { "chat", "console" }, run = function(admin, args)
      run(admin, args)
      return true
    end }
end

command("th_plugincvarmenu", "cvar", 0, "", "Plugin settings from a menu.", function(admin)
  plugins(admin, "settings_of", function(name) return #settings_of(name) > 0 end,
    function(by, name)
      local items = {}
      for _, cvar in ipairs(settings_of(name)) do
        local function text()
          -- The same values that th_cvar hides.
          local secret = hl.cvar_flags(cvar.name) % 64 >= 32
            or hl.cvar_secrecy(cvar.name) == "secret"
          local value = secret and "***" or tostring(hl.get_cvar(cvar.name))
          return cvar.name .. " " .. value:gsub("%c", " "):sub(1, 32)
        end
        items[#items + 1] = { text = text, right = "cvar", on_select = function(chooser)
            ask(chooser, "cvar", cvar.name, "th_changecvar")
          end }
      end
      show(by, name, items)
    end)
end)

command("th_changecvar", "cvar", 1, "<value>", "The value of the setting chosen in the menu.",
  function(admin, args)
    local name = take(admin, "cvar")
    if name then hl.fake_command(admin, "th_cvar", name, table.concat(args, " ")) end
  end)

command("th_plugincmdmenu", "menu", 0, "", "Plugin commands from a menu.", function(admin)
  local lists = commands_by_plugin(admin)
  plugins(admin, "commands_of", function(name) return lists[name] ~= nil end,
    function(by, name)
      local items = {}
      for _, entry in ipairs(commands_by_plugin(by)[name] or {}) do
        local right = entry.right ~= "" and entry.right or nil
        items[#items + 1] = { text = entry.name, right = right, on_select = function(chooser)
          if (entry.usage or ""):sub(1, 1) ~= "<" then
            hl.fake_command(chooser, entry.name)
          else
            ask(chooser, "command", entry.name, "th_executecmd")
          end
        end }
      end
      show(by, name, items)
    end)
end)

command("th_executecmd", "menu", 1, "<arguments>", "The arguments of the command chosen.",
  function(admin, args)
    local name = take(admin, "command")
    if name then hl.fake_command(admin, name, unpack(args)) end
  end)
