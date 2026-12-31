-- CSDM Stop Respawn (csdm_stop_respawn): an admin steps out of the game and back in.
return function(dm)
  local stopped = {}

  dm.command("amx_respawn", "respawn", "Stop or start your own respawning", function(player)
    local userid = player > 0 and hl.userid(player)
    if not userid then return end
    stopped[userid] = not stopped[userid] or nil
    if stopped[userid] then
      if dm.alive(player) then hl.kill(player, { silent = true }) end
      hl.chat(player, "Stop re-spawning")
    else
      hl.chat(player, "Spawning is re-enable")
      if dm.team(player) and not dm.alive(player) then dm.respawn(player) end
    end
  end, { "console" })

  dm.on("post_death", function(killer, victim)
    return stopped[hl.userid(victim)] or nil
  end)
  dm.on("connect", function(player) stopped[hl.userid(player)] = nil end)
end
