-- The two menus that lead to the others: the admins' and everybody's.

hl.plugin{ name = "Menus", version = "1.0", author = "th" }

local MAX_ITEMS = 48

-- text is a phrase of this plugin for the shipped entries.
local admin_items = {
  { key = "kick", command = "th_kickmenu" },
  { key = "ban", command = "th_banmenu" },
  { key = "slap", command = "th_slapmenu" },
  { key = "team", command = "th_teammenu" },
  { key = "commands", command = "th_clcmdmenu" },
  { key = "cvars", command = "th_cvarmenu" },
  { key = "plugin_cvars", command = "th_plugincvarmenu" },
  { key = "plugin_commands", command = "th_plugincmdmenu" },
  { key = "plugins", command = "th_pausecfgmenu" },
  { key = "language", command = "th_langmenu" },
}
local client_items = { { key = "language", command = "th_langmenu" } }

local function commands()
  local by_name = {}
  for _, command in ipairs(hl.commands()) do by_name[command.name] = command end
  return by_name
end

local function show(player, list, title)
  local known, items, may = commands(), {}, {}
  for _, entry in ipairs(list) do
    local words = {}
    for word in entry.command:gmatch("%S+") do words[#words + 1] = word end
    local command = known[words[1]]
    local right = entry.right or command and command.right
    if right == "" then right = nil end
    if right and may[right] == nil then may[right] = hl.has_right(player, right) end
    if command and (not right or may[right]) then
      local function text() return entry.key and hl.t(player, entry.key) or entry.text end
      items[#items + 1] = { text = text,
        right = right, on_select = function(by) hl.fake_command(by, unpack(words)) end }
    end
  end
  if #items == 0 then return hl.reply(player, hl.t(player, "empty")) end
  hl.menu{ title = hl.t(player, title), items = items }:show(player, 30)
end

hl.command{ name = "th_menu", right = "menu", places = { "chat", "console" },
  help = "The admin menu.", run = function(player)
    show(player, admin_items, "admin_menu")
    return true
  end }

hl.command{ name = "th_clientmenu", places = { "chat", "console" }, help = "The menu of all.",
  run = function(player)
    show(player, client_items, "client_menu")
    return true
  end }

local function add(list, args)
  if #list >= MAX_ITEMS then return hl.log("the menu is full") end
  local right = args[3]
  if right == "" or right == "all" or right == "-" then right = nil end
  list[#list + 1] = { text = args[1]:gsub("%c", " "):sub(1, 64), command = args[2],
    right = right }
end

hl.command{ name = "th_addmenuitem", places = { "server" }, args_min = 2,
  usage = "<text> <command> [right] [plugin]", help = "Add to the admin menu.",
  run = function(_, args)
    add(admin_items, args)
    return true
  end }

hl.command{ name = "th_addclientmenuitem", places = { "server" }, args_min = 2,
  usage = "<text> <command> [right] [plugin]", help = "Add to the menu of all.",
  run = function(_, args)
    add(client_items, args)
    return true
  end }
