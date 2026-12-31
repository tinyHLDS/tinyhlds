-- Writes what each weapon of a player did into the server log, in the lines that log
-- analysers read, when the player leaves and when the map ends.

hl.plugin{ name = "Statistics log", version = "1.0", author = "th" }

local stats = hl.stats()
local TEAMS = { t = "TERRORIST", ct = "CT", spectator = "SPECTATOR" }
local logged = {} -- userids done on this map

local function write(player)
  local userid = hl.userid(player)
  local info = userid and hl.player_info(player)
  if not info or info.bot or logged[userid] then return end
  logged[userid] = true
  local who = string.format('"%s<%d><%s><%s>"', (info.name:gsub('[%c"]', "")), userid,
    info.steam_id, TEAMS[info.team] or "")
  for id = 1, 30 do
    local c = stats.get(player, "map", id)
    local weapon = stats.weapon(id)
    if c and weapon and c.shots + c.hits + c.kills + c.deaths > 0 then
      hl.log_message(string.format('%s triggered "weaponstats" (weapon "%s") (shots "%d") '
        .. '(hits "%d") (kills "%d") (headshots "%d") (tks "%d") (damage "%d") (deaths "%d")',
        who, weapon.log_name, c.shots, c.hits, c.kills, c.headshots, c.team_kills, c.damage,
        c.deaths))
      local b = c.body
      hl.log_message(string.format('%s triggered "weaponstats2" (weapon "%s") (head "%d") '
        .. '(chest "%d") (stomach "%d") (leftarm "%d") (rightarm "%d") (leftleg "%d") '
        .. '(rightleg "%d")', who, weapon.log_name, b.head, b.chest, b.stomach, b.left_arm,
        b.right_arm, b.left_leg, b.right_leg))
    end
  end
end

hl.on_client_disconnect(write)
hl.on_map_end(function()
  for _, player in ipairs(hl.players{ bot = false }) do write(player) end
end)
hl.on_map_start(function() logged = {} end)
