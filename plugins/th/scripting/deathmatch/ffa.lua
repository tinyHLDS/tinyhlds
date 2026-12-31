-- CSDM FFA (csdm_ffa): everybody against everybody.
return function(dm)
  local cfg = dm.cfg
  local enabled, radar_disable = false, false

  local function enforce()
    dm.ffa = enabled and dm.active()
    dm.apply()
  end

  cfg.hook("ffa", function(action, t)
    if action == "reload" then enabled, radar_disable = false, false end
    if action ~= "read" then return end
    if t.enabled ~= nil then enabled = dm.bool(t.enabled) end
    if t.radar_disable ~= nil then radar_disable = dm.bool(t.radar_disable) end
  end)

  dm.on("config_loaded", function() hl.timer(4, enforce) end)
  dm.on("state_change", function(on)
    dm.ffa = on and enabled
  end)

  hl.on_message("TextMsg", function(msg)
    if dm.ffa and msg:count() == 5 and msg:get(5) == "#Fire_in_the_hole" then msg:stop() end
  end)
  hl.on_message("SendAudio", function(msg)
    if dm.ffa and msg:get(2) == "%!MRAD_FIREINHOLE" then msg:stop() end
  end)
  hl.on_message("Radar", function(msg)
    if dm.ffa then msg:stop() end
  end)
  hl.on_message("ResetHUD", { after = true, bots = false }, function(msg)
    if dm.active() then hl.client_command(msg.player, dm.ffa and radar_disable and "hideradar" or "drawradar") end
  end)

  local function set(player, value)
    enabled = value
    enforce()
    dm.say(player, "[CSDM] CSDM FFA mode changed to " .. (value and "on" or "off") .. ".")
    hl.log("CSDM FFA " .. dm.yes(value) .. ".")
    cfg.write(player, "ffa", "enabled", value and "1" or "0")
  end
  local function radar(player)
    radar_disable = not radar_disable
    dm.say(player, "[CSDM] CSDM radar for FFA changed to " .. (radar_disable and "disabled" or "scrambled") .. ".")
    cfg.write(player, "ffa", "radar_disable", radar_disable and "1" or "0")
    for _, other in ipairs(hl.players{ bot = false }) do
      hl.client_command(other, dm.ffa and radar_disable and "hideradar" or "drawradar")
    end
  end

  local function menu(player)
    dm.menu(player, "CSDM FFA Settings Menu", {
      dm.item("FFA " .. (enabled and "Enabled" or "Disabled"), function(by)
        if not hl.has_right(by, "map") then return end
        set(by, not enabled)
        menu(by)
      end),
      dm.item("Radar " .. (radar_disable and "Disabled" or "Scrambled"), function(by)
        if not hl.has_right(by, "map") then return end
        radar(by)
        menu(by)
      end),
      dm.item("Back", dm.settings_menu),
    })
  end

  dm.command("csdm_ffa_enable", "map", "Enables FFA Mode", function(player) set(player, true) end)
  dm.command("csdm_ffa_disable", "map", "Disables FFA Mode", function(player) set(player, false) end)
  dm.command("csdm_ffa_ctrl", "map", "FFA Toggling", function(player) set(player, not enabled) end)
  dm.command("csdm_radar_ctrl", "map", "Radar Toggling", radar)
  dm.command("csdm_ffas_menu", "map", "CSDM FFA Settings Menu", menu, { "console" })
  table.insert(dm.setting_items, { text = "CSDM FFA Settings", right = "map", run = menu })
end
