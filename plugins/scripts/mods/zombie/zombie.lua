-- Zombie: everyone starts on the CT side. A few seconds into the round one player
-- turns into a zombie (terrorist side): a lot of health, fast, knife only. A zombie's
-- hit turns a human. The zombies win when no human is left, the humans when no zombie
-- is alive or when the round time runs out.
-- Copy this folder to <game>/addons/th/scripting/.

hl.plugin{ name = "Zombie", version = "1.0", author = "tinyhlds" }

local HEALTH, SPEED, DELAY = 2500, 300, 3
local T, CT = 1, 2

local zombie = {}    -- player number -> true
local chosen = false -- the first zombie of this round is out
local round = 0

local function alive(player)
  return hl.classname(player) == "player" and hl.get(player, "deadflag") == 0
end

local function players(test)
  local list = {}
  for player = 1, hl.max_clients() do
    if alive(player) and test(player) then list[#list + 1] = player end
  end
  return list
end

local function turn(player)
  zombie[player] = true
  hl.set_team(player, "t")
  hl.strip_weapons(player, false)
  hl.give_item(player, "weapon_knife")
  hl.set_health(player, HEALTH)
  hl.set(player, "maxspeed", SPEED)
  hl.set(player, "renderfx", 19)   -- a green glow
  hl.set(player, "rendercolor", 0, 255, 0)
  hl.set(player, "renderamt", 20)
  hl.center_print(player, "You are a zombie!")
end

-- The mod decides who wins, so that a side that is empty for a moment ends nothing.
hl.on_check_win_conditions(function() return hl.BLOCK end)

local function reset()
  round = round + 1
  chosen = false
  for player in pairs(zombie) do
    if hl.classname(player) == "player" then hl.set_team(player, "ct") end
  end
  zombie = {}
end

hl.on_post_round_end(reset)
hl.on_restart_round(reset)

hl.on_post_on_round_freeze_end(function()
  local this = round
  for _, player in ipairs(players(function() return true end)) do
    if hl.get(player, "player_team") == T then hl.set_team(player, "ct") end
    hl.strip_weapons(player, false)
    hl.give_item(player, "weapon_knife")
    hl.give_item(player, "weapon_m4a1")
    hl.set(player, "infinite_reserve", 1)
  end
  hl.timer(DELAY, function()
    local list = players(function() return true end)
    if this ~= round or #list < 2 then return end
    local first = list[math.random(#list)]
    turn(first)
    chosen = true
    hl.chat_all("Player " .. first .. " is the first zombie!")
  end)
end)

hl.on_take_damage(function(victim, inflictor, attacker)
  if zombie[attacker] and not zombie[victim] and alive(victim) then
    turn(victim)
    hl.chat_all("Player " .. victim .. " is now a zombie!")
    return hl.BLOCK, false
  end
end)

-- Zombies keep their speed, and take up no other weapon.
hl.on_post_reset_max_speed(function(player)
  if zombie[player] then hl.set(player, "maxspeed", SPEED) end
end)
hl.on_can_have_player_item(function(player, item)
  if zombie[player] and hl.classname(item) ~= "weapon_knife" then
    return hl.BLOCK, false
  end
end)
hl.on_buy_item(function(player) if zombie[player] then return hl.BLOCK end end)
hl.on_buy_weapon_by_weapon_id(function(player)
  if zombie[player] then return hl.BLOCK, nil end
end)

hl.timer(1, function()
  if not chosen then return end
  local humans = players(function(p) return not zombie[p] end)
  local undead = players(function(p) return zombie[p] end)
  if #humans == 0 or #undead == 0 then
    chosen = false
    hl.end_round(#humans == 0 and "t" or "ct")
  end
end, true)

hl.on_post_client_disconnect(function(player) zombie[player] = nil end)
