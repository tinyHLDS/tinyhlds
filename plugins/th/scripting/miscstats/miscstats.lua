-- Calls out what happens in a round: several kills, streaks, special kills, the bomb and
-- the last players, with the announcer's voice for some of them.

hl.plugin{ name = "Round announcements", version = "1.0", author = "th" }

-- The key, whether it is on at first, and what it is.
local FEATURES = {
  { "multikill", "Several kills in a short time, in words." },
  { "multikillsound", "Several kills in a short time, by voice." },
  { "killstreak", "Kills without a death, in words." },
  { "killstreaksound", "Kills without a death, by voice." },
  { "headshot", "A kill by a shot in the head, told to both." },
  { "headshotsound", "The sound of a kill by a shot in the head." },
  { "knifekill", "A kill with the knife." },
  { "grenadekill", "A kill with a grenade." },
  { "grenadesuicide", "A death by one's own grenade." },
  { "teamkill", "A kill of a team mate." },
  { "firstblood", "The first kill of a round." },
  { "bomb", "Planting, defusing and the explosion of the bomb." },
  { "bombcountdown", "The last seconds of the bomb, by voice." },
  { "roundcounter", "The number of the round at its start." },
  { "lastman", "The last player of a team, and how many enemies are left." },
}

local defaults = {}
-- The announcer's "warning" at each streak and run of kills is off until asked for.
local OFF = { multikillsound = true, killstreaksound = true }
for _, f in ipairs(FEATURES) do defaults[f[1]] = { default = not OFF[f[1]], help = f[2] } end
local cfg = hl.config(defaults)

local on = {}
for _, f in ipairs(FEATURES) do
  local cvar = hl.cvar{ name = "th_stats_" .. f[1], default = cfg[f[1]] and 1 or 0, min = 0,
    max = 1, help = f[2] }
  on[f[1]] = function() return cvar:number() ~= 0 end
end

local stats = hl.stats()
local store = hl.store("th_miscstats")

local function id_of(player)
  local info = hl.player_info(player)
  local id = info and info.steam_id or ""
  if id:find("^STEAM_%d") or id:find("^VALVE_%d") then return id end
  return info and info.name or ""
end

local muted = {} -- by userid

local function hears(player)
  local userid = hl.userid(player)
  if muted[userid] == nil then muted[userid] = store:get(id_of(player)) == "off" end
  return not muted[userid]
end

local function sound(players, words)
  for _, player in ipairs(players) do
    if hears(player) then hl.client_command(player, "spk", words) end
  end
end

local function humans() return hl.players{ bot = false } end

local function tell(text_key, ...)
  for _, player in ipairs(humans()) do
    hl.hud(player, hl.t(player, text_key, ...),
      { slot = "miscstats", x = -1, y = 0.25, hold = 5, color = { 0, 100, 200 } })
  end
end

local function name_of(player)
  local info = hl.player_info(player)
  return info and info.name or "?"
end

hl.command{ name = "msounds", places = { "chat" }, plain = false,
  help = "Turn the announcer on or off for you.", run = function(player)
    local off = hears(player)
    muted[hl.userid(player)] = off
    local id = id_of(player)
    if id ~= "" then store:set(id, off and "off" or nil) end
    hl.say_t(player, off and "sounds_off" or "sounds_on")
    return true
  end }

local streak, multi = {}, {} -- by userid
local first_done, last_said = false, {}

local function multikill(killer, headshot)
  local userid = hl.userid(killer)
  local m = multi[userid] or { kills = 0, heads = 0 }
  multi[userid] = m
  m.kills, m.heads = m.kills + 1, m.heads + (headshot and 1 or 0)
  local kills = m.kills
  -- Told once, when no other kill has followed for some seconds.
  hl.timer(4 + math.min(kills, 4), function()
    if multi[userid] ~= m or m.kills ~= kills then return end
    multi[userid] = nil
    if kills < 2 or hl.userid(killer) ~= userid then return end
    local level = math.min(kills, 6)
    if on.multikill() then tell("multi" .. level, name_of(killer), kills, m.heads) end
    if on.multikillsound() then
      local words = { "vox/doop", "vox/doop doop", "vox/warning", "vox/warning warning",
        "vox/bizwarn warning" }
      sound(humans(), words[level - 1])
    end
  end)
