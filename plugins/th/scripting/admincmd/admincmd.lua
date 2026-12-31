-- The admin's commands: kick, ban, slay, slap, map, settings, rcon and the lists.

hl.plugin{ name = "Admin commands", version = "1.0", author = "th" }

local cfg = hl.config{
  tempban_maxtime = { default = 4320, min = 0,
    help = "Longest ban in minutes without the right ban_forever; 0: no limit." },
}
local tempban_maxtime = hl.cvar{ name = "th_tempban_maxtime", default = cfg.tempban_maxtime,
  min = 0, protected = true, help = "Longest ban without the right ban_forever; 0: no limit." }

local bans = hl.store("th_bans")
local MAX_LAST, MAX_LEAVE_TAGS = 32, 4
local last = {}

local function reply(player, key, ...) hl.reply(player, hl.t(player, key, ...)) end

local function one(admin, text, options)
  local found, why = hl.find_target(admin, text, options)
  if not found then return hl.reply(admin, why) end
  return found[1]
end

local function command(name, right, args_min, usage, help, run)
  hl.command{ name = name, right = right, args_min = args_min, usage = usage, help = help,
    run = function(admin, args, text)
      run(admin, args, text)
      return true
    end }
end

local function whole(text, low, high)
  local n = tonumber(text)
  if n and n % 1 == 0 and n >= low and n <= high then return n end
end

local function reason_of(args, from) return table.concat(args, " ", from) end

-- Kick, slay, slap.

command("th_kick", "kick", 1, "<name|#userid> [reason]", "Put a player out.",
  function(admin, args)
    local player = one(admin, args[1])
    if not player then return end
    local name = hl.player_info(player).name
    hl.kick(player, reason_of(args, 2), admin)
    hl.show_activity(admin, "kicked", name)
  end)

command("th_slay", "slay", 1, "<name|#userid>", "Kill a player.", function(admin, args)
  local player = one(admin, args[1], { alive = true })
  if not player then return end
  local name = hl.player_info(player).name
  hl.slay(player, admin)
  hl.show_activity(admin, "slayed", name)
end)

command("th_slap", "slay", 1, "<name|#userid> [damage]", "Slap a player.", function(admin, args)
  local damage = whole(args[2] or "0", 0, 100000)
  if not damage then return reply(admin, "bad_number", args[2]) end
  local player = one(admin, args[1], { alive = true })
  if not player then return end
  local name = hl.player_info(player).name
  hl.slap(player, damage, admin)
  hl.show_activity(admin, "slapped", name, damage)
end)

-- Bans. They are kept in a store of their own too, and given to the server again at the
-- start, so they hold also when server.cfg does not run the ban files.

local function steam_id(text)
  return text:match("^STEAM_%d+:%d+:%d+$") or text:match("^VALVE_%d+:%d+:%d+$")
end

local function address(text)
  local a, b, c, d = text:match("^(%d+)%.(%d+)%.(%d+)%.(%d+)$")
  return a and tonumber(a) < 256 and tonumber(b) < 256 and tonumber(c) < 256 and tonumber(d) < 256
end

local function identity(admin)
  local info = admin ~= 0 and hl.player_info(admin)
  if not info then return "console" end
  return info.ip .. " " .. info.name
end

local function forever(admin) return admin == 0 or hl.has_right(admin, "ban_forever") end

local function may_ban(admin, text)
  local minutes = whole(text, 0, 5256000)
  if not minutes then return reply(admin, "bad_number", text) end
  local most = tempban_maxtime:number()
  if most > 0 and (minutes == 0 or minutes > most) and not forever(admin) then
    return reply(admin, "temp_only", most)
  end
  return minutes
end

local function remember(key, minutes, admin)
  local till = minutes > 0 and hl.clock() + minutes * 60 or 0
  local kept, why = bans:set(key, hl.json.encode({ till = till, by = identity(admin) }), true)
  if not kept then
    hl.log("error: the ban of " .. key .. " is not stored: " .. why)
    reply(admin, "ban_not_stored", key)
  end
end

