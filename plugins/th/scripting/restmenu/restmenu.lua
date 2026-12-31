-- Takes weapons, equipment and ammo out of the game: they cannot be bought, bought again,
-- bought for a bot, picked up or given at a spawn.

hl.plugin{ name = "Restrict weapons", version = "1.0", author = "th" }

local cfg = hl.config{
  weapons = { default = {}, type = "list", help = "Weapons restricted when nothing is saved." },
  equipment = { default = {}, type = "list",
    help = "Equipment and ammo (primammo, secammo) restricted when nothing is saved." },
}

-- The group, the name an admin types, and the number of the item (none: ammo).
local GROUPS = {
  { "pistols", { { "usp", 16 }, { "glock18", 17 }, { "deagle", 26 }, { "p228", 1 },
    { "elite", 10 }, { "fiveseven", 11 } } },
  { "shotguns", { { "m3", 21 }, { "xm1014", 5 } } },
  { "smgs", { { "mp5navy", 19 }, { "tmp", 23 }, { "p90", 30 }, { "mac10", 7 }, { "ump45", 12 } } },
  { "rifles", { { "ak47", 28 }, { "sg552", 27 }, { "m4a1", 22 }, { "aug", 8 }, { "galil", 14 },
    { "famas", 15 } } },
  { "snipers", { { "scout", 3 }, { "awp", 18 }, { "g3sg1", 24 }, { "sg550", 13 } } },
  { "machineguns", { { "m249", 20 } } },
  { "equipment", { { "vest", 33 }, { "vesthelm", 34 }, { "flash", 25 }, { "hegren", 4 },
    { "sgren", 9 }, { "defuser", 32 }, { "nvgs", 31 }, { "shield", 0 } }, true },
  { "ammo", { { "primammo" }, { "secammo" } }, true },
}

