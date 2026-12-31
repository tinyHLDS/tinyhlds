-- Gun game: everyone starts with a pistol. Each kill of an enemy gives the next
-- weapon. A kill with the knife, the last one, wins and starts everyone over.
-- Copy this folder to <game>/addons/th/scripting/.

hl.plugin{ name = "Gun Game", version = "1.0", author = "tinyhlds" }

local LEVELS = {
  "weapon_glock18", "weapon_p228", "weapon_deagle", "weapon_mp5navy",
  "weapon_ak47", "weapon_m4a1", "weapon_awp", "weapon_knife",
}
local level = {}   -- player number -> level, 1 when not set

local function arm(player)
  local weapon = LEVELS[level[player] or 1]
  hl.strip_weapons(player, false)
  hl.give_item(player, "weapon_knife")
  if weapon ~= "weapon_knife" then
    hl.give_item(player, weapon)
    hl.set(player, "infinite_reserve", 1)
  end
end

local function alive(player)
  return hl.classname(player) == "player" and hl.get(player, "deadflag") == 0
end

-- These weapons instead of the usual ones.
hl.on_give_default_items(function(player)
  arm(player)
  return hl.BLOCK
end)

-- No shopping, and no guns lying around.
hl.on_buy_item(function() return hl.BLOCK end)
hl.on_buy_weapon_by_weapon_id(function() return hl.BLOCK, nil end)
hl.on_dead_player_weapons(function() return hl.OVERRIDE, 9 end)

hl.on_post_player_killed(function(victim, killer)
  if killer == victim or hl.classname(killer) ~= "player" then return end
  if hl.get(killer, "player_team") == hl.get(victim, "player_team") then return end
  local new = (level[killer] or 1) + 1
  if new > #LEVELS then
    hl.chat_all("Player " .. killer .. " wins the gun game!")
    hl.log("gungame: player " .. killer .. " wins")
    level = {}
    for player = 1, hl.max_clients() do
      if alive(player) then arm(player) end
    end
    return
  end
  level[killer] = new
  hl.chat(killer, "Level " .. new .. " of " .. #LEVELS)
  if alive(killer) then arm(killer) end
end)

-- A new player in an old slot starts at the bottom.
hl.on_post_client_disconnect(function(player) level[player] = nil end)