local function ban(admin, args, by_ip)
  local minutes = may_ban(admin, args[2])
  if not minutes then return end
  local player = one(admin, args[1], { bots = false })
  if not player then return end
  local info = hl.player_info(player)
  local key = not by_ip and steam_id(info.steam_id) or info.ip
  if hl.ban(player, { minutes = minutes, reason = reason_of(args, 3), ip = by_ip, by = admin }) then
    remember(key, minutes, admin)
    hl.show_activity(admin, minutes == 0 and "banned_forever" or "banned", info.name, minutes)
  end
end

command("th_ban", "ban", 2, "<name|#userid> <minutes> [reason]", "Ban a player; 0: forever.",
  function(admin, args) ban(admin, args, false) end)

command("th_banip", "ban", 2, "<name|#userid> <minutes> [reason]", "Ban a player's address.",
  function(admin, args) ban(admin, args, true) end)

-- Whether an id or an address belongs to somebody `admin` must not touch.
local function immune(admin, key)
  if admin == 0 or hl.has_right(admin, "ignore_immunity") then return false end
  for _, player in ipairs(hl.players{ connecting = true }) do
    local info = hl.player_info(player)
    if player ~= admin and (info.steam_id == key or info.ip == key)
      and hl.has_right(player, "immunity") then return true end
  end
  for _, entry in ipairs(hl.admins()) do
    if entry.steam_id == key or entry.ip == key then
      for _, right in ipairs(entry.can) do
        if right == "immunity" or right == "all" then return true end
      end
    end
  end
  for _, gone in ipairs(last) do
    if gone.immune and (gone.steam_id == key or gone.ip == key) then return true end
  end
  return false
end

command("th_addban", "ban", 2, "<SteamID|address> <minutes> [reason]", "Ban somebody by id.",
  function(admin, args)
    local key = args[1]
    if not (steam_id(key) or address(key)) then return reply(admin, "bad_id", key) end
    local minutes = may_ban(admin, args[2])
    if not minutes then return end
    if immune(admin, key) then return reply(admin, "immune", key) end
    if hl.ban(key, { minutes = minutes, reason = reason_of(args, 3), by = admin }) then
      remember(key, minutes, admin)
      hl.show_activity(admin, minutes == 0 and "banned_forever" or "banned", key, minutes)
    end
  end)

command("th_unban", "ban", 1, "<SteamID|address>", "Take a ban back.", function(admin, args)
  local key = args[1]
  if not (steam_id(key) or address(key)) then return reply(admin, "bad_id", key) end
  if not forever(admin) then
    local ban_of = hl.json.decode(bans:get(key) or "")
    if not ban_of or ban_of.till == 0 or ban_of.by ~= identity(admin) then
      return reply(admin, "not_your_ban")
    end
  end
  bans:remove(key)
  hl.server_command(steam_id(key) and "removeid" or "removeip", key)
  hl.server_command(steam_id(key) and "writeid" or "writeip")
  hl.log_admin(admin, 'unban "%s"', key)
  hl.show_activity(admin, "unbanned", key)
end)

-- One stored ban goes back into the server's list; one that ran out leaves the store.
local function restore(key)
  local stored = bans:get(key)
  if not stored then return end
  local now, ban_of = hl.clock(), hl.json.decode(stored)
  if not ban_of or (ban_of.till ~= 0 and ban_of.till <= now)
    or not (steam_id(key) or address(key)) then
    return bans:remove(key)
  end
  local minutes = ban_of.till == 0 and 0 or math.ceil((ban_of.till - now) / 60)
  hl.server_command(steam_id(key) and "banid" or "addip", minutes, key)
end

-- The server's command buffer holds only some hundred of these lines, and a frame has a
-- budget: a portion a frame.
local PORTION = 5
local next_portion

