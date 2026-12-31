-- CSDM Misc (csdm_misc): objectives off the map, no buying, ammo refill, the radio at a
-- spawn and the parts of the HUD that have no use.
return function(dm)
  local cfg = dm.cfg
  local o -- [misc]

  local function reset()
    o = { a = false, b = false, c = false, d = false, block_buy = true, ammo_refill = true,
      radio = false, hide_money = false, hide_timer = false }
  end
  reset()

  local CLASSES = {
    a = { "func_vip_safetyzone", "info_vip_start" },
    b = { "func_buyzone" },
    c = { "func_hostage_rescue", "info_hostage_rescue", "hostage_entity" },
    d = { "func_bomb_target", "info_bomb_target" },
  }

  local function strip_maps()
    if not dm.active() then return end
    for letter, classes in pairs(CLASSES) do
      if o[letter] then
        for _, class in ipairs(classes) do
          for _, ent in ipairs(hl.find{ class = class }) do hl.remove_entity(ent) end
        end
      end
    end
  end

  cfg.hook("misc", function(action, t)
    if action == "reload" then return reset() end
    if action ~= "read" then return end
    if t.remove_objectives then
      local value = tostring(t.remove_objectives):lower()
      for _, letter in ipairs{ "a", "b", "c", "d" } do o[letter] = value:find(letter, 1, true) ~= nil end
    end
    for key, name in pairs{ block_buy = "block_buy", ammo_refill = "ammo_refill",
      spawn_radio_msg = "radio", hide_money = "hide_money", hide_timer = "hide_timer" } do
      if t[key] ~= nil then o[name] = dm.bool(t[key]) end
    end
  end)

  dm.on("config_loaded", function() hl.timer(2, strip_maps) end)

  -----------------------------------------------------------------------------------------
  -- Buying

  local BLOCKED = {}
  for word in ([[buy buyammo1 buyammo2 buyequip cl_autobuy cl_rebuy cl_setautobuy cl_setrebuy
    usp glock deagle p228 elites fn57 m3 xm1014 mp5 tmp p90 mac10 ump45 ak47 galil famas sg552
    m4a1 aug scout awp g3sg1 sg550 m249 vest vesthelm flash hegren sgren defuser nvgs shield
    primammo secammo km45 9x19mm nighthawk 228compact fiveseven 12gauge autoshotgun smg mp c90
    cv47 defender clarion krieg552 bullpup magnum d3au1 krieg550]]):gmatch("%S+") do
    BLOCKED[word] = true
  end

  dm.on("command", function(player, word)
    return o.block_buy and BLOCKED[word] or nil
  end)

  -- Bots buy without commands.
  hl.on_has_restrict_item(function(player, item, kind)
    if dm.active() and o.block_buy and item ~= 0 and kind == 0 then return hl.BLOCK, true end
  end)

  -----------------------------------------------------------------------------------------
  -- Ammo refill: the weapon taken in hand has all the ammo it can.

  local refills = {} -- player -> the weapon taken in hand, while its refill waits
  local function refill(player)
    local id = refills[player]
    refills[player] = nil
    if not id or not dm.team(player) then return false end
    local info = hl.weapon_info(id)
    local weapon = info and dm.weapons and dm.weapons[info.class]
    if not weapon or (weapon[1] ~= 1 and weapon[1] ~= 2) then return false end
    if hl.get(player, "ammo_" .. weapon[3]:lower()) >= weapon[2] then return false end
    hl.set_ammo(player, weapon[3], weapon[2])
  end

  hl.on_message("CurWeapon", function(msg)
    if not (dm.active() and o.ammo_refill) or msg:get(1) ~= 1 then return end
    local player = msg.player
    local waits = refills[player]
    refills[player] = msg:get(2)
    if not waits then dm.later(function() return refill(player) end) end
  end)

  dm.on("post_spawn", function(player, info)
    if o.radio and not info.bot then
      hl.client_command(player, "spk", info.team == "t" and "radio/letsgo" or "radio/locknload")
    end
  end)

  -----------------------------------------------------------------------------------------
  -- The HUD

  local function hidden()
    local flags = 0
    if o.block_buy and o.hide_money then flags = bit.bor(flags, 32) end
    if o.a and o.c and o.d and o.hide_timer then flags = bit.bor(flags, 16) end
    return flags
  end

  hl.on_message("HideWeapon", function(msg)
    if dm.active() and hidden() ~= 0 then msg:set(1, bit.bor(msg:get(1), hidden())) end
  end)

  hl.on_message("ResetHUD", { after = true, bots = false }, function(msg)
    if dm.active() and hidden() ~= 0 then hl.send_message(msg.player, "HideWeapon", { hidden() }) end
  end)

  hl.on_message("Money", function(msg)
    if dm.active() and o.hide_money and o.block_buy then msg:stop() end
  end)

  hl.on_message("RoundTime", function(msg)
    if dm.active() and o.hide_timer and o.a and o.c and o.d then msg:stop() end
  end)

  hl.on_message("StatusIcon", function(msg)
    if dm.active() and o.b and msg:get(2) == "buyzone" then msg:stop() end
  end)

  hl.on_message("HudTextArgs", function(msg)
    if dm.active() and (o.b or o.block_buy) and msg:get(1) == "#Hint_press_buy_" then msg:stop() end
  end)

  -----------------------------------------------------------------------------------------

  dm.command("csdm_pvlist", "map", "Lists the players' flags", function(player)
    for _, other in ipairs(hl.players()) do
      hl.reply(player, string.format("[CSDM] Player %d flags: %d deadflags: %d", other,
        hl.get(other, "flags"), hl.get(other, "deadflag")))
    end
  end)

  local function objectives()
    local out = ""
    for _, letter in ipairs{ "a", "b", "c", "d" } do
      if o[letter] then out = out .. letter end
    end
    return out
  end

  -- label, key in o, what the chat says, key in the file
  local OPTIONS = {
    { "Strip Objectives for as_ maps", "a", "CSDM removig objectives for as_ maps %s." },
    { "Strip Buyzones from maps", "b", "CSDM removig buyzones from maps %s." },
    { "Strip Objectives for cs_ maps", "c", "CSDM removig objectives for cs_ maps %s." },
    { "Strip Objectives for de_ maps", "d", "CSDM removig objectives for de_ maps %s." },
    { "Block Buy", "block_buy", "CSDM block buy %s.", "block_buy" },
    { "Ammo Refill", "ammo_refill", "CSDM ammo refill %s.", "ammo_refill" },
    { "Radio Message at Respawn", "radio", "CSDM radio message at respawn %s.", "spawn_radio_msg" },
    { "Hide Money", "hide_money", "CSDM hide money %s.", "hide_money" },
    { "Hide Timer", "hide_timer", "CSDM hide timer %s.", "hide_timer" },
  }

  local function menu(player, page)
    local items = {}
    for i, option in ipairs(OPTIONS) do
      local label, key, said, kept = unpack(option)
      items[i] = dm.item(label .. (o[key] and " Enabled" or " Disabled"), function(by)
        if not hl.has_right(by, "map") then return end
        o[key] = not o[key]
        dm.say(by, said:format(dm.yes(o[key])))
        hl.log(said:format(dm.yes(o[key])))
        menu(by, i > 7 and 2 or 1)
        if kept then
          cfg.write(by, "misc", kept, o[key] and "1" or "0")
        else
          cfg.write(by, "misc", "remove_objectives", objectives())
          strip_maps()
        end
      end)
    end
    items[#items + 1] = dm.item("Back", dm.settings_menu)
    hl.menu{ title = "CSDM Misc Settings Menu", items = items }:show(player, nil, page)
  end

  dm.command("csdm_miscs_menu", "map", "CSDM Misc Settings Menu", function(player) menu(player) end,
    { "console" })
  table.insert(dm.setting_items, { text = "CSDM Misc Settings", right = "map", run = menu })
  dm.on("state_change", function(on)
    if on then hl.timer(2, strip_maps) end
  end)
end