local known, groups = {}, {}
for _, group in ipairs(GROUPS) do
  local names = {}
  groups[group[1]] = names
  for _, item in ipairs(group[2]) do
    names[#names + 1] = item[1]
    known[item[1]] = { id = item[2], equipment = group[3] }
  end
end

local weapons = hl.cvar{ name = "th_restrweapons", default = table.concat(cfg.weapons, " "),
  help = "The restricted weapons, names separated by spaces." }
local equipment = hl.cvar{ name = "th_restrequipammo",
  default = table.concat(cfg.equipment, " "),
  help = "The restricted equipment and ammo, names separated by spaces." }
local by_map = hl.cvar{ name = "th_restrmapsettings", default = 0, min = 0, max = 1,
  help = "1: save and load the restrictions for each map by itself." }
local memory = hl.store("th_restrict")

local key, names, ids = nil, {}, {}

-- The restricted names and item numbers, as the two settings have them now.
local function blocked()
  local now = weapons:get() .. " " .. equipment:get()
  if now ~= key then
    key, names, ids = now, {}, {}
    for name in now:lower():gmatch("[%w_]+") do
      local item = known[name]
      if item then
        names[name] = true
        if item.id then ids[item.id] = true end
      end
    end
  end
  return names
end

local function write()
  local out = { {}, {} }
  for _, group in ipairs(GROUPS) do
    for _, item in ipairs(group[2]) do
      if names[item[1]] then
        local list = out[group[3] and 2 or 1]
        list[#list + 1] = item[1]
      end
    end
  end
  weapons:set(table.concat(out[1], " "))
  equipment:set(table.concat(out[2], " "))
  key = nil
end

-- One name, one group or "all".
local function set(what, on)
  local list = groups[what]
  if what == "all" then
    list = {}
    for name in pairs(known) do list[#list + 1] = name end
  end
  if not list and known[what] then list = { what } end
  if not list then return false end
  blocked()
  for _, name in ipairs(list) do names[name] = on or nil end
  write()
  return true
end

local function slot_name() return by_map:number() ~= 0 and hl.map_name() or "*" end

local function save() memory:set(slot_name(), weapons:get() .. ";" .. equipment:get()) end

local function load()
  local text = memory:get(slot_name())
  if not text then return false end
  local w, e = tostring(text):match("^([^;]*);(.*)$")
  if not w then return false end
  weapons:set(w)
  equipment:set(e)
  return true
end

hl.on_map_start(function() load() end)

local function listed()
  local out = {}
  blocked()
  for _, group in ipairs(GROUPS) do
    for _, item in ipairs(group[2]) do
      if names[item[1]] then out[#out + 1] = item[1] end
    end
  end
  return #out > 0 and table.concat(out, " ") or "-"
end

local function report(admin, what, ...)
  hl.log_admin(admin, what, ...)
  hl.show_activity(admin, "changed")
end

hl.command{ name = "th_restrict", right = "config", places = { "chat", "console", "server" },
  args_min = 1, usage = "<on|off> <name|group|all> | list | status | save | load",
  help = "Restrict weapons, equipment and ammo.",
  run = function(admin, args)
    local what, target = args[1]:lower(), (args[2] or ""):lower()
    if what == "on" or what == "off" then
      -- on: the restriction is on.
      if not set(target, what == "on") then
        hl.reply(admin, hl.t(admin, "unknown", target))
        return true
      end
      report(admin, "restrict %s %s", what, target)
      hl.reply(admin, hl.t(admin, "now", listed()))
    elseif what == "list" then
      for _, group in ipairs(GROUPS) do
        hl.reply(admin, group[1] .. ": " .. table.concat(groups[group[1]], " "))
      end
    elseif what == "status" then
      hl.reply(admin, hl.t(admin, "now", listed()))
    elseif what == "save" then
      save()
      report(admin, "save restrictions")
      hl.reply(admin, hl.t(admin, "saved"))
    elseif what == "load" then
      local found = load()
      if found then report(admin, "load restrictions") end
      hl.reply(admin, hl.t(admin, found and "loaded" or "nothing"))
    else
      hl.reply(admin, hl.t(admin, "unknown", what))
    end
    return true
  end }

local show

local function group_menu(admin, group, page)
  blocked()
  local items = {}
  for _, name in ipairs(groups[group]) do
    items[#items + 1] = { text = names[name] and name .. " - " .. hl.t(admin, "off") or name,
      right = "config",
      on_select = function(by, _, index)
        blocked()
        local on = not names[name]
        set(name, on)
        report(by, "restrict %s %s", on and "on" or "off", name)
        group_menu(by, group, math.ceil(index / 7))
      end }
  end
  items[#items + 1] = { text = hl.t(admin, "back"), on_select = function(by) show(by) end }
  hl.menu{ title = hl.t(admin, "title"), items = items }:show(admin, 60, page)
end

function show(admin)
  local items = {}
  for _, group in ipairs(GROUPS) do
    items[#items + 1] = { text = hl.t(admin, group[1]),
      on_select = function(by) group_menu(by, group[1]) end }
  end
  items[#items + 1] = { text = hl.t(admin, "save"), right = "config", on_select = function(by)
    save()
    report(by, "save restrictions")
    hl.reply(by, hl.t(by, "saved"))
  end }
  hl.menu{ title = hl.t(admin, "title"), items = items }:show(admin, 60)
end

hl.command{ name = "th_restmenu", right = "config", places = { "chat", "console" },
  help = "Restrict weapons from a menu.", run = function(admin)
    show(admin)
    return true
  end }

hl.on_has_restrict_item(function(player, item, kind)
  blocked()
  if not ids[item] then return end
  -- Only a purchase is answered: a touch comes again and again.
  if kind == 0 and not hl.player_info(player).bot then
    hl.center_t(player, "restricted")
  end
  return hl.BLOCK, true
end)

-- A weapon that lies on its own or is given does not ask the question above.
hl.on_can_have_player_item(function(_, item)
  blocked()
  if not next(ids) then return end
  local info = hl.weapon_info(hl.classname(item))
  if info and ids[info.id] then return hl.BLOCK, false end
end)

hl.on_buy_gun_ammo(function(player, weapon, blink)
  local restricted = blocked()
  if not (restricted.primammo or restricted.secammo) then return end
  local info = hl.weapon_info(hl.classname(weapon))
  if not info then return end
  if (info.slot == 1 and restricted.primammo) or (info.slot == 2 and restricted.secammo) then
    if blink and not hl.player_info(player).bot then
      hl.center_t(player, "restricted")
    end
    return hl.BLOCK, false
  end
end)

hl.provide("th_restrict", {
  blocked = function(name) return blocked()[name] == true end,
})