hl.on_configs_loaded(function()
  if next_portion then hl.cancel_timer(next_portion) end
  local keys, at = bans:keys(), 1
  local function portion()
    for i = at, math.min(at + PORTION - 1, #keys) do restore(keys[i]) end
    at = at + PORTION
    next_portion = at <= #keys and hl.timer(0, portion) or nil
  end
  -- Not in the frame of the map's start, which has the reading of the names to do.
  next_portion = hl.timer(0, portion)
end)

-- Maps.

local changing = hl.event("map:changing") -- in how many seconds the map changes

command("th_map", "map", 1, "<map>", "Change the map.", function(admin, args)
  local map = args[1]
  if not map:match("^[%w_%-%+]+$") or not hl.is_map_valid(map) then
    return reply(admin, "no_map", map)
  end
  hl.log_admin(admin, 'changelevel "%s"', map)
  hl.show_activity(admin, "changed_map", map)
  changing:fire(2)
  hl.timer(2, function() hl.change_level(map) end)
end)

command("th_extendmap", "map", 1, "<minutes>", "Make the map longer.", function(admin, args)
  local minutes = whole(args[1], 1, 1440)
  if not minutes then return reply(admin, "bad_number", args[1]) end
  local limit = hl.cvar_number("mp_timelimit") or 0
  if limit <= 0 then return reply(admin, "no_timelimit") end
  hl.set_cvar("mp_timelimit", limit + minutes)
  hl.log_admin(admin, 'extend map %s minutes', minutes)
  hl.show_activity(admin, "extended", minutes)
end)

-- Settings. What hl.cvar_secrecy names asks for rcon, and a secret is never shown.

local PROTECTED = 32

command("th_cvar", "cvar", 1, "<setting> [value] | add <setting>", "Read or change a setting.",
  function(admin, args)
    local name, value = args[1]:lower(), args[2]
    if name == "add" then
      if not value or not hl.has_right(admin, "rcon") and admin ~= 0 then
        return reply(admin, "no_access")
      end
      local flags = hl.cvar_flags(value:lower())
      if not flags then return reply(admin, "no_cvar", value) end
      hl.set_cvar_flags(value:lower(), bit.bor(flags, PROTECTED))
      return reply(admin, "now_protected", value)
    end
    local flags = hl.cvar_flags(name)
    if not flags or not name:match("^[%w_%.]+$") then return reply(admin, "no_cvar", name) end
    local protected = bit.band(flags, PROTECTED) ~= 0
    local secrecy = hl.cvar_secrecy(name)
    local needs = secrecy and "rcon" or protected and "cvar_protected"
    if needs and admin ~= 0 and not hl.has_right(admin, needs) then
      return reply(admin, "no_access")
    end
    local hidden = protected or secrecy == "secret"
    if not value then
      return reply(admin, "cvar_is", name, hidden and hl.t(admin, "hidden") or hl.get_cvar(name))
    end
    if value:find("%c") then return reply(admin, "bad_value") end
    hl.set_cvar(name, value)
    local shown = hidden and "***" or value
    hl.log_admin(admin, 'set cvar (name "%s") (value "%s")', name, shown)
    hl.show_activity(admin, "set_cvar", name, shown)
    reply(admin, "cvar_is", name, shown)
  end)

-- Numbers that plugins share by name, in hl.shared.
local function xvar(name, integer)
  command(name, "cvar", 1, "<name> [value]", "Read or change a number that plugins share.",
    function(admin, args)
      local key = args[1]
      if args[2] then
        local n = tonumber(args[2])
        if not n or integer and n % 1 ~= 0 then return reply(admin, "bad_number", args[2]) end
        if type(hl.shared[key]) ~= "number" then return reply(admin, "no_value", key) end
        hl.shared[key] = n
        hl.log_admin(admin, 'set value (name "%s") (value "%s")', key, n)
      end
      if type(hl.shared[key]) ~= "number" then return reply(admin, "no_value", key) end
      reply(admin, "value_is", key, hl.shared[key])
    end)
end
xvar("th_xvar_int", true)
xvar("th_xvar_float", false)

command("th_rcon", "rcon", 1, "<command line>", "Run a server command.", function(admin, args, text)
  local low = text:lower()
  local hidden = low:find("pass", 1, true) or low:find("rcon_", 1, true)
  hl.log_admin(admin, 'server console (cmdline "%s")', hidden and "(hidden)" or text)
  hl.server_command(unpack(args))
  reply(admin, "sent")
end)

command("th_cfg", "config", 1, "<file>", "Run a config file.", function(admin, args)
  local file = args[1]
  if not file:match("^[%w_%-%./]+%.cfg$") or file:find("..", 1, true) or file:find("^/") then
    return reply(admin, "bad_file", file)
  end
  hl.log_admin(admin, 'execute cfg "%s"', file)
  hl.show_activity(admin, "ran_cfg", file)
  hl.server_command("exec", file)
end)

local paused = false
hl.on_map_start(function() paused = false end)

command("th_pause", "cvar", 0, "", "Pause or continue the game.", function(admin)
  paused = not paused
  hl.set_pause(paused)
  hl.log_admin(admin, paused and "pause server" or "unpause server")
  hl.show_activity(admin, paused and "paused" or "unpaused")
end)

-- Players.

command("th_nick", "slay", 2, "<name|#userid> <new name>", "Rename a player.",
  function(admin, args)
    local name = reason_of(args, 2):gsub('[%c"\\]', ""):sub(1, 31):match("^%s*(.-)%s*$")
    if name == "" then return reply(admin, "bad_value") end
    local player = one(admin, args[1])
    if not player then return end
    local old = hl.player_info(player).name
    hl.set_user_info(player, "name", name)
    hl.log_admin(admin, 'change nick of "%s" to "%s"', old, name)
    hl.show_activity(admin, "renamed", old, name)
  end)

command("th_leave", "kick", 1, "<tag> [tag] [tag] [tag]",
  "Put out everybody whose name has none of these.", function(admin, args)
    local found, why = hl.find_target(admin, "@all", { multiple = true, bots = false })
    if not found then return hl.reply(admin, why) end
    local count = 0
    for _, player in ipairs(found) do
      local name = hl.player_info(player).name:lower()
      local keep = player == admin
      for i = 1, math.min(#args, MAX_LEAVE_TAGS) do
        if args[i] ~= "" and name:find(args[i]:lower(), 1, true) then keep = true end
      end
      if not keep then
        hl.kick(player, hl.t(player, "left_out"), admin)
        count = count + 1
      end
    end
    hl.show_activity(admin, "cleared", count)
    reply(admin, "cleared", count)
  end)

-- Writes a long list a few lines in each frame, then its total. The server console and
-- rcon get all of it at once: their answer ends with the command.
local LINES_PER_FRAME = 3

local function list_lines(admin, count, write)
  local userid = admin ~= 0 and hl.userid(admin)
  local at = 0
  local function step()
    if admin ~= 0 then
      if hl.userid(admin) ~= userid then return end
    end
    local upto = admin == 0 and count or math.min(count, at + LINES_PER_FRAME)
    while at < upto do
      at = at + 1
      write(at)
    end
    if at < count then hl.timer(0, step) else reply(admin, "total", count) end
  end
  -- The frame of the command has made the list already.
  if admin == 0 then step() else hl.timer(0, step) end
end

command("th_who", "admin", 0, "", "Who is on the server, with rights.", function(admin)
  reply(admin, "who_head")
  local players, ids = hl.players{ connecting = true }, {}
  for i, player in ipairs(players) do ids[i] = hl.userid(player) end
  list_lines(admin, #players, function(i)
    local info = hl.player_info(players[i])
    if not info or info.userid ~= ids[i] then return end -- who left
    hl.reply(admin, string.format("#%-5d %-31s %-20s %s", info.userid, info.name,
      info.steam_id, table.concat(hl.rights(players[i]), ",")))
  end)
end)

hl.on_client_disconnect(function(player)
  local info = hl.player_info(player)
  if not info or info.bot or info.hltv then return end
  for i = #last, 1, -1 do
    if last[i].ip == info.ip and last[i].steam_id == info.steam_id then table.remove(last, i) end
  end
  table.insert(last, 1, { name = info.name, userid = info.userid, steam_id = info.steam_id,
    ip = info.ip, immune = hl.has_right(player, "immunity") })
  last[MAX_LAST + 1] = nil
end)

command("th_last", "ban", 0, "", "The players who left.", function(admin)
  reply(admin, "last_head")
  local listed = { unpack(last) } -- somebody may leave while it is written
  list_lines(admin, #listed, function(i)
    local gone = listed[i]
    hl.reply(admin, string.format("%-31s %-20s %s", gone.name, gone.steam_id, gone.ip))
  end)
end)

command("th_plugins", "admin", 0, "", "The plugins and their state.", function(admin)
  local list = hl.plugins()
  list_lines(admin, #list, function(i)
    local p = list[i]
    hl.reply(admin, string.format("%-16s %-8s %-8s %s", p.name, p.version or "", p.status,
      p.author or ""))
  end)
end)
