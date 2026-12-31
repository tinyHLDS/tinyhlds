-- CSDM Ticketing (csdm_tickets): each team, or each player, has so many respawns a round.
return function(dm)
  local cfg = dm.cfg
  local MAX = 500
  local enabled, show, count, per_player = false, 1, 0, false
  local teams, players = { t = 0, ct = 0 }, {}

  local function say_respawn() dm.settings.say_respawn = not (enabled and count > 0) end

  local function reset()
    teams, players = { t = 0, ct = 0 }, {}
  end

  cfg.hook("ticketing", function(action, t)
    if action == "applied" then return say_respawn() end
    if action ~= "read" then return end
    if t.tickets then count = tonumber(t.tickets) or 0 end
    if t.enabled ~= nil then enabled = dm.bool(t.enabled) end
    if t.ticketing_player ~= nil then per_player = dm.bool(t.ticketing_player) end
    -- The original reads show_status, and its file and menu say show_state: so here too.
    if t.show_status then show = tonumber(t.show_status) or 0 end
  end)

  local function hud(player, text, hold)
    hl.hud(player, text, { x = 0.0, y = 0.12, color = { 255, 255, 255 }, hold = hold, fadein = 0.1,
      fadeout = 0.1, channel = 4 })
  end

  local function view(player)
    if not per_player then
      local t, ct = math.max(0, count - teams.t), math.max(0, count - teams.ct)
      if show == 1 then
        hud(0, "Round Tickets remaining - \nTerrorists Tickets: " .. t .. "\nCounter-Terrorist Tickets: " .. ct, 240)
      elseif show == 2 then
        hl.chat_all(string.format("Round Tickets remaining - Terrorists: %d, Counter-Terrorist: %d", t, ct))
      end
    elseif player ~= 0 then
      local userid = hl.userid(player)
      hl.timer(3, function()
        if hl.userid(player) ~= userid then return end
        local left = math.max(0, count - (players[userid] or 0))
        if show == 1 then
          hud(player, "Round Tickets remaining for You: " .. left, 12)
        elseif show == 2 then
          hl.chat(player, "Round Tickets remaining for You: " .. left)
        end
      end)
    end
  end

  dm.on("post_death", function(killer, victim)
    if not enabled then return end
    if per_player then
      local userid = hl.userid(victim)
      if (players[userid] or 0) >= count then return true end
      players[userid] = (players[userid] or 0) + 1
    else
      local team = dm.team(victim)
      if teams[team] >= count then return true end
      teams[team] = teams[team] + 1
    end
    if show ~= 0 then view(victim) end
  end)

  dm.on("block_spawn", function(player)
    if not enabled then return end
    if per_player then
      if (players[hl.userid(player)] or 0) >= count then return true end
    elseif teams[dm.team(player)] >= count then
      return true
    end
    if show ~= 0 then view(player) end
  end)

  dm.on("round_restart", reset)
  hl.on_message("SendAudio", function(msg)
    local audio = msg:get(2)
    if audio == "%!MRAD_terwin" or audio == "%!MRAD_ctwin" or audio == "%!MRAD_rounddraw" then reset() end
  end)
  -- A player who joins while others already count has none left.
  dm.on("connect", function(player)
    if per_player and next(players) then players[hl.userid(player)] = count end
  end)
  dm.on("disconnect", function(player) players[hl.userid(player) or 0] = nil end)

  local function set_count(player, value)
    if value > 0 and value <= MAX then
      count = value
      local text = string.format("[CSDM] There is currently setuped %d tickets for a %s/round.", value,
        per_player and "player" or "team")
      hl.reply(player, text)
      if player > 0 then hl.chat(player, text) end
    end
    say_respawn()
    cfg.write(player, "ticketing", "tickets", tostring(value))
  end

  local menu, numbers

  numbers = function(player)
    local function step(by, up)
      if not hl.has_right(by, "map") then return end
      local n = count
      if up then
        if n >= 100 and n < MAX then n = math.min(MAX, n + 10) end
        if n >= 40 and n < 100 then n = n + 5 end
        if n >= 20 and n < 40 then n = n + 2 end
        if n < 20 then n = n + 1 end
      else
        if n > 0 and n <= 20 then n = n - 1 end
        if n > 20 and n <= 40 then n = n - 2 end
        if n > 40 and n <= 100 then n = n - 5 end
        if n > 100 and n <= MAX then n = n - 10 end
      end
      count = n
      set_count(by, n)
      numbers(by)
    end
    dm.menu(player, "CSDM: Number of Tickets Menu", {
      dm.item(count >= MAX and "Increase number of tickets - limit reached" or "Increase number of tickets",
        function(by) step(by, true) end, count < MAX),
      dm.item(count <= 0 and "Decrease number of tickets - limit reached" or "Decrease number of tickets",
        function(by) step(by, false) end, count > 0),
      dm.item("Back", function(by) menu(by) end),
    })
  end

  menu = function(player)
    local state = show == 0 and "Show ticketing status - Disabled"
      or show == 1 and "Show ticketing status as HUD - Enabled" or "Show ticketing status as chat - Enabled"
    local function item(text, run)
      return dm.item(text, function(by)
        if not hl.has_right(by, "map") then return end
        run(by)
      end)
    end
    dm.menu(player, "CSDM Tickets Settings Menu", {
      item("Team ticketing " .. (enabled and "Enabled" or "Disabled"), function(by)
        enabled = not enabled
        dm.say(by, "CSDM ticketing " .. dm.yes(enabled) .. ".")
        if enabled then
          dm.say(by, string.format("Write in console >csdm_tickets_nr nr< to change the current available %d tickets for team /round", count))
        end
        say_respawn()
        cfg.write(by, "ticketing", "enabled", enabled and "1" or "0")
        menu(by)
      end),
      item(state, function(by)
        show = (show + 1) % 3
        dm.say(by, show == 1 and "CSDM show ticketing state as HUD enabled."
          or show == 2 and "CSDM show ticketing state as chat enabled." or "CSDM show ticketing state disabled.")
        cfg.write(by, "ticketing", "show_state", tostring(show))
        menu(by)
      end),
      item("Change number of tickets", numbers),
      item("Ticketing counts for " .. (per_player and "players" or "teams"), function(by)
        per_player = not per_player
        dm.say(by, "CSDM ticketing - " .. (per_player and "players." or "teams."))
        cfg.write(by, "ticketing", "ticketing_player", per_player and "1" or "0")
        reset()
        menu(by)
      end),
      item("Back", dm.settings_menu),
    })
  end

  dm.command("csdm_tickets_nr", "map", "Setup the number of tickets", function(player, args)
    set_count(player, math.floor(tonumber(args[1]) or 0))
  end)
  dm.command("csdm_tickets_menu", "map", "CSDM Tickets Settings Menu", menu, { "console" })
  table.insert(dm.setting_items, { text = "CSDM Tickets Settings", right = "map", run = menu })
end
