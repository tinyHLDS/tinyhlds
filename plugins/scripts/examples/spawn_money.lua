-- Rich start: a player who joins, or whose money a restart resets, gets 16000.
-- (There is no action that sets health yet, so this gives money only.)
local RESET, JOIN, INTO_GAME = 2, 3, 12

hl.on_add_account(function(player, amount, reward, track)
  if reward == RESET or reward == JOIN or reward == INTO_GAME then
    hl.set_arg("amount", 16000)
  end
end)

hl.on_post_player_spawn(function(player)
  hl.log("spawn_money: player " .. player .. " spawned")
end)
