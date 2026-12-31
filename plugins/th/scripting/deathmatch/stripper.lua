-- CSDM Stripper (csdm_stripper): more classes of objects off the map.
return function(dm)
  local cfg = dm.cfg
  local enabled, classes = false, {}

  local function strip()
    if not (enabled and dm.active()) then return end
    for _, class in ipairs(classes) do
      for _, ent in ipairs(hl.find{ class = class }) do hl.remove_entity(ent) end
    end
  end

  cfg.hook("stripper", function(action, t)
    if action == "reload" then enabled, classes = false, {} end
    if action ~= "read" then return end
    if t.enabled ~= nil then enabled = dm.bool(t.enabled) end
    for _, class in ipairs(t.classes or {}) do
      if #classes < 100 and class ~= "hostage_entity" and class ~= "player" then
        classes[#classes + 1] = class
      end
    end
  end)

  dm.on("config_loaded", function() hl.timer(2, strip) end)
  dm.on("state_change", function(on)
    if on then hl.timer(2, strip) end
  end)

  local function toggle(player)
    enabled = not enabled
    dm.say(player, "CSDM removig extra entities from maps " .. dm.yes(enabled) .. ".")
    dm.say(player, "CSDM - changing this setting will affect the game after changelevel command")
    cfg.write(player, "stripper", "enabled", enabled and "1" or "0")
    strip()
  end

  dm.command("stripper_ctrl", "map", "Stripping extra objectives Toggling", toggle)
  table.insert(dm.setting_items, {
    text = function() return "Strip Extra Objectives " .. (enabled and "Enabled" or "Disabled") end,
    right = "map",
    run = function(player)
      toggle(player)
      dm.settings_menu(player)
    end,
  })
end
