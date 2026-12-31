-- Who is an admin: entries added in the game, entries of a database, and whether a
-- player without an entry may stay. The entries of configs/admins.toml work without this.

hl.plugin{ name = "Admin base", version = "1.0", author = "th" }

local cfg = hl.config{
  show_activity = { default = "", choices = { "", "name", "anonymous", "off" },
    help = "How actions of admins are shown; empty: show_activity of th.toml." },
  mode = { default = 1, min = 1, max = 2,
    help = "2: a player without the right 'join' is kicked." },
  database = { default = "", help = "A database of databases.toml with admins; empty: none." },
  database_table = { default = "admins",
    help = "Its table: steam_id, ip, player_name, password, can." },
}

local mode = hl.cvar{ name = "th_mode", default = cfg.mode, min = 1, max = 2, protected = true,
  help = "2: a player without the right 'join' is kicked." }
hl.cvar{ name = "th_show_activity", default = cfg.show_activity, protected = true,
  help = "name, anonymous, off, or empty for th.toml." }

local added = hl.store("th_admins")
local db = cfg.database ~= "" and hl.database(cfg.database) or nil
if db and not cfg.database_table:match("^[%w_]+$") then
  hl.log_error("admin: database_table is a name of letters, digits and _; no database is read")
  db = nil
end

local KINDS = { steam_id = true, ip = true, player_name = true, tag = true }
local MAX_ADDED = 512

local function reply(player, key, ...) hl.reply(player, hl.t(player, key, ...)) end

local function apply()
  hl.clear_admins()
  for _, key in ipairs(added:keys()) do
    local entry = hl.json.decode(added:get(key) or "")
    local ok, why = pcall(hl.add_admin, entry)
    if not ok then hl.log_error("admin: the stored entry " .. key .. ": " .. tostring(why)) end
  end
end

local function load_database(by)
  if not db then
    if by then reply(by, "no_database") end
    return
  end
  local sql = "select steam_id, ip, player_name, password, can from " .. cfg.database_table
  db:query(sql, function(result, err)
    if not result then return hl.log_error("admin: " .. tostring(err)) end
    local list = {}
    for _, row in ipairs(result.rows) do
      local can = {}
      for right in (row.can or ""):gmatch("[^,%s]+") do can[#can + 1] = right end
      list[#list + 1] = { steam_id = row.steam_id, ip = row.ip, player_name = row.player_name,
        password = row.password, can = can }
    end
    local ok, why = pcall(hl.set_admin_source, list, { with_file = true })
    if not ok then return hl.log_error("admin: " .. tostring(why)) end
    hl.log("admins from the database: " .. #list)
    if by then reply(by, "database_loaded", #list) end
  end)
end

hl.on_configs_loaded(function()
  apply()
  load_database()
end)

-- A SteamID, or an address with or without the length of its network. Such a text is never
-- looked up among the players: a player can take it as his name.
local function literal(who)
  if who:match("^STEAM_%d+:%d+:%d+$") or who:match("^VALVE_%d+:%d+:%d+$") then
    return "steam_id"
  end
  local address = who:match("^(.-)/%d+$") or who
  if address:match("^%d+%.%d+%.%d+%.%d+$") then return "ip" end
end

-- th_addadmin <name|#userid|SteamID|address> <rights,...> [password] [kind]
hl.command{ name = "th_addadmin", right = "rcon", args_min = 2,
  usage = "<name|#userid|SteamID|address> <right,right> [password] [steam_id|ip|player_name|tag]",
  help = "Add an admin and keep it.",
  run = function(admin, args)
    local who, list, password, kind = args[1], args[2], args[3], args[4]
    local typed = literal(who)
    kind = kind or typed or "player_name"
    if not KINDS[kind] then return reply(admin, "bad_kind") or true end
    -- A connected player stands for its id, address or full name.
    local found = not typed and kind ~= "tag" and hl.find_target(admin, who, { ignore_immunity = true })
    if found then
      local info = hl.player_info(found[1])
      if kind == "steam_id" then who = info.steam_id
      elseif kind == "ip" then who = info.ip
      else who = info.name end
    end
    local can = {}
    for right in list:gmatch("[^,%s]+") do can[#can + 1] = right end
    local entry = { [kind] = who, can = can }
    if password and password ~= "" then entry.password = "sha256:" .. hl.hash("sha256", password) end
    local key = kind .. ":" .. who
    if not added:get(key) and #added:keys() >= MAX_ADDED then return reply(admin, "full") or true end
    local ok, why = pcall(hl.add_admin, entry)
    if not ok then
      reply(admin, "refused", (tostring(why):gsub("^.-:%d+: ", "")))
      return true
    end
    added:set(key, hl.json.encode(entry), true)
    apply()
    hl.log_admin(admin, 'add admin "%s" (%s) rights "%s"', who, kind, list)
    reply(admin, "added", who)
    return true
  end }

hl.command{ name = "th_removeadmin", right = "rcon", args_min = 1,
  usage = "<SteamID|address|name|tag>", help = "Remove an admin that th_addadmin added.",
  run = function(admin, args)
    local found = false
    for kind in pairs(KINDS) do
      local key = kind .. ":" .. args[1]
      if added:get(key) then
        added:remove(key)
        found = true
      end
    end
    if not found then return reply(admin, "not_added") or true end
    apply()
    hl.log_admin(admin, 'remove admin "%s"', args[1])
    reply(admin, "removed", args[1])
    return true
  end }

hl.command{ name = "th_reloadadmins", right = "config", help = "Read the admins again.",
  run = function(admin)
    hl.server_command("th", "reload", "configs")
    apply()
    load_database()
    hl.log_admin(admin, "reload admins")
    reply(admin, "reloaded")
    return true
  end }

hl.command{ name = "th_sqladmins", right = "rcon", help = "Read the admins of the database.",
  run = function(admin)
    load_database(admin)
    return true
  end }

-- Mode 2. A player who may act on the server is never put out.
local KEEP = { "join", "slots", "immunity", "kick", "ban", "rcon", "config" }

hl.on_post_client_put_in_server(function(player)
  if mode:number() ~= 2 then return end
  local info = hl.player_info(player)
  if not info or info.bot or info.hltv then return end
  local userid = info.userid
  hl.timer(0, function()
    local now = hl.player_info(player)
    if not now or now.userid ~= userid then return end
    for _, right in ipairs(KEEP) do
      if hl.has_right(player, right) then return end
    end
    hl.kick(player, hl.t(player, "not_listed"))
  end)
end)
