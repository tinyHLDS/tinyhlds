-- CSDM Equip (csdm_equip): the gun menus, the auto items, the bots' weapons and the
-- per-team weapon limits.
return function(dm)
  local cfg = dm.cfg
  local MOST = 30
  -- class -> slot, most ammo carried, ammo name
  local WEAPONS = {
    weapon_p228 = { 2, 52, "357SIG" }, weapon_scout = { 1, 90, "762Nato" },
    weapon_hegrenade = { 4, 1, "HEGrenade" }, weapon_xm1014 = { 1, 32, "buckshot" },
    weapon_c4 = { 5, 1, "C4" }, weapon_mac10 = { 1, 100, "45acp" }, weapon_aug = { 1, 90, "556Nato" },
    weapon_smokegrenade = { 4, 1, "SmokeGrenade" }, weapon_elite = { 2, 120, "9mm" },
    weapon_fiveseven = { 2, 100, "57mm" }, weapon_ump45 = { 1, 100, "45acp" },
    weapon_sg550 = { 1, 90, "556Nato" }, weapon_galil = { 1, 90, "556Nato" },
    weapon_famas = { 1, 90, "556Nato" }, weapon_usp = { 2, 100, "45acp" },
    weapon_glock18 = { 2, 120, "9mm" }, weapon_awp = { 1, 30, "338Magnum" },
    weapon_mp5navy = { 1, 120, "9mm" }, weapon_m249 = { 1, 200, "556NatoBox" },
    weapon_m3 = { 1, 32, "buckshot" }, weapon_m4a1 = { 1, 90, "556Nato" },
    weapon_tmp = { 1, 120, "9mm" }, weapon_g3sg1 = { 1, 90, "762Nato" },
    weapon_flashbang = { 4, 2, "Flashbang" }, weapon_deagle = { 2, 35, "50AE" },
    weapon_sg552 = { 1, 90, "556Nato" }, weapon_ak47 = { 1, 90, "762Nato" },
    weapon_knife = { 3 }, weapon_p90 = { 1, 100, "57mm" },
  }
  dm.weapons = WEAPONS
  -- The bit of the silencer in a weapon's state.
  local SILENCER = { weapon_m4a1 = 4, weapon_usp = 1 }

  local status, auto, o -- what [equip] sets
  local lists = { secondary = {}, primary = {}, botsecondary = {}, botprimary = {} }
  local limits = {} -- class -> most per team
  local used = { t = {}, ct = {} }
  local players = {} -- userid -> show, sec, prim, armor, nades, silenced, menu_state

  local function reset_equip()
    status = { primary = false, secondary = false, armor = false, nade = false }
    auto = { armor = false, nades = false }
    o = { flash = false, he = false, smoke = false, flashes = 1, armor = 0, defuse = false,
      nvg = false, always_menu = false }
  end
  reset_equip()

  local function state(player)
    local userid = hl.userid(player)
    local s = players[userid]
    if not s then
      s = { show = true, silenced = {}, menu_state = false }
      players[userid] = s
    end
    return s
  end

  cfg.hook("equip", function(action, t)
    if action == "reload" then return reset_equip() end
    if action == "applied" then
      local function any(list)
        for _, entry in ipairs(list) do
          if entry.enabled then return true end
        end
        return false
      end
      if not any(lists.secondary) then status.secondary = false end
      if not any(lists.primary) then status.primary = false end
      return
    end
    if action ~= "read" then return end
    local function has(key, letter) return tostring(t[key] or ""):lower():find(letter, 1, true) ~= nil end
    if has("menus", "p") then status.primary = true end
    if has("menus", "s") then status.secondary = true end
    if has("menus", "a") then status.armor = true end
    if has("menus", "g") then status.nade = true end
    if has("autoitems", "a") then status.armor, auto.armor, o.armor = false, true, 1 end
    if has("autoitems", "h") then status.armor, auto.armor, o.armor = false, true, 2 end
    if has("autoitems", "g") then status.nade, auto.nades = false, true end
    if has("autoitems", "d") then o.defuse = true end
    if has("autoitems", "n") then o.nvg = true end
    if t.fnadesnum then o.flashes = tonumber(t.fnadesnum) or 0 end
    if has("grenades", "f") then o.flash = true end
    if has("grenades", "h") then o.he = true end
    if has("grenades", "s") then o.smoke = true end
    if t.always_allow_gunmenu ~= nil then o.always_menu = dm.bool(t.always_allow_gunmenu) end
  end)

  for section in pairs(lists) do
    cfg.hook(section, function(action, entries)
      if action == "reload" then lists[section] = {} end
      if action ~= "read" then return end
      for _, entry in ipairs(entries) do
        if #lists[section] >= MOST then return end
        -- A bot's list has names only.
        if type(entry) == "string" then entry = { weapon = entry } end
        local class = "weapon_" .. tostring(entry.weapon or ""):lower()
        if WEAPONS[class] or class == "weapon_shield" then
          table.insert(lists[section], { class = class, text = entry.name or entry.weapon,
            enabled = dm.bool(entry.enabled) })
        end
      end
    end)
  end

  cfg.hook("item_restrictions", function(action, t)
    if action == "reload" then limits = {} end
    if action ~= "read" then return end
    for name, value in pairs(t) do
      local class = "weapon_" .. name:lower()
      if WEAPONS[class] then limits[class] = tonumber(value) or 0 end
    end
  end)

  local ammo_refill, weapons_stay = true, 0
  cfg.hook("misc", function(action, t)
    if action == "reload" then ammo_refill = true end
    if action == "read" and t.ammo_refill ~= nil then ammo_refill = dm.bool(t.ammo_refill) end
  end)
  cfg.hook("settings", function(action, t)
    if action == "read" and t.weapons_stay then weapons_stay = tonumber(t.weapons_stay) or 0 end
  end)

  -- Whether the team may take one more.
  local function free(team, class)
    return not limits[class] or (used[team] ~= nil and (used[team][class] or 0) < limits[class])
  end
  local function take(team, class)
    if limits[class] and used[team] and (used[team][class] or 0) < limits[class] then
      used[team][class] = (used[team][class] or 0) + 1
    end
  end
  local function release(team, class)
    if limits[class] and used[team] and (used[team][class] or 0) > 0 then
      used[team][class] = used[team][class] - 1
    end
  end

  local function held(player, slot)
    local out, weapon = {}, hl.get(player, "item_slot" .. slot)
    while weapon and weapon ~= 0 do
      out[#out + 1] = weapon
      weapon = hl.get(weapon, "next_item")
    end
    return out
  end

  -- One weapon: what else is in its slot goes, the ammo is filled, a silencer comes back.
  local function give_weapon(player, class)
    local weapon = WEAPONS[class]
    local team = dm.team(player)
    if not weapon then
      if class == "weapon_shield" and hl.get(player, "owns_shield") == 0 then hl.give_item(player, class) end
      return
    end
    local slot = weapon[1]
    if slot == 1 or slot == 2 then
      for _, other in ipairs(held(player, slot)) do
        local name = hl.get(other, "classname")
        if name ~= class then
          release(team, name)
          dm.force_drop(player, name)
        end
      end
    end
    if slot == 1 and hl.get(player, "owns_shield") ~= 0 then hl.fake_command(player, "drop", "weapon_shield") end
    hl.give_item(player, class)
    if weapon[2] then hl.set_ammo(player, weapon[3], weapon[2]) end
    take(team, class)
    local mask = SILENCER[class]
    local want = mask and state(player).silenced[class]
    if want ~= nil then
      local userid = hl.userid(player)
      hl.timer(0.1, function()
        if hl.userid(player) ~= userid then return end
        local item = hl.find_by_owner(class, player)
        if item then
          local now = hl.get(item, "weapon_state")
          hl.set(item, "weapon_state", want and bit.bor(now, mask) or bit.band(now, bit.bnot(mask)))
        end
      end)
    end
  end

  local function give_grenade(player, class, number)
    local team = dm.team(player)
    for _ = 1, number do
      if free(team, class) then
        take(team, class)
        hl.give_item(player, class)
      end
    end
  end

  -- part: secondary, primary, armor, nades, items; nil is all of them.
  local function equip(player, part)
    if not dm.alive(player) then return end
    local s, team = state(player), dm.team(player)
    local function wanted(name) return not part or part == name end
    if wanted("secondary") and s.sec then give_weapon(player, s.sec) end
    if wanted("primary") and s.prim then give_weapon(player, s.prim) end
    if wanted("armor") and (auto.armor or s.armor) then
      hl.give_item(player, (s.armor or o.armor == 2) and "item_assaultsuit" or "item_kevlar")
    end
    if wanted("nades") and (s.nades or auto.nades) then
      if o.he then give_grenade(player, "weapon_hegrenade", 1) end
      if o.smoke then give_grenade(player, "weapon_smokegrenade", 1) end
      if o.flash and o.flashes > 0 then
        give_grenade(player, "weapon_flashbang", o.flashes == 2 and 2 or 1)
      end
    end
    if wanted("items") then
      if o.defuse and team == "ct" then hl.set(player, "has_defuser", 1) end
      if o.nvg then hl.set(player, "has_nightvision", 1) end
    end
  end

  -----------------------------------------------------------------------------------------
  -- The menus

  local function grenade_menu(player)
    local function pick(value)
      return function(by)
        state(by).nades = value
        equip(by, "nades")
        equip(by, "items")
      end
    end
    dm.menu(player, "CSDM: Grenades", {
      dm.item("All Grenades", pick(true)),
      dm.item("No Grenades", pick(false)),
    }, { exit = false })
  end

  -- What follows the armor menu.
  local function after_armor(player)
    if status.nade then return grenade_menu(player) end
    if auto.nades then equip(player, "nades") end
    equip(player, "items")
  end

  local function armor_menu(player)
    local function pick(value)
      return function(by)
        state(by).armor = value
        equip(by, "armor")
        after_armor(by)
      end
    end
    dm.menu(player, "CSDM: Armor", {
      dm.item("Yes, armor up", pick(true)),
      dm.item("No Armor", pick(false)),
    }, { exit = false })
  end

  -- What follows the gun menus.
  local function rest(player)
    if status.armor then return armor_menu(player) end
    if auto.armor then equip(player, "armor") end
    after_armor(player)
  end

  local function gun_menu(player, key, title, after)
    if #lists[key] == 0 then return after(player) end
    local items = {}
    for i, entry in ipairs(lists[key]) do
      items[i] = dm.item(entry.text, function(by)
        if free(dm.team(by), entry.class) then
          state(by)[key == "secondary" and "sec" or "prim"] = entry.class
          equip(by, key)
        elseif status[key] then
          return gun_menu(by, key, title, after)
        end
        after(by)
      end, entry.enabled and free(dm.team(player), entry.class))
    end
    dm.menu(player, title, items, { exit = false })
  end

  local function prim_menu(player) gun_menu(player, "primary", "CSDM: Primary Weapons", rest) end

  local function new_weapons(player)
    if status.secondary then
      gun_menu(player, "secondary", "CSDM: Secondary Weapons", function(by)
        if status.primary then return prim_menu(by) end
        rest(by)
      end)
    elseif status.primary then
      prim_menu(player)
    else
      rest(player)
    end
  end

  local function equip_menu(player)
    local s = state(player)
    s.menu_state = true
    local previous = not ((not s.sec and status.secondary) or (not s.prim and status.primary)
      or (s.sec and limits[s.sec]) or (s.prim and limits[s.prim]))
    dm.menu(player, "CSDM: Equip", {
      dm.item("New Weapons", new_weapons),
      dm.item("Previous Setup", function(by) equip(by) end, previous),
      dm.item("2+Don't show menu again", function(by)
        state(by).show = false
        dm.say(by, "[CSDM] Type \"guns\" in chat to re-enable your equip menu.")
        equip(by)
      end, previous),
    }, { exit = false })
  end

  -----------------------------------------------------------------------------------------

  local function random_bot(team, list)
    if #list == 0 then return end
    local i = math.random(#list)
    for _ = 1, 10 do
      if free(team, list[i].class) then break end
      i = i % #list + 1
    end
    return list[i].class
  end

  dm.on("post_spawn", function(player, info)
    if (tonumber(hl.get_cvar("csdm_add_items")) or 0) ~= 0 then return end -- the item mode gives the weapons
    local s = state(player)
    if info.bot then
      local prim = random_bot(info.team, lists.botprimary)
      local sec = random_bot(info.team, lists.botsecondary)
      local armor, nade = math.random(0, 2), math.random(0, 2)
      if status.primary and prim then give_weapon(player, prim) end
      if status.secondary and sec then give_weapon(player, sec) end
      s.armor = status.armor and armor ~= 0
      s.nades = status.nade and nade ~= 0
      if auto.armor or s.armor then equip(player, "armor") end
      if auto.nades or s.nades then equip(player, "nades") end
      if o.defuse then equip(player, "items") end
    elseif s.show then
      -- Not over another menu: that one is waited for, 30 seconds at most.
      if hl.get(player, "menu") == 0 then return equip_menu(player) end
      local userid, left = info.userid, 30
      local function wait()
        if hl.userid(player) ~= userid or not dm.active() then return end
        left = left - 1
        if left > 0 and hl.get(player, "menu") ~= 0 then return hl.timer(1, wait) end
        equip_menu(player)
      end
      hl.timer(1, wait)
    else
      s.menu_state = false
      equip(player)
    end
  end)

  -- A dead counter-terrorist leaves no defuser behind that CSDM gave.
  dm.on("post_death", function(killer, victim)
    if o.defuse and dm.team(victim) == "ct" then
      hl.set(victim, "has_defuser", 0)
      hl.set(victim, "body", 0)
    end
  end)

  -- A dropped weapon goes: its silencer is remembered and its place in the limit is free.
  dm.on("remove_weapon", function(owner, box)
    if not hl.userid(owner) or hl.get(box, "classname") ~= "weaponbox" then return end
    for _, item in ipairs(hl.find{ owner = hl.ent(box) }) do
      local name = hl.get(item, "classname")
      if SILENCER[name] then
        state(owner).silenced[name] = bit.band(hl.get(item, "weapon_state"), SILENCER[name]) ~= 0
      end
      release(dm.team(owner), name)
    end
  end)

  dm.on("connect", function(player) players[hl.userid(player)] = nil end)
  dm.on("disconnect", function(player)
    local userid = hl.userid(player)
    if not userid then return end
    local team = dm.team(player)
    for slot = 1, 5 do
      for _, weapon in ipairs(held(player, slot)) do release(team, hl.get(weapon, "classname")) end
    end
    players[userid] = nil
  end)

  hl.on_message("TextMsg", function(msg)
    local text = msg:get(2)
    if type(text) == "string" and (text:sub(1, 7) == "#Game_C" or text:sub(1, 7) == "#Game_w") then
      used = { t = {}, ct = {} }
    end
  end)

  local SAYS = { guns = true, ["/guns"] = true, menu = true, enablemenu = true, enable_menu = true }
  dm.on("command", function(player, word, said)
    if word ~= "say" or not SAYS[said] then return end
    local s = state(player)
    if not s.show then
      s.show = true
      dm.say(player, "[CSDM] Your equip menu has been re-enabled.")
      if not s.menu_state then equip_menu(player) end
    elseif not o.always_menu then
      dm.say(player, "[CSDM] Your equip menu is already enabled - You should have a gun already.")
    elseif not ammo_refill then
      dm.say(player, "[CSDM] You cannot use guns menu when You have a gun already and ammorefill is disabled.")
    elseif weapons_stay > 5 then
      dm.say(player, "[CSDM] You cannot use guns menu when You have a gun already and weapon_stay time is too long.")
    else
      equip_menu(player)
    end
    return true
  end)

  -----------------------------------------------------------------------------------------
  -- The settings menu

  local function flags(list)
    local out = ""
    for _, pair in ipairs(list) do
      if pair[1] then out = out .. pair[2] end
    end
    return out
  end
  local function write(player, key, value) cfg.write(player, "equip", key, value) end
  local function write_menus(player)
    write(player, "menus", flags{ { status.primary, "p" }, { status.secondary, "s" },
      { status.armor, "a" }, { status.nade, "g" } })
  end
  local function write_auto(player)
    write(player, "autoitems", flags{ { auto.armor, "a" }, { auto.armor and o.armor == 2, "h" },
      { auto.nades, "g" }, { o.defuse, "d" }, { o.nvg, "n" } })
  end
  local function write_nades(player)
    write(player, "grenades", flags{ { o.flash, "f" }, { o.he, "h" }, { o.smoke, "s" } })
  end

  -- label, what it is now, change it, what the chat says, how it is kept
  local OPTIONS = {
    { "Equip Menu Primary", function() return status.primary end,
      function() status.primary = not status.primary end,
      "CSDM displaying primary gun menu %s.", write_menus },
    { "Equip Menu Secondary", function() return status.secondary end,
      function() status.secondary = not status.secondary end,
      "CSDM displaying secondary gun menu %s.", write_menus },
    { "Equip Menu Armor", function() return status.armor end,
      function()
        status.armor = not status.armor
        if status.armor then auto.armor = false end
      end, "CSDM displaying armor menu %s.", write_menus },
    { "Equip Menu Grenades", function() return status.nade end,
      function()
        status.nade = not status.nade
        if status.nade then auto.nades = false end
      end, "CSDM displaying nades menu %s.", write_menus },
    { "Auto equip with Armor", function() return auto.armor end,
      function()
        if o.armor ~= 0 then
          o.armor, auto.armor = 0, false
        else
          o.armor, auto.armor, status.armor = 1, true, false
        end
      end, "CSDM auto equiping players with armor %s.", write_auto },
    { "Auto equip with Helmet", function() return auto.armor and o.armor == 2 end,
      function()
        o.armor = o.armor == 2 and 1 or 2
        auto.armor, status.armor = true, false
      end, "CSDM auto equiping players with helmet %s.", write_auto },
    { "Auto equip with Grenades", function() return auto.nades end,
      function()
        auto.nades = not auto.nades
        if auto.nades then status.nade = false end
      end, "CSDM auto equiping players with grenades %s.", write_auto },
    { "Auto equip with Defuser", function() return o.defuse end,
      function() o.defuse = not o.defuse end,
      "CSDM auto equiping players with defuser (CTs) %s.", write_auto },
    { "Auto equip with Nightvision", function() return o.nvg end,
      function() o.nvg = not o.nvg end,
      "CSDM auto equiping players with nightvision %s.", write_auto },
    { "Flashbang", function() return o.flash end, function() o.flash = not o.flash end,
      "CSDM usage of flashbangs is %s.", write_nades },
    { "Smoke grenade", function() return o.smoke end, function() o.smoke = not o.smoke end,
      "CSDM usage of smoke grenades is %s.", write_nades },
    { "HE grenade", function() return o.he end, function() o.he = not o.he end,
      "CSDM usage of he nades is %s.", write_nades },
    { "Always Allow Gun Menu", function() return o.always_menu end,
      function() o.always_menu = not o.always_menu end, "CSDM Always Allow Gun Menu is %s.",
      function(player) write(player, "always_allow_gunmenu", o.always_menu and "1" or "0") end },
  }

  local function settings_menu(player, page)
    local items = {}
    for i, option in ipairs(OPTIONS) do
      local label, now, change, said, keep = unpack(option)
      items[i] = dm.item(label .. (now() and " Enabled" or " Disabled"), function(by)
        if not hl.has_right(by, "map") then return end
        change()
        dm.say(by, said:format(dm.yes(now())))
        hl.log(said:format(dm.yes(now())))
        settings_menu(by, i > 7 and 2 or 1)
        keep(by)
      end)
    end
    items[#items + 1] = dm.item("Back", dm.settings_menu)
    hl.menu{ title = "CSDM Equip Settings Menu", items = items }:show(player, nil, page)
  end

  dm.command("csdm_es_menu", "map", "CSDM Equip Settings Menu", function(player)
    if player > 0 then settings_menu(player) end
  end, { "console" })
  table.insert(dm.setting_items, { text = "CSDM Equip Settings", right = "map", run = settings_menu })
end
