-- CSDM Protection (csdm_protection): a new player cannot be hurt until it moves, shoots
-- or the time is over.
return function(dm)
  local cfg = dm.cfg
  -- IN_ATTACK, IN_FORWARD, IN_BACK, IN_MOVELEFT, IN_MOVERIGHT, IN_ATTACK2
  local ACTS = 1 + 8 + 16 + 512 + 1024 + 2048
  local enabled, glowing, time, colors
  local protected = {} -- player -> token
  local count, token = 0, 0

  local function reset()
    enabled, glowing, time = false, false, 2.0
    colors = { t = { 255, 0, 0, 200 }, ct = { 0, 0, 255, 200 }, ffa = { 0, 255, 0, 200 } }
  end
  reset()

  cfg.hook("protection", function(action, t)
    if action == "reload" then return reset() end
    if action ~= "read" then return end
    if t.enabled ~= nil then enabled = dm.bool(t.enabled) end
    if t.glowing ~= nil then glowing = dm.bool(t.glowing) end
    if t.time then time = tonumber(t.time) or 2.0 end
    for team, color in pairs(colors) do
      local i = 0
      for n in tostring(t["colors" .. team] or ""):gmatch("%d+") do
        i = i + 1
        if i <= 4 then color[i] = tonumber(n) end
      end
    end
  end)

  local function stop(player)
    if not protected[player] then return end
    protected[player] = nil
    count = count - 1
    hl.set(player, "renderfx", 0)
    hl.set(player, "rendercolor", 0, 0, 0)
    hl.set(player, "rendermode", 0)
    hl.set(player, "renderamt", 0)
    hl.set(player, "takedamage", 2)
  end

  dm.on("post_spawn", function(player, info)
    if not enabled then return end
    if hl.get(player, "takedamage") == 0 and not protected[player] then return end
    if not protected[player] then count = count + 1 end
    token = token + 1
    local mine = token
    protected[player] = mine
    if glowing then
      local c = dm.ffa and colors.ffa or colors[info.team]
      hl.set(player, "renderfx", 19) -- kRenderFxGlowShell
      hl.set(player, "rendercolor", c[1], c[2], c[3])
      hl.set(player, "rendermode", 0)
      hl.set(player, "renderamt", c[4])
    end
    hl.set(player, "takedamage", 0)
    hl.timer(time, function()
      if protected[player] == mine then stop(player) end
    end)
  end)

  hl.on_player_pre_think(function(player)
    if count > 0 and protected[player] and bit.band(hl.get(player, "button"), ACTS) ~= 0 then stop(player) end
  end)

  dm.on("post_death", function(killer, victim) stop(victim) end)
  dm.on("disconnect", function(player)
    if protected[player] then count, protected[player] = count - 1, nil end
  end)
  dm.on("map_start", function() protected, count = {}, 0 end)
  dm.on("state_change", function(on)
    if not on then
      for player in pairs(protected) do stop(player) end
    end
  end)

  local function menu(player)
    dm.menu(player, "CSDM Protection Settings Menu", {
      dm.item("Spawn Protection " .. (enabled and "Enabled" or "Disabled"), function(by)
        if not hl.has_right(by, "map") then return end
        enabled = not enabled
        dm.say(by, "[CSDM] CSDM Spawn Protection setting changed to " .. dm.yes(enabled) .. ".")
        menu(by)
        cfg.write(by, "protection", "enabled", enabled and "1" or "0")
      end),
      dm.item("Glowing on Spawn " .. (glowing and "Enabled" or "Disabled"), function(by)
        if not hl.has_right(by, "map") then return end
        glowing = not glowing
        dm.say(by, "[CSDM] CSDM Spawn Glowing setting changed to " .. dm.yes(glowing) .. ".")
        menu(by)
        cfg.write(by, "protection", "glowing", glowing and "1" or "0")
      end),
      dm.item("Back", dm.settings_menu),
    })
  end

  dm.command("csdm_prots_menu", "map", "CSDM Protection Settings Menu", menu, { "console" })
  table.insert(dm.setting_items, { text = "CSDM Protection Settings", right = "map", run = menu })
end
