-- Shows players their numbers: after a death and a round, and on request in the chat.

hl.plugin{ name = "Player statistics", version = "1.0", author = "th" }

local cfg = hl.config{
  mode = { default = "hud", help = "The summary after a death and a round: hud, chat or off." },
  rank_bots = { default = false, help = "Count bots in the ranks." },
  rank_by = { default = "steamid", help = "Rank players by steamid, name or ip." },
}

local mode = hl.cvar{ name = "th_statsx_mode", default = cfg.mode,
  help = "The summary after a death and a round: hud, chat or off." }
local stats = hl.stats{ key = cfg.rank_by, bots = cfg.rank_bots }

local TOP = 15
local quiet = {} -- userids that turned the summary off
local killers = {} -- by userid of the victim

local function name_of(player)
  local info = hl.player_info(player)
  return info and info.name or "?"
end

local function accuracy(c) return c.shots > 0 and math.floor(100 * c.hits / c.shots) or 0 end

-- One line for each other player this one hit or was hit by since the spawn.
local function lines(player, which, title)
  local out = {}
  for other = 1, hl.max_clients() do
    local c = other ~= player and hl.userid(other) and stats[which](player, other)
    if c and (c.hits > 0 or c.damage > 0) then
      local weapon = c.weapon and stats.weapon(c.weapon)
      out[#out + 1] = string.format("%s - %d dmg, %d hit%s", name_of(other), c.damage, c.hits,
        weapon and ", " .. weapon.log_name or "")
    end
  end
  if #out > 0 then table.insert(out, 1, hl.t(player, title)) end
  return out
end

local function summary(player)
  local out = lines(player, "victim", "gave")
  for _, line in ipairs(lines(player, "attacker", "took")) do out[#out + 1] = line end
  return out
end

local function show_summary(player, anyway)
  local how = mode:get():lower()
  if not anyway and (how == "off" or quiet[hl.userid(player)] or hl.player_info(player).bot) then
    return
  end
  local out = summary(player)
  if #out == 0 then
    if anyway then hl.say_t(player, "nothing") end
    return
  end
  if how == "chat" or anyway then
    for _, line in ipairs(out) do hl.chat(player, line) end
  else
    hl.hud(player, hl.utf8_cut(table.concat(out, "\n"), 480),
      { slot = "statsx", x = 0.55, y = 0.35, hold = 8, color = { 200, 160, 0 } })
  end
end

stats.on("death", function(killer, victim, weapon)
  local userid = hl.userid(victim)
  if not userid then return end
  if killer ~= victim and hl.userid(killer) then
    local info = stats.weapon(weapon)
    local ax, ay, az = hl.get(killer, "origin")
    local bx, by, bz = hl.get(victim, "origin")
    killers[userid] = { name = name_of(killer), health = hl.get(killer, "health"),
      armor = hl.get(killer, "armorvalue"), weapon = info and info.log_name or "?",
      distance = math.floor(math.sqrt((ax - bx) ^ 2 + (ay - by) ^ 2 + (az - bz) ^ 2) / 40) }
  else
    killers[userid] = nil
  end
  show_summary(victim)
end)

hl.on_post_round_end(function()
  for _, player in ipairs(hl.players{ alive = true, bot = false }) do show_summary(player) end
end)

hl.on_map_start(function() quiet, killers = {}, {} end)

local function report_of(player, c, title)
  return string.format("%s\nKills: %d  Deaths: %d  Headshots: %d  Team kills: %d\n"
    .. "Shots: %d  Hits: %d  Damage: %d  Accuracy: %d%%", title, c.kills, c.deaths,
    c.headshots, c.team_kills, c.shots, c.hits, c.damage, accuracy(c))
end

local function window(player, text, title)
  -- The window reads markup: a name must not bring its own.
  hl.motd(player, (text:gsub("[<>]", "")), title)
end

local function ranked_window(viewer, target)
  local rank = stats.rank(target)
  if not rank then return hl.say_t(viewer, "no_rank") end
  local text = report_of(target, rank.stats,
    string.format("%s: %d / %d", name_of(target), rank.place, stats.ranked()))
  window(viewer, text, hl.t(viewer, "rank_title"))
end

local function say(name, help, run)
  hl.command{ name = name, places = { "chat" }, help = help, run = function(player)
    run(player)
    return true
  end }
end

say("hp", "Who killed you, and what that player had left.", function(player)
  local k = killers[hl.userid(player)]
  if hl.player_info(player).alive or not k then return hl.say_t(player, "no_killer") end
  hl.say_t(player, "killer", k.name, k.health, k.armor, k.weapon, k.distance)
end)

say("me", "Your damage given and taken since the spawn.", function(player)
  show_summary(player, true)
end)

say("rank", "Your place among all players.", function(player)
  local rank = stats.rank(player)
  if not rank then return hl.say_t(player, "no_rank") end
  hl.say_t(player, "rank", rank.place, stats.ranked(), rank.stats.kills, rank.stats.deaths)
end)

say("rankstats", "Your saved numbers.", function(player) ranked_window(player, player) end)

say("top15", "The best players.", function(player)
  local out = { "#  name - kills/deaths/headshots" }
  for _, r in ipairs(stats.top(TOP)) do
    out[#out + 1] = string.format("%d. %s - %d/%d/%d", r.place, r.name, r.stats.kills,
      r.stats.deaths, r.stats.headshots)
  end
  window(player, table.concat(out, "\n"), hl.t(player, "top_title"))
end)

say("stats", "The saved numbers of another player.", function(player)
  hl.player_menu{ title = hl.t(player, "whose"), players = {},
    on_select = function(by, target) ranked_window(by, target) end }:show(player, 30)
end)

say("statsme", "Your numbers of this map, by weapon.", function(player)
  local all = stats.get(player, "map")
  if not all then return hl.say_t(player, "nothing") end
  local out = { report_of(player, all, name_of(player)), "" }
  for id = 1, 30 do
    local c = stats.get(player, "map", id)
    local weapon = stats.weapon(id)
    if c and weapon and (c.shots > 0 or c.kills > 0 or c.hits > 0) then
      out[#out + 1] = string.format("%s: %d kills, %d/%d hits, %d damage", weapon.log_name,
        c.kills, c.hits, c.shots, c.damage)
    end
  end
  window(player, table.concat(out, "\n"), hl.t(player, "me_title"))
end)

say("report", "Tell your team your weapon, health and armor.", function(player)
  local info = hl.player_info(player)
  if not info.alive then return hl.say_t(player, "dead") end
  local active = hl.get(player, "active_item")
  local weapon = "-"
  if active and active ~= 0 then weapon = hl.classname(active):gsub("^weapon_", "") end
  -- The words are the server's own, and the name is only printed, never run.
  hl.chat_team(info.team, string.format("%s: %s, %d health, %d armor", info.name, weapon,
    hl.get(player, "health"), hl.get(player, "armorvalue")))
end)

say("score", "The rounds each team has won.", function(player)
  hl.say_t(player, "score", hl.rules_get("ct_wins"), hl.rules_get("t_wins"))
end)

say("switch", "Turn the summary after a death on or off for you.", function(player)
  local userid = hl.userid(player)
  quiet[userid] = not quiet[userid] or nil
  hl.say_t(player, quiet[userid] and "off" or "on")
end)

say("hudtest", "Show where the summary appears.", function(player)
  hl.hud(player, hl.t(player, "gave") .. "\nexample - 100 dmg, 3 hit, ak47",
    { slot = "statsx", x = 0.55, y = 0.35, hold = 8, color = { 200, 160, 0 } })
end)