end

local function alive(team) return hl.players{ alive = true, team = team } end

local function check_last()
  -- A round that never ends has no last player.
  if not on.lastman() or hl.cvar_bool("mp_round_infinite") then return end
  local t, ct = alive("t"), alive("ct")
  for team, sides in pairs({ t = { t, ct }, ct = { ct, t } }) do
    local own, enemies = sides[1], sides[2]
    if #own == 1 and #enemies > 0 and not last_said[team] then
      last_said[team] = true
      if not hl.player_info(own[1]).bot then
        hl.center_t(own[1], "last_man", #enemies)
      end
    end
  end
end

stats.on("death", function(killer, victim, weapon, hitplace, team_kill)
  local dead = hl.userid(victim)
  if dead then streak[dead], multi[dead] = nil, nil end
  if #humans() == 0 then return end -- nobody to tell
  local weapon_name = (stats.weapon(weapon) or {}).log_name
  if killer == victim or not hl.userid(killer) then
    if weapon_name == "grenade" and killer == victim and on.grenadesuicide() then
      tell("grenade_suicide", name_of(victim))
    end
  elseif team_kill then
    if on.teamkill() then tell("team_kill", name_of(killer), name_of(victim)) end
  else
    local head = hitplace == 1
    local userid = hl.userid(killer)
    streak[userid] = (streak[userid] or 0) + 1
    local n = streak[userid]
    if n >= 3 and n % 2 == 1 then
      if on.killstreak() then tell("streak", name_of(killer), n) end
      if on.killstreaksound() then
        sound(humans(), "vox/warning _comma " .. (n >= 7 and "bizwarn" or "doop"))
      end
    end
    multikill(killer, head)
    if not first_done then
      first_done = true
      if on.firstblood() then tell("first_blood", name_of(killer)) end
    end
    if head then
      if on.headshot() then
        if not hl.player_info(killer).bot then
          hl.center_t(killer, "you_headshot", name_of(victim))
        end
        if not hl.player_info(victim).bot then
          hl.center_t(victim, "headshot_by", name_of(killer))
        end
      end
      if on.headshotsound() then
        for _, p in ipairs({ killer, victim }) do
          if not hl.player_info(p).bot then sound({ p }, "vox/doop") end
        end
      end
    end
    if weapon_name == "knife" and on.knifekill() then
      tell("knife", name_of(killer), name_of(victim))
    elseif weapon_name == "grenade" and on.grenadekill() then
      tell("grenade", name_of(killer), name_of(victim))
    end
  end
  check_last()
end)

local countdown

local function stop_countdown()
  if countdown then
    hl.cancel_timer(countdown)
    countdown = nil
  end
end

local SPOKEN = { [30] = "thirty seconds", [20] = "twenty seconds", [10] = "ten seconds",
  [5] = "five", [4] = "four", [3] = "three", [2] = "two", [1] = "one" }

stats.on("planting", function(player)
  if on.bomb() then tell("planting", name_of(player)) end
end)
stats.on("planted", function(player)
  if on.bomb() then tell("planted", name_of(player)) end
  stop_countdown()
  local left = math.floor(hl.cvar_number("mp_c4timer"))
  countdown = hl.timer(1, function()
    left = left - 1
    if left <= 0 then return stop_countdown() end
    if on.bombcountdown() and SPOKEN[left] then sound(humans(), "vox/" .. SPOKEN[left]) end
  end, true)
end)
stats.on("exploded", function(player)
  stop_countdown()
  if on.bomb() then tell("exploded", name_of(player)) end
end)
stats.on("defusing", function(player)
  if on.bomb() then tell("defusing", name_of(player)) end
end)
stats.on("defused", function(player)
  stop_countdown()
  if on.bomb() then tell("defused", name_of(player)) end
end)

local function new_round()
  stop_countdown()
  streak = on.killstreak() and streak or {}
  multi, first_done, last_said = {}, false, {}
end

hl.on_post_restart_round(function()
  new_round()
  local round = hl.rules_get("total_rounds_played") + 1
  if on.roundcounter() then
    tell("round", round)
    sound(humans(), "vox/doop")
  end
end)

hl.on_map_start(function()
  countdown = nil
  muted, streak = {}, {}
  new_round()
end)
