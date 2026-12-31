-- CSDM Spawns (csdm_spawn_preset): the map's own file of spawn places and its editor.
return function(dm)
  local cfg = dm.cfg
  local MAX_SPAWNS = 60
  local MODELS = { [0] = "models/player/vip/vip.mdl", "models/player/terror/terror.mdl",
    "models/player/urban/urban.mdl" }
  local points = {}  -- { x, y, z, pitch, yaw, roll, team, vpitch, vyaw, vroll }
  local ents = {}    -- place -> its model, while the editor is open
  local marked = {}  -- player -> the place it marked

  local function kept() return "spawns:" .. hl.map_name() end

  -- What the editor saved, else spawns-<map>.toml.
  local function read(done)
    local file = "spawns-" .. hl.map_name()
    local list = cfg.store:get(kept()) or (hl.read_toml(file) or {}).points or {}
    points = {}
    for _, row in ipairs(list) do
      if #points < MAX_SPAWNS and #row >= 3 then
        local p = {}
        for i = 1, 10 do p[i] = math.floor(tonumber(row[i]) or 0) end
        points[#points + 1] = p
      end
    end
    if #points > 0 then
      hl.log("Loaded " .. #points .. " spawn points for map " .. hl.map_name() .. ".")
    else
      hl.log("No spawn points file found (" .. file .. ".toml)")
    end
    if done then done() end
  end

  local function save() cfg.store:set(kept(), points, true) end

  dm.on("config_loaded", function() read() end)

  -----------------------------------------------------------------------------------------

  local function clear(point)
    local t = hl.trace(point, point, { hull = "human" })
    return not (t.start_solid or t.all_solid or not t.open)
  end

  dm.styles.preset = function(player)
    local total = #points
    if total < 2 then return end
    local team = dm.team(player)
    local others = {}
    for _, other in ipairs(hl.players{ alive = true }) do
      if other ~= player and (dm.ffa or dm.team(other) ~= team) then
        others[#others + 1] = { hl.get(other, "origin") }
      end
    end
    local n, found = math.random(total), nil
    for _ = 1, total do
      n = n % total + 1
      local p = points[n]
      if not ((team == "t" and p[7] == 2) or (team == "ct" and p[7] == 1)) then
        local near = false
        for _, o in ipairs(others) do
          if (o[1] - p[1]) ^ 2 + (o[2] - p[2]) ^ 2 + (o[3] - p[3]) ^ 2 < 500 * 500 then
            near = true
            break
          end
        end
        if not near and clear({ p[1], p[2], p[3] }) then
          found = p
          break
        end
      end
    end
    if not found then return end
    hl.set_origin(player, found[1], found[2], found[3])
    hl.set_angles(player, found[4], found[5], found[6])
    hl.set(player, "v_angle", found[8], found[9], found[10])
    hl.set(player, "fixangle", 1)
  end

  -----------------------------------------------------------------------------------------
  -- The editor

  local function remove_ents()
    for _, ent in pairs(ents) do
      if hl.valid(ent) then hl.remove_entity(ent) end
    end
    ents = {}
  end

  local function glow(i, on)
    local ent, p = ents[i], points[i]
    if not ent or not hl.valid(ent) or not p then return end
    hl.set_origin(ent, p[1], p[2], p[3])
    hl.set(ent, "renderfx", on and 19 or 0)
    hl.set(ent, "rendercolor", on and 255 or 0, on and 200 or 0, on and 20 or 0)
    hl.set(ent, "rendermode", 2) -- kRenderTransAlpha
    hl.set(ent, "renderamt", 127)
  end

  local function make(i)
    local p = points[i]
    local model = MODELS[p[7]]
    if not model then return end
    local ent = hl.create("info_target", { model = model, origin = { p[1], p[2], p[3] },
      angles = { p[4], p[5], p[6] },
      fields = { sequence = 1, rendermode = 2, renderamt = 127, movetype = 8 } })
    hl.set_class(ent, "view_spawn")
    ents[i] = hl.ref(ent)
  end

  local function show_all()
    remove_ents()
    for i = 1, #points do make(i) end
  end

  local function here(player)
    local x, y, z = hl.get(player, "origin")
    local ax, ay, az = hl.get(player, "angles")
    local vx, vy, vz = hl.get(player, "v_angle")
    local function r(v) return math.floor(v + 0.5) end
    return { r(x), r(y), r(z) + 15, r(ax), r(ay), r(az), 0, r(vx), r(vy), r(vz) }
  end

  local function closest(player)
    local x, y, z = hl.get(player, "origin")
    local best, far = nil, math.huge
    for i, p in ipairs(points) do
      local d = (p[1] - x) ^ 2 + (p[2] - y) ^ 2 + (p[3] - z) ^ 2
      if d < far then best, far = i, d end
    end
    return best, math.sqrt(far)
  end

  local TEAMS = { [0] = "random", "T", "CT" }
  local main, add

  main = function(player)
    local i = marked[player]
    local p = i and points[i]
    local far = false
    if p then
      local x, y, z = hl.get(player, "origin")
      far = (p[1] - x) ^ 2 + (p[2] - y) ^ 2 + (p[3] - z) ^ 2 > 200 * 200
    end
    local full = #points >= MAX_SPAWNS
    local edit = #points < 1 and "Edit Spawn - No spawns" or not p and "Edit Spawn - No spawn marked"
      or "Edit closest spawn (yellow) to Current Position"
    local delete = #points < 1 and "Delete Spawn - No spawns" or not p and "Delete Spawn - No spawn marked"
      or far and "Delete Spawn - Marked spawn far away" or "Delete closest Spawn"
    dm.menu(player, "CSDM: Spawn Manager", {
      dm.item(full and "Add Spawns - Max Spawn Limit Reached" or "Add current position to Spawn", add, not full),
      dm.item(edit, function(by)
        local new = here(by)
        new[7] = points[i][7]
        points[i] = new
        save()
        if ents[i] and hl.valid(ents[i]) then hl.remove_entity(ents[i]) end
        make(i)
        main(by)
      end, p ~= nil),
      dm.item(delete, function(by)
        table.remove(points, i)
        save()
        marked = {}
        show_all()
        marked[by] = closest(by)
        main(by)
      end, p ~= nil and not far),
      dm.item("Refresh Closest Spawn", function(by)
        if marked[by] then glow(marked[by], false) end
        local n = closest(by)
        marked[by] = n
        if n then
          glow(n, true)
          local q = points[n]
          hl.chat(by, string.format("The closest spawn: number %d , def: team = %s, org[%d,%d,%d], ang[%d,%d,%d], vang[%d,%d,%d]",
            n, TEAMS[q[7]] or "?", q[1], q[2], q[3], q[4], q[5], q[6], q[8], q[9], q[10]))
        end
        main(by)
      end),
      dm.item("Show statistics", function(by)
        local n = { [0] = 0, 0, 0 }
        for _, q in ipairs(points) do n[q[7]] = (n[q[7]] or 0) + 1 end
        local x, y, z = hl.get(by, "origin")
        hl.chat(by, string.format("Total Spawns: %d; Random: %d; T: %d; CT: %d.", #points, n[0], n[1], n[2]))
        hl.chat(by, string.format("Current Origin: X: %f  Y: %f  Z: %f", x, y, z))
        main(by)
      end),
      dm.item("Back", function(by)
        remove_ents()
        dm.main_menu(by)
      end),
    }, { on_close = function(_, reason)
      if reason == "exit" then remove_ents() end
    end })
  end

  add = function(player)
    local full = #points >= MAX_SPAWNS
    local function item(name, team)
      local label = full and ("Add a " .. name .. " spawn - Max Spawn Limit Reached")
        or ("Add Current Position as a " .. name .. " spawn")
      return dm.item(label, function(by)
        local p = here(by)
        p[7] = team
        points[#points + 1] = p
        save()
        make(#points)
        add(by)
      end, not full)
    end
    dm.menu(player, "CSDM: Add Spawns Menu", { item("random", 0), item("T", 1), item("CT", 2),
      dm.item("Back", main) }, { on_close = function(_, reason)
        if reason == "exit" then remove_ents() end
      end })
  end

  local function edit(player)
    if player == 0 then return end
    marked = {}
    show_all()
    main(player)
  end

  dm.command("edit_spawns", "map", "Edits spawn configuration", edit, { "console" })
  table.insert(dm.main_items, { text = "Spawn Editor", right = "map", run = edit })
  dm.on("map_start", function() ents, marked = {}, {} end)

  dm.on("precache", function()
    for i = 0, 2 do hl.precache_model(MODELS[i]) end
  end)
end
