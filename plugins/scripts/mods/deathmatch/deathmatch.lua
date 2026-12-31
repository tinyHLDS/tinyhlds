-- Deathmatch: the dead come back after a moment with a random gun, and a round does
-- not end by kills. The round clock still ends it.
--
-- Copy this folder to <game>/addons/th/scripting/. Its settings are then in
-- addons/th/configs/plugins/deathmatch.toml.

hl.plugin{ name = "Deathmatch", version = "1.0", author = "tinyhlds" }

local settings = hl.config{
  delay = { default = 2, min = 0.1, max = 30, help = "Seconds from death to respawn." },
  guns = {
    default = { "weapon_ak47", "weapon_m4a1", "weapon_mp5navy", "weapon_famas", "weapon_awp" },
    help = "A player spawns with one of these. An empty list gives none.",
  },
}

hl.on_check_win_conditions(function() return hl.BLOCK end)

-- The dead drop no gun (9), so the map does not fill up.
hl.on_dead_player_weapons(function() return hl.OVERRIDE, 9 end)

hl.on_post_player_killed(function(victim)
  hl.timer(settings.delay, function()
    -- The player may have left, watch only, or be alive in a new round.
    if hl.classname(victim) ~= "player" or hl.get(victim, "deadflag") == 0 then return end
    local team = hl.get(victim, "player_team")
    if team == 1 or team == 2 then hl.respawn(victim) end
  end)
end)

hl.on_post_give_default_items(function(player)
  local guns = settings.guns
  if #guns > 0 then hl.give_item(player, guns[math.random(#guns)]) end
  hl.set(player, "infinite_reserve", 1)
end)
