-- CSDM Item Mode (csdm_itemmode): weapons, ammo and items lying on the map, packs that
-- the dead leave, and the editor of the item files.
return function(dm)
  local cfg = dm.cfg
  local MAX_ITEMS, MAX_PACKS, PACK_TIME, MAX_ATTEMPTS = 250, 49, 20.0, 10
  local MOVETYPE_TOSS, SOLID_NOT, SOLID_TRIGGER = 6, 0, 1
  local EF_MUZZLEFLASH, EF_NODRAW = 2, 128

  local MODELS = {
    weapon_p228 = "p228", weapon_scout = "scout", weapon_hegrenade = "hegrenade",
    weapon_xm1014 = "xm1014", weapon_mac10 = "mac10", weapon_aug = "aug",
    weapon_smokegrenade = "smokegrenade", weapon_elite = "elite", weapon_fiveseven = "fiveseven",
    weapon_ump45 = "ump45", weapon_sg550 = "sg550", weapon_galil = "galil", weapon_famas = "famas",
    weapon_usp = "usp", weapon_glock18 = "glock18", weapon_awp = "awp", weapon_mp5navy = "mp5",
    weapon_m249 = "m249", weapon_m3 = "m3", weapon_m4a1 = "m4a1", weapon_tmp = "tmp",
    weapon_g3sg1 = "g3sg1", weapon_flashbang = "flashbang", weapon_deagle = "deagle",
    weapon_sg552 = "sg552", weapon_ak47 = "ak47", weapon_p90 = "p90",
    item_longjump = "longjump", item_healthkit = "medkit", item_battery = "battery",
    pistol_ammo = "357ammobox", rifle_ammo = "9mmarclip", shotgun_ammo = "shotbox",
    smg_ammo = "9mmclip", awp_ammo = "crossbow_clip", para_ammo = "chainammo",
    full_ammo = "isotopebox", armor = "assault",
  }
  local CLASSES = {}
  for name in pairs(MODELS) do
    MODELS[name] = "models/w_" .. MODELS[name] .. ".mdl"
    CLASSES[name] = name:find("^weapon_") and ("csdmw_" .. name:sub(8))
      or ({ item_longjump = "csdm_longjump", item_healthkit = "csdm_medkit", item_battery = "csdm_battery",
        pistol_ammo = "csdm_pistolammo", rifle_ammo = "csdm_rifleammo", shotgun_ammo = "csdm_shotammo",
        smg_ammo = "csdm_smgammo", awp_ammo = "csdm_awpammo", para_ammo = "csdm_paraammo",
        full_ammo = "csdm_fullammo", armor = "csdm_armor" })[name]
  end
  -- The order in which a line's name is looked for.
  local KINDS = { "item_longjump", "item_healthkit", "item_battery", "pistol_ammo", "rifle_ammo",
    "shotgun_ammo", "smg_ammo", "full_ammo", "armor", "awp_ammo", "para_ammo" }
  -- restriction name -> kind
  local RESTRICT = { longjump = "item_longjump", medkit = "item_healthkit", battery = "item_battery",
    pistolammo = "pistol_ammo", rifleammo = "rifle_ammo", shotammo = "shotgun_ammo",
    smgammo = "smg_ammo", awpammo = "awp_ammo", paraammo = "para_ammo", fullammo = "full_ammo",
    armor = "armor" }
  -- weapon -> the ammo it takes
  local AMMO_OF = {}
  for kind, list in pairs{
    pistol_ammo = "p228 elite fiveseven usp glock18 deagle",
    rifle_ammo = "scout aug sg550 galil famas m4a1 g3sg1 sg552 ak47",
    shotgun_ammo = "xm1014 m3", smg_ammo = "mac10 ump45 mp5navy tmp p90",
    awp_ammo = "awp", para_ammo = "m249",
  } do
    for name in list:gmatch("%S+") do AMMO_OF["weapon_" .. name] = kind end
  end
  local AMMO_ITEMS = {
    pistol_ammo = { "ammo_357sig", "ammo_57mm", "ammo_45acp", "ammo_50ae", "ammo_9mm" },
    shotgun_ammo = { "ammo_buckshot" }, rifle_ammo = { "ammo_762nato", "ammo_556nato" },
    smg_ammo = { "ammo_9mm", "ammo_45acp", "ammo_57mm" }, awp_ammo = { "ammo_338magnum" },
    para_ammo = { "ammo_556natobox" },
  }
  -- Whether there is room for this ammo: the weapons the original looks at.
  local AMMO_ROOM = {
    pistol_ammo = { "deagle", "p228", "usp", "glock18", "fiveseven" }, shotgun_ammo = { "xm1014" },
    rifle_ammo = { "m4a1", "ak47" }, smg_ammo = { "mp5navy", "mac10", "p90" }, awp_ammo = { "awp" },
    para_ammo = { "m249" },
  }
  local PICKUP_ID = { weapon_hegrenade = 12, weapon_smokegrenade = 13, weapon_flashbang = 11 }

  local add_items = hl.cvar{ name = "csdm_add_items", default = 0, help = "Set by CSDM's item mode." }
  hl.cvar{ name = "itemmode_version", default = "1.0 -tinyhlds-", help = "The item mode version." }

  local o -- [items]
  local restricted = {}
  local enabled, was_enabled, editor = false, false, false
  local lines = {}   -- { name, x, y, z, yaw } as the file has them
  local items = {}   -- per line: { kind, ent, timer }
  local packs = {}   -- ent ref -> { weapons, longjump }
  local longjump, told = {}, {} -- userid
  local marked = {}  -- player -> line

  local function reset()
    o = { persistent = false, drop_packs = 1, battery = 15, medkit = 15, item_time = 20.0,
      no_gun_menu = true, max = { weapon_hegrenade = 1, weapon_smokegrenade = 1, weapon_flashbang = 2 } }
  end
  reset()

  local function running() return enabled and dm.active() end

  local function sound(ent, channel, sample, volume, pitch)
    local x, y, z = hl.get(ent, "origin")
    hl.emit_sound2(hl.ent(ent), 0, channel, sample, volume, 0.8, 0, pitch, 0, x, y, z)
  end

  local function weapon_of(name)
    local lower = name:lower()
    return dm.weapons and dm.weapons[lower] and MODELS[lower] and lower
  end

  local function kind_of(name)
    local lower = name:lower()
    for _, kind in ipairs(KINDS) do
      if lower:find(kind, 1, true) then
        if not restricted[kind] or editor then return kind end
      end
    end
    local weapon = weapon_of(lower)
    if weapon and (not restricted[weapon] or editor) then return weapon end
  end

  -----------------------------------------------------------------------------------------
  -- Giving

  local function ammo_name(class) return "ammo_" .. dm.weapons[class][3]:lower() end

  local function room_for(player, kind)
    for _, name in ipairs(AMMO_ROOM[kind] or {}) do
      local class = "weapon_" .. name
      if hl.get(player, ammo_name(class)) < dm.weapons[class][2] then return true end
    end
    return false
  end

  local function give_ammo(player, kind)
    for _, item in ipairs(AMMO_ITEMS[kind] or {}) do hl.give_item(player, item) end
  end

  -- True when the player may take the weapon; then as a number the grenades it would have.
  local function may_take(player, class)
    local slot = dm.weapons[class][1]
    if slot == 4 then
      local have = hl.get(player, ammo_name(class))
      if have >= o.max[class] then return false end
      if have >= dm.weapons[class][2] then return true, have + 1 end
      return true
    end
    local held = hl.get(player, "item_slot" .. slot)
    return not held or held == 0
  end

  local function give_weapon(player, class, count, bot)
    if not count then return hl.give_item(player, class) end
    hl.set_ammo(player, dm.weapons[class][3], count)
    if bot then return end
    hl.send_message(player, "AmmoPickup", { PICKUP_ID[class], 1 })
    sound(player, 3, "items/gunpickup2.wav", 1.0, 100)
  end

  local function give_battery(player, loud)
    local armor = hl.get(player, "armorvalue")
    if armor >= 100 then return false end
    hl.set(player, "armorvalue", math.min(100, armor + o.battery))
    if not dm.bot(player) then hl.send_message(player, "ItemPickup", { "item_battery" }) end
    if loud then sound(player, 3, "items/gunpickup2.wav", 1.0, 100) end
    return true
  end

  local function give_medkit(player, loud)
    local health, most = hl.get(player, "health"), hl.get(player, "max_health")
    if health >= most then return false end
    hl.set(player, "health", math.min(most, health + o.medkit))
    if not dm.bot(player) then hl.send_message(player, "ItemPickup", { "item_healthkit" }) end
    if loud then sound(player, 3, "items/smallmedkit1.wav", 1.0, 100) end
    return true
  end

  local function give_longjump(player)
    local userid = hl.userid(player)
    hl.give_item(player, "item_longjump")
    longjump[userid] = true
    if not told[userid] then
      told[userid] = true
      hl.chat(player, "[CSDM] To use LongJump, press DUCK+JUMP while moving FORWARD!")
    end
  end

  -----------------------------------------------------------------------------------------
  -- Items of the map

  local make

  local function box(ent, class)
    local half = 16
    if class and class:find("^weapon_") and dm.weapons[class][1] ~= 4 then half = 24 end
    hl.set_size(ent, -half, -half, 0, half, half, 16)
  end

  -- Waits until the item is down; one that keeps falling is taken away.
  local function settle(item, attempt, done)
    item.timer = hl.timer(0.2, function()
      if not hl.valid(item.ent) then return end
      local _, _, speed = hl.get(item.ent, "velocity")
      if speed ~= 0 then
        if attempt >= MAX_ATTEMPTS then return hl.remove_entity(item.ent) end
        return settle(item, attempt + 1, done)
      end
      done()
    end)
  end

  local function replenish(item, line)
    if o.persistent then
      hl.set(item.ent, "effects", bit.bor(hl.get(item.ent, "effects"), EF_NODRAW))
      hl.set(item.ent, "solid", SOLID_NOT)
      item.timer = hl.timer(o.item_time, function()
        if not hl.valid(item.ent) then return end
        sound(item.ent, 1, "items/suitchargeok1.wav", 0.85, 150)
        hl.set(item.ent, "effects", bit.bor(bit.band(hl.get(item.ent, "effects"), bit.bnot(EF_NODRAW)), EF_MUZZLEFLASH))
        hl.set(item.ent, "solid", SOLID_TRIGGER)
        item.taken = false
      end)
    else
      hl.remove_entity(item.ent)
      item.timer = hl.timer(o.item_time, function()
        local new = make(line)
        if new then
          hl.timer(0.1, function()
            if hl.valid(new.ent) then sound(new.ent, 1, "items/suitchargeok1.wav", 0.85, 150) end
          end)
        end
      end)
    end
  end

  local function touched(item, line, player)
    if item.taken or not running() or player < 1 or player > hl.max_clients() then return end
    if bit.band(hl.get(item.ent, "effects"), EF_NODRAW) ~= 0 or hl.get(player, "deadflag") ~= 0 then return end
    local kind, took = item.kind, false
    if AMMO_ITEMS[kind] then
      if room_for(player, kind) then
        give_ammo(player, kind)
        took = true
      end
    elseif kind:find("^weapon_") then
      local ok, count = may_take(player, kind)
      if ok then
        give_weapon(player, kind, count, dm.bot(player))
        took = true
      elseif hl.find_by_owner(kind, player) and room_for(player, AMMO_OF[kind]) then
        give_ammo(player, AMMO_OF[kind])
        took = true
      end
    elseif kind == "item_battery" then
      took = give_battery(player, true)
    elseif kind == "item_healthkit" then
      took = give_medkit(player, true)
    elseif kind == "armor" then
      if hl.get(player, "armorvalue") < 100 then
        hl.give_item(player, "item_assaultsuit")
        took = true
      end
    elseif kind == "full_ammo" then
      local any = false
      for each in pairs(AMMO_ITEMS) do any = any or room_for(player, each) end
      if any then
        for each in pairs(AMMO_ITEMS) do give_ammo(player, each) end
        took = true
      end
    elseif kind == "item_longjump" and not longjump[hl.userid(player)] then
      give_longjump(player)
      sound(player, 3, "items/clipinsert1.wav", 1.0, 100)
      took = true
    end
    if took then
      item.taken = true
      replenish(item, line)
    end
  end

  make = function(i)
    local line = lines[i]
    local kind = line and kind_of(line[1])
    if not kind then return end
    local item = { kind = kind }
    local ent = hl.create("info_target", {
      model = MODELS[kind], origin = { line[2], line[3], line[4] }, angles = { 0, line[5], 0 },
      velocity = o.persistent and { 0, 0, -1999 } or nil,
      fields = { movetype = MOVETYPE_TOSS, solid = SOLID_TRIGGER },
      touch = function(_, other) touched(item, i, other) end,
    })
    hl.set_class(ent, CLASSES[kind])
    item.ent = hl.ref(ent)
    items[i] = item
    settle(item, 0, function() box(item.ent, kind) end)
    return item
  end

  local function destroy_items()
    for _, item in pairs(items) do
      if item.timer then hl.cancel_timer(item.timer) end
      if hl.valid(item.ent) then hl.remove_entity(item.ent) end
    end
    items, marked = {}, {}
  end

  local function destroy_packs()
    for ref, pack in pairs(packs) do
      hl.cancel_timer(pack.timer)
      if hl.valid(ref) then hl.remove_entity(ref) end
    end
    packs = {}
  end

  local function set_items()
    destroy_items()
    local mine = items
    for i = 1, #lines do
      -- One a frame; a later destroy makes a new table, which ends this one's work.
      dm.later(function()
        if items == mine and not items[i] then make(i) end
      end)
    end
  end

  -----------------------------------------------------------------------------------------
  -- The file

  local function kept() return "items:" .. hl.map_name() end

  -- What the editor saved, else items-<map>.toml.
  local function read(done)
    local file = "items-" .. hl.map_name()
    local list = cfg.store:get(kept()) or (hl.read_toml(file) or {}).items
    lines = {}
    for _, row in ipairs(list or {}) do
      if #lines < MAX_ITEMS and #row >= 4 then
        lines[#lines + 1] = { tostring(row[1]), math.floor(tonumber(row[2]) or 0),
          math.floor(tonumber(row[3]) or 0), math.floor(tonumber(row[4]) or 0),
          math.floor(tonumber(row[5]) or 0) }
      end
    end
    if list then
      hl.log(string.format("Loaded %d items for map %s., Item Editor is %s.", #lines, hl.map_name(),
        editor and "enabled" or "disabled"))
    else
      hl.log("No items file found (" .. file .. ".toml)")
      enabled, was_enabled = false, false
    end
    if done then done() end
  end

  local function save() cfg.store:set(kept(), lines, true) end

  local function start()
    add_items:set(running() and o.no_gun_menu and 1 or 0)
    if running() then set_items() end
  end

  cfg.hook("items", function(action, t)
    if action == "reload" then return reset() end
    if action ~= "read" then return end
    if t.enabled ~= nil then enabled = dm.bool(t.enabled); was_enabled = enabled end
    if t.persistent_items ~= nil then o.persistent = dm.bool(t.persistent_items) end
    if t.no_gun_menu ~= nil then o.no_gun_menu = dm.bool(t.no_gun_menu) end
    if t.drop_packs then o.drop_packs = math.max(0, tonumber(t.drop_packs) or 0) end
    if t.battery then o.battery = tonumber(t.battery) or 0 end
    if t.medkit then o.medkit = tonumber(t.medkit) or 0 end
    if t.item_time then o.item_time = tonumber(t.item_time) or 0 end
    -- As the original: drop_time sets the same time, 30 seconds at most.
    if t.drop_time then o.item_time = math.min(30, tonumber(t.drop_time) or 0) end
    for key, class in pairs{ max_hnades = "weapon_hegrenade", max_fnades = "weapon_flashbang",
      max_snades = "weapon_smokegrenade" } do
      local value = tonumber(t[key])
      if value then o.max[class] = value < 0 and dm.weapons[class][2] or math.min(99, value) end
    end
  end)

  cfg.hook("item_restrictions", function(action, t)
    if action == "reload" then restricted = {} end
    if action ~= "read" then return end
    for name in pairs(t) do
      name = name:lower()
      local kind = RESTRICT[name] or weapon_of("weapon_" .. name)
      if kind then
        restricted[kind] = true
      else
        hl.log("\"" .. name .. "\" is not a valid name. Check your restrictions for item mode.")
      end
    end
  end)

  dm.on("config_loaded", function()
    destroy_items()
    destroy_packs()
    read(start)
  end)

  dm.on("state_change", function(on)
    if not on then
      was_enabled = enabled
      destroy_items()
      destroy_packs()
      add_items:set(0)
    elseif was_enabled and not editor then
      enabled = true
      read(start)
    end
  end)

  dm.on("map_start", function() items, packs, lines, marked = {}, {}, {}, {} end)

  dm.on("round_restart", function()
    if not running() then return end
    for _, player in ipairs(hl.players{ alive = true }) do
      if longjump[hl.userid(player)] then hl.give_item(player, "item_longjump") end
    end
    destroy_packs()
    set_items()
  end)

  dm.on("connect", function(player)
    local userid = hl.userid(player)
    longjump[userid], told[userid] = nil, nil
  end)

  -----------------------------------------------------------------------------------------
  -- Packs of the dead

  local function pack_touched(ref, pack, player)
    if pack.taken or not running() or player < 1 or player > hl.max_clients() then return end
    if hl.get(player, "deadflag") ~= 0 then return end
    pack.taken = true
    if o.drop_packs == 2 then
      give_battery(player, false)
      give_medkit(player, false)
    end
    sound(player, 3, "items/ammopickup2.wav", 0.85, 150)
    for _, class in ipairs(pack.weapons) do
      -- With weapons that stay, the guns lie there themselves: ammo and grenades only.
      local grenade = dm.weapons[class][1] == 4
      if dm.settings.weapons_stay == 0 or grenade then
        local ok, count = may_take(player, class)
        if ok then
          give_weapon(player, class, count, dm.bot(player))
        elseif dm.settings.weapons_stay == 0 then
          give_ammo(player, AMMO_OF[class])
        end
      else
        give_ammo(player, AMMO_OF[class])
      end
    end
    if pack.longjump and not longjump[hl.userid(player)] then give_longjump(player) end
    hl.cancel_timer(pack.timer)
    hl.remove_entity(ref)
    packs[ref] = nil
  end

  dm.on("pre_death", function(killer, victim)
    local userid = hl.userid(victim)
    if running() and o.drop_packs ~= 0 then
      local count = 0
      for _ in pairs(packs) do count = count + 1 end
      if count < MAX_PACKS then
        local weapons = {}
        for slot = 1, 4 do
          local weapon = hl.get(victim, "item_slot" .. slot)
          while weapon and weapon ~= 0 do
            local class = hl.get(weapon, "classname")
            if dm.weapons[class] then weapons[#weapons + 1] = class end
            weapon = hl.get(weapon, "next_item")
          end
        end
        local pack = { weapons = weapons, longjump = longjump[userid] }
        local x, y, z = hl.get(victim, "origin")
        local vx, vy, vz = hl.get(victim, "velocity")
        local ref
        local ent = hl.create("info_target", {
          model = "models/w_weaponbox.mdl", origin = { x, y, z }, velocity = { vx * 1.2, vy * 1.2, vz * 1.2 },
          fields = { movetype = MOVETYPE_TOSS, solid = SOLID_TRIGGER, owner = victim },
          touch = function(_, other) pack_touched(ref, pack, other) end,
        })
        hl.set_class(ent, "csdm_deathpack")
        box(ent)
        ref = hl.ref(ent)
        pack.timer = hl.timer(PACK_TIME, function()
          packs[ref] = nil
          if hl.valid(ref) then hl.remove_entity(ref) end
        end)
        packs[ref] = pack
      end
    end
    longjump[userid] = nil
  end)

  -----------------------------------------------------------------------------------------
  -- Settings

  local function yes(flag) return flag and "Enabled" or "Disabled" end

  local function change_state(player)
    if enabled then
      destroy_items()
      destroy_packs()
      enabled, was_enabled = false, false
      add_items:set(0)
      hl.chat_all("[CSDM] Item Mode disabled")
      cfg.write(player, "items", "enabled", "0")
    elseif #lines > 0 then
      enabled, was_enabled = true, true
      if dm.active() then read(start) end
      hl.chat_all("[CSDM] Item Mode enabled")
      cfg.write(player, "items", "enabled", "1")
    end
  end

  local function settings_menu(player)
    local function item(text, run, on)
      return dm.item(text, function(by)
        if not hl.has_right(by, "map") then return end
        run(by)
        settings_menu(by)
      end, on)
    end
    local mode = enabled and "Item Mode Enabled" or #lines == 0 and "Item Mode Disabled - no items"
      or "Item Mode Disabled"
    local pack = o.drop_packs == 0 and "Disabled" or o.drop_packs == 1 and "CS Enabled" or "DM Enabled"
    dm.menu(player, "CSDM Item Settings Menu", {
      item(mode, change_state, enabled or #lines > 0),
      item("Persistent Items " .. yes(o.persistent), function(by)
        o.persistent = not o.persistent
        dm.say(by, "Items are " .. (o.persistent and "persistent" or "falling down"))
        cfg.write(by, "items", "persistent_items", o.persistent and "1" or "0")
      end),
      item("Drop Pack " .. pack, function(by)
        o.drop_packs = (o.drop_packs + 1) % 3
        dm.say(by, "Drop Pack " .. (o.drop_packs == 0 and "disabled" or o.drop_packs == 1 and "CS type" or "DM type"))
        cfg.write(by, "items", "drop_packs", tostring(o.drop_packs))
      end),
      item("Gun Menu " .. yes(not o.no_gun_menu) .. " for Item Mode", function(by)
        o.no_gun_menu = not o.no_gun_menu
        dm.say(by, "Gun Menu is " .. (o.no_gun_menu and "disabled" or "enabled") .. " for Item Mode")
        cfg.write(by, "items", "no_gun_menu", o.no_gun_menu and "1" or "0")
        add_items:set(o.no_gun_menu and 1 or 0)
      end),
      dm.item("Back", dm.settings_menu),
    })
  end

  -----------------------------------------------------------------------------------------
  -- The editor

  local function leave()
    destroy_items()
    editor, enabled = false, was_enabled
    if enabled then read(start) end
  end
  local function on_close(_, reason)
    if reason == "exit" then leave() end
  end

  local function glow(i, color)
    local item = items[i]
    if not item or not hl.valid(item.ent) then return end
    hl.set(item.ent, "renderfx", color and 19 or 0)
    if color then hl.set(item.ent, "rendercolor", color[1], color[2], color[3]) end
    hl.set(item.ent, "rendermode", 2)
    hl.set(item.ent, "renderamt", 255)
  end

  local function closest(player)
    local x, y, z = hl.get(player, "origin")
    local best, far = nil, math.huge
    for i, l in ipairs(lines) do
      local d = (l[2] - x) ^ 2 + (l[3] - y) ^ 2 + (l[4] - z) ^ 2
      if d < far then best, far = i, d end
    end
    return best
  end

  local function where(player)
    local x, y, z = hl.get(player, "origin")
    local _, yaw = hl.get(player, "v_angle")
    local function r(v) return math.floor(v + 0.5) end
    return r(x), r(y), r(z), r(yaw)
  end

  local main, add

  local function dump(player)
    if #lines == 0 then
      dm.say(player, "[CSDM] Nothing to dump - no items defined.")
      return
    end
    hl.log_file("csdm-ents", "[CSDM] Entity dump output.")
    for i, item in pairs(items) do
      if hl.valid(item.ent) then
        hl.log_file("csdm-ents", string.format("[%d] (%d, %d) \"%s\" \"%s\"", i, hl.ent(item.ent), 0,
          CLASSES[item.kind], MODELS[item.kind]))
      end
    end
    dm.say(player, "[CSDM] The file with entities list created - addons/th/logs/csdm-ents.log")
  end

  main = function(player)
    local i = marked[player]
    local l = i and lines[i]
    local far = false
    if l then
      local x, y, z = hl.get(player, "origin")
      far = (l[2] - x) ^ 2 + (l[3] - y) ^ 2 + (l[4] - z) ^ 2 > 200 * 200
    end
    local edit = #lines < 1 and "Edit Items - No items" or not l and "Edit Item - No item marked"
      or "Edit closest Item (yellow) to Current Position"
    local delete = #lines < 1 and "Delete Item - No items" or not l and "Delete Item - No item marked"
      or far and "Delete Item - Marked item far away" or "Delete closest Item"
    local full = #lines >= MAX_ITEMS
    dm.menu(player, "CSDM: Item Manager", {
      dm.item(full and "Add Items - Max Items Limit Reached" or "Add a CSDM Item", add, not full),
      dm.item(edit, function(by)
        local x, y, z, yaw = where(by)
        lines[i] = { lines[i][1], x, y, z, yaw }
        save()
        set_items()
        marked[by] = i
        glow(i, { 255, 0, 0 })
        main(by)
      end, l ~= nil),
      dm.item(delete, function(by)
        table.remove(lines, i)
        save()
        set_items()
        marked[by] = closest(by)
        if marked[by] then glow(marked[by], { 255, 200, 20 }) end
        main(by)
      end, l ~= nil and not far),
      dm.item("Refresh closest item", function(by)
        if marked[by] then glow(marked[by]) end
        local n = closest(by)
        marked[by] = n
        if n then
          glow(n, { 255, 200, 20 })
          local q = lines[n]
          local kind = items[n] and CLASSES[items[n].kind] or q[1]
          hl.chat(by, string.format("The closest item: number %d , def: classname = %s, org[%d,%d,%d]",
            n, kind, q[2], q[3], q[4]))
        else
          hl.chat(by, "There is no item defined yet - nothing to mark.")
        end
        main(by)
      end),
      dm.item("Show item statistics", function(by)
        local x, y, z = hl.get(by, "origin")
        hl.chat(by, string.format("Total Items: %d;", #lines))
        hl.chat(by, string.format("Current Origin: X: %f  Y: %f  Z: %f", x, y, z))
        main(by)
      end),
      dm.item("Dump a text file with entity information", function(by)
        dump(by)
        main(by)
      end),
      dm.item("Back", function(by)
        leave()
        dm.main_menu(by)
      end),
    }, { on_close = on_close })
  end

  -- The original's lists; its "Add glock18" places a p228, and so does this.
  local ADD = {
    { "Add Pistol", "CSDM: Add Pistols Menu", { { "glock18", "weapon_p228" }, { "usp", "weapon_usp" },
      { "elite", "weapon_elite" }, { "fiveseven", "weapon_fiveseven" }, { "p228", "weapon_p228" },
      { "deagle", "weapon_deagle" }, { "pistol ammo", "pistol_ammo" } } },
    { "Add Sub Machine Gun", "CSDM: Add SMG Menu", { { "p90", "weapon_p90" }, { "tmp", "weapon_tmp" },
      { "ump45", "weapon_ump45" }, { "mac10", "weapon_mac10" }, { "mp5navy", "weapon_mp5navy" },
      { "smg ammo", "smg_ammo" } } },
    { "Add Rifle (1)", "CSDM: Add Rifles(1) Menu", { { "ak47", "weapon_ak47" }, { "m4a1", "weapon_m4a1" },
      { "aug", "weapon_aug" }, { "sg552", "weapon_sg552" }, { "scout", "weapon_scout" },
      { "sg550", "weapon_sg550" }, { "rifle ammo", "rifle_ammo" } } },
    { "Add Rifle (2)", "CSDM: Add Rifles(2) Menu", { { "g3sg1", "weapon_g3sg1" }, { "galil", "weapon_galil" },
      { "famas", "weapon_famas" }, { "rifle ammo", "rifle_ammo" }, { "awp", "weapon_awp" },
      { "awp ammo", "awp_ammo" } } },
    { "Add Shotgun/Machine gun", "CSDM: Add Shotgun/Machine Gun Menu", { { "xm1014", "weapon_xm1014" },
      { "m3", "weapon_m3" }, { "shotgun ammo", "shotgun_ammo" }, { "m249", "weapon_m249" },
      { "para ammo", "para_ammo" } } },
    { "Add Equipement", "CSDM: Add Equipement Menu", { { "longjump", "item_longjump" },
      { "healthkit", "item_healthkit" }, { "armor", "armor" }, { "battery", "item_battery" },
      { "full ammo", "full_ammo" }, { "hegrenade", "weapon_hegrenade" },
      { "flashbang", "weapon_flashbang" }, { "smokegrenade", "weapon_smokegrenade" } } },
  }

  local function add_from(player, group)
    local full = #lines >= MAX_ITEMS
    local list = {}
    for i, entry in ipairs(group[3]) do
      local label = "Add " .. entry[1]
      list[i] = dm.item(full and (label .. " - Max Items Limit Reached") or label, function(by)
        local x, y, z, yaw = where(by)
        lines[#lines + 1] = { entry[2], x, y, z, yaw }
        save()
        make(#lines)
        if #lines < MAX_ITEMS then add_from(by, group) else main(by) end
      end, not full)
    end
    list[#list + 1] = dm.item("Back", function(by) add(by) end)
    dm.menu(player, group[2], list, { on_close = on_close, page_size = 9 })
  end

  add = function(player)
    local full = #lines >= MAX_ITEMS
    local list = {}
    for i, group in ipairs(ADD) do
      list[i] = dm.item(full and (group[1] .. " - Max Items Limit Reached") or group[1],
        function(by) add_from(by, group) end, not full)
    end
    list[#list + 1] = dm.item("Back", main)
    dm.menu(player, "CSDM: Add Items Menu", list, { on_close = on_close })
  end

  local function edit(player)
    if player == 0 then return end
    if not editor then was_enabled = enabled end
    editor, enabled = true, false
    destroy_items()
    destroy_packs()
    read(function()
      set_items()
      main(player)
    end)
  end

  dm.command("edit_items", "map", "Edits Items configuration", edit, { "console" })
  dm.command("csdm_entdump", "map", "Dumps a text file with entity information.", dump, { "console" })
  dm.command("i_m_change_state", "map", "Changes the state of Item Mode.", change_state, { "console" })
  dm.command("csdm_is_menu", "map", "CSDM Item Settings Menu", function(player)
    if player > 0 then settings_menu(player) end
  end, { "console" })
  table.insert(dm.main_items, { text = "Item Editor", right = "map", run = edit })
  table.insert(dm.setting_items, { text = "CSDM Item Settings", right = "map", run = settings_menu })

  dm.on("precache", function()
    -- `pairs` has no fixed order, and the number of a model is the order of these calls.
    local models = {}
    for _, model in pairs(MODELS) do models[#models + 1] = model end
    table.sort(models)
    for _, model in ipairs(models) do hl.precache_model(model) end
    hl.precache_model("models/w_weaponbox.mdl")
    for _, name in ipairs{ "smallmedkit1", "gunpickup2", "suitchargeok1", "ammopickup2", "clipinsert1" } do
      hl.precache_sound("items/" .. name .. ".wav")
    end
    hl.precache_generic("sprites/640hud2.spr")
  end)
end
