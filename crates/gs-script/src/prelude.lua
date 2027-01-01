-- The parts of `hl` that are written in Lua. `core` is what Rust gives only to this file.
local hl, core = ...

local floor, fmt, type, pairs, ipairs, tostring = math.floor, string.format, type, pairs, ipairs, tostring
local MAX_LIST = 1000

local function need(ok, what)
  if not ok then error("hl." .. what, 3) end
end

-- The number of a handle from hl.ref, for the parts here that compare or keep it.
local entity = hl.ent
local function num(x)
  if type(x) == "userdata" then return (entity(x)) end
  return x
end

local function guard(fn, ...)
  local ok, e = pcall(fn, ...)
  if not ok then hl.log("error: " .. tostring(e)) end
end

-- `s` cut to at most `n` bytes, between characters.
local function cut(s, n)
  s = s:gsub("%z", "")
  if #s <= n then return s end
  while n > 0 do
    local b = s:byte(n + 1)
    if b < 128 or b >= 192 then break end
    n = n - 1
  end
  return s:sub(1, n)
end

local userid_of = core.userid

local function each(player, fn)
  player = num(player)
  if player ~= 0 then return fn(player) end
  for p = 1, hl.max_clients() do
    local i = core.info(p)
    if i and not i.bot and not i.hltv then fn(p) end
  end
end

-- Players.

local TEAMS = { "t", "ct", "spectator" }
local TEAM_NUMBERS = { t = 1, ct = 2, spectator = 3 }

function hl.player_info(player)
  local i = core.info(player)
  if not i then return nil end
  local ok = pcall(hl.get, player, "money")
  i.state = ok and "playing" or "connecting"
  if ok then
    i.team = TEAMS[hl.get(player, "player_team")]
    i.alive = hl.get(player, "health") > 0 and hl.get(player, "deadflag") == 0
  else
    i.alive = false
  end
  return i
end

-- Whether a player of a list is as the filter asks. Only what is asked is read: all of
-- `hl.player_info` for every player is slow on a full server.
local function fits(p, filter, playing, part)
  local want = filter.alive
  if want ~= nil then
    local alive = playing and hl.get(p, "health") > 0 and hl.get(p, "deadflag") == 0
    if alive ~= want then return false end
  end
  want = filter.team
  if want ~= nil and not (playing and TEAMS[hl.get(p, "player_team")] == want) then return false end
  want = filter.bot
  if want ~= nil and core.is_bot(p) ~= want then return false end
  if filter.userid ~= nil and userid_of(p) ~= filter.userid then return false end
  if part == nil and filter.name == nil and filter.hltv == nil and filter.steam_id == nil
    and filter.ip == nil then
    return true
  end
  local i = core.info(p)
  for _, k in ipairs({ "name", "hltv", "steam_id", "ip" }) do
    if filter[k] ~= nil and i[k] ~= filter[k] then return false end
  end
  return part == nil or i.name:lower():find(part, 1, true) ~= nil
end

-- Whether the filter asks no more than what `core.players` knows.
-- The `...` here and below: see fast.lua.
local function is_simple(f, ...)
  return (f.alive == nil or f.alive == true or f.alive == false)
    and f.bot == nil and f.userid == nil and f.name == nil and f.part == nil and f.hltv == nil
    and f.steam_id == nil and f.ip == nil and (f.team == nil or TEAM_NUMBERS[f.team] ~= nil)
end

local quick_players = core.players

-- Takes what comes after the first `count` values away from `list`.
function core.cut(list, count)
  local i = count + 1
  while list[i] ~= nil do
    list[i] = nil
    i = i + 1
  end
end

function hl.players(filter, into, ...)
  if into ~= nil and type(into) ~= "table" then
    error("hl.players: the second argument is a list to write to", 2)
  end
  if quick_players then
    local list
    if filter == nil then
      list = quick_players(nil, nil, nil, into)
    elseif is_simple(filter) then
      list = quick_players(filter.alive, filter.team and TEAM_NUMBERS[filter.team],
        filter.connecting, into)
    end
    if list then return list end
  end
  filter = filter or {}
  local part = filter.part and filter.part:lower()
  local list, count = into or {}, 0
  for p = 1, hl.max_clients() do
    if userid_of(p) then
      local playing = pcall(hl.get, p, "money")
      if (playing or filter.connecting) and fits(p, filter, playing, part) then
        count = count + 1
        list[count] = p
      end
    end
  end
  if into then core.cut(into, count) end
  return list
end

hl.userid = core.userid
hl.identity = core.identity
hl.user_info = core.user_info
hl.set_user_info = core.set_user_info
hl.aim = core.aim

function hl.attacker(player)
  local by = hl.get(player, "dmg_inflictor")
  if not by then return nil end
  local weapon
  if by >= 1 and by <= hl.max_clients() then weapon = hl.get(by, "active_item") end
  return by, weapon, hl.get(player, "last_hit_group")
end

function hl.set_hit_zones(attacker, victim, mask) core.zones(attacker, victim, mask) end
function hl.hit_zones(attacker, victim) return core.zones(attacker, victim) end
function hl.set_silent_steps(player, silent) core.silent(player, silent and true or false) end
function hl.silent_steps(player) return core.silent(player) end
function hl.set_listen(receiver, sender, hears) core.listen(receiver, sender, hears) end
function hl.listens(receiver, sender) return core.listen(receiver, sender) end
function hl.set_no_knives(on) core.no_knives(on and true or false) end
function hl.no_knives() return core.no_knives() end

function hl.thing(ent)
  local t = core.thing(ent)
  if not t then return nil end
  for _, k in ipairs({ "follow", "defuser", "weapon" }) do
    if t[k] == 0 then t[k] = nil end
  end
  if t.next_use then t.last_use = math.max(0, t.next_use - 1) end
  return t
end

local WEAPONS = {}
do
  local rows = [[
1 p228 228compact 600 pistol 2
3 scout scout 2750 rifle 1
4 hegrenade hegren 300 grenade 4
5 xm1014 autoshotgun 3000 shotgun 1
6 c4 c4 0 c4 5
7 mac10 mac10 1400 smg 1
8 aug bullpup 3500 rifle 1
9 smokegrenade sgren 300 grenade 4
10 elite elites 800 pistol 2
11 fiveseven fn57 750 pistol 2
12 ump45 ump45 1700 smg 1
13 sg550 krieg550 4200 rifle 1
14 galil defender 2000 rifle 1
15 famas clarion 2250 rifle 1
16 usp km45 500 pistol 2
17 glock18 9x19mm 400 pistol 2
18 awp magnum 4750 rifle 1
19 mp5navy mp5 1500 smg 1
20 m249 m249 5750 machinegun 1
21 m3 12gauge 1700 shotgun 1
22 m4a1 m4a1 3100 rifle 1
23 tmp mp 1250 smg 1
24 g3sg1 d3au1 5000 rifle 1
25 flashbang flash 200 grenade 4
26 deagle nighthawk 650 pistol 2
27 sg552 krieg552 3500 rifle 1
28 ak47 cv47 2500 rifle 1
29 knife knife 0 knife 3
30 p90 c90 2350 smg 1]]
  for id, name, alias, cost, class, slot in rows:gmatch("(%d+) (%S+) (%S+) (%d+) (%a+) (%d)") do
    local w = { id = tonumber(id), name = "weapon_" .. name, alias = alias,
      cost = tonumber(cost), class = class, slot = tonumber(slot) }
    WEAPONS[w.id], WEAPONS[name], WEAPONS[w.name], WEAPONS[alias] = w, w, w, w
  end
  -- What is bought but is no weapon.
  local extra = [[
31 item_kevlar vest 650 equipment 0
32 item_assaultsuit vesthelm 1000 equipment 0
33 item_thighpack defuser 200 equipment 0
34 nvgs nvgs 1250 equipment 0
35 weapon_shield shield 2200 equipment 1
36 primammo primammo 0 ammo 0
37 secammo secammo 0 ammo 0]]
  for id, name, alias, cost, class, slot in extra:gmatch("(%d+) (%S+) (%S+) (%d+) (%a+) (%d)") do
    local w = { id = tonumber(id), name = name, alias = alias,
      cost = tonumber(cost), class = class, slot = tonumber(slot) }
    WEAPONS[w.id], WEAPONS[name], WEAPONS[alias] = w, w, w
  end
end

function hl.weapon_info(which)
  local w = WEAPONS[type(which) == "string" and which:lower() or which]
  if not w then return nil end
  -- Constants first: `fast.lua` says why.
  local copy = { id = 0, name = "", alias = "", cost = 0, class = "", slot = 0 }
  copy.id, copy.name, copy.alias = w.id, w.name, w.alias
  copy.cost, copy.class, copy.slot = w.cost, w.class, w.slot
  return copy
end

function hl.find_by_owner(classname, owner)
  local e = 0
  while true do
    e = hl.find_entity(e, "classname", classname)
    if e == 0 then return nil end
    if hl.get(e, "owner") == owner then return e end
  end
end

-- The world. A point is {x, y, z}; where an entity is expected too, its origin counts.

local sqrt, abs, cos, pi = math.sqrt, math.abs, math.cos, math.pi
local get, find, find_valid = hl.get, hl.find, hl.valid
local trace, angle_vectors = hl.trace, hl.angle_vectors

local function vec(ent, field) return { get(ent, field) } end

local function point(p)
  if type(p) == "table" then return p end
  return vec(p, "origin")
end

local function length(v) return sqrt(v[1] * v[1] + v[2] * v[2] + v[3] * v[3]) end

local function minus(a, b) return { a[1] - b[1], a[2] - b[2], a[3] - b[3] } end

function hl.length(v) return length(v) end

local function coordinates(p)
  if type(p) == "table" then return p[1], p[2], p[3] end
  return get(p, "origin")
end

function hl.distance(a, b)
  local ax, ay, az = coordinates(a)
  local bx, by, bz = coordinates(b)
  local x, y, z = ax - bx, ay - by, az - bz
  return sqrt(x * x + y * y + z * z)
end

local quick_forward = core.forward

function hl.velocity_by_aim(ent, speed)
  if quick_forward then
    local x, y, z = quick_forward(ent)
    if x then return { x * speed, y * speed, z * speed } end
  end
  local f = angle_vectors(vec(ent, "v_angle"))
  return { f[1] * speed, f[2] * speed, f[3] * speed }
end

function hl.in_view_cone(ent, target, flat)
  local forward = angle_vectors(vec(ent, flat and "angles" or "v_angle"))
  local from = vec(ent, "origin")
  if not flat then
    local ofs = vec(ent, "view_ofs")
    from = { from[1] + ofs[1], from[2] + ofs[2], from[3] + ofs[3] }
  end
  local to = minus(point(target), from)
  if flat then forward[3], to[3] = 0, 0 end
  local len = length(to)
  local dot = 0
  if len > 0 then dot = (to[1] * forward[1] + to[2] * forward[2] + to[3] * forward[3]) / len end
  return dot >= cos(get(ent, "fov") * pi / 360)
end

function hl.in_world(ent)
  local o, v = vec(ent, "origin"), vec(ent, "velocity")
  for i = 1, 3 do
    if o[i] >= 4096 or o[i] <= -4096 or v[i] >= 2000 or v[i] <= -2000 then return false end
  end
  return true
end

function hl.intersects(a, b)
  local amin, amax = vec(a, "absmin"), vec(a, "absmax")
  local bmin, bmax = vec(b, "absmin"), vec(b, "absmax")
  for i = 1, 3 do
    if bmin[i] > amax[i] or bmax[i] < amin[i] then return false end
  end
  return true
end

function hl.center(ent)
  local mins, maxs = vec(ent, "absmin"), vec(ent, "absmax")
  return { (mins[1] + maxs[1]) / 2, (mins[2] + maxs[2]) / 2, (mins[3] + maxs[3]) / 2 }
end

-- Looks from 36 units below `start` to 36 above for the nearest thing ahead. The ray
-- ends at the forward direction times 4000, as map coordinates.
function hl.trace_forward(start, angles, give, ignore)
  give = give or 20
  if give < 0 then give = 20 end
  local f = angle_vectors(angles)
  local ex, ey = f[1] * 4000, f[2] * 4000
  local opts = ignore and ignore ~= 0 and { ignore = ignore } or { monsters = false }
  local best, low, high, x, y = 999999.9, 0, 0, 0, 0
  for dz = -36, 36 do
    local from = { start[1], start[2], start[3] + dz }
    local t = trace(from, { ex, ey, from[3] }, opts)
    local len = length(minus(from, t.pos))
    if abs(len - best) < give then
      high = dz
    elseif len < best then
      best, low, high, x, y = len, dz, dz, t.pos[1], t.pos[2]
    end
  end
  return { x = x, y = y, distance = best, low = low + 36, high = high + 36 }
end

-- The entities of hl.find one by one; those removed on the way are left out.
-- The views of set_view, by the number the camera follows with.
local VIEWS = { third_person = 1, upleft = 2, top = 3 }

function hl.set_view(player, view)
  player = num(player)
  need(core.info(player), "set_view: no such player")
  local mode = VIEWS[view]
  need(mode or view == nil or view == "none",
    "set_view: the views are none, third_person, upleft and top")
  local old = core.camera(player)
  if not mode then
    hl.attach_view(player)
    if old then hl.remove_entity(old) end
    return
  end
  local cam = old
  if not cam then
    -- An entity is sent to clients only with a model; nothing of it is drawn.
    cam = hl.create("info_target", { model = "models/player.mdl",
      fields = { movetype = 8, rendermode = 4, renderamt = 0 },
      origin = { hl.get(player, "origin") } })
  end
  core.camera(player, cam, mode)
  hl.attach_view(player, cam)
end

-- The player a message is for: 0 is everybody.
local function receiver(player, what)
  if player == nil then return 0 end
  player = num(player)
  need(player == 0 or core.info(player), what .. ": no such player", 4)
  return player
end

function hl.set_lights(pattern, player)
  need(pattern == nil or (type(pattern) == "string" and #pattern < 64 and pattern:match("^[a-z]+$")),
    "set_lights: a pattern is 1 to 63 letters from a to z")
  player = receiver(player, "set_lights")
  -- "m" is the light the map was built with.
  pattern = pattern or "m"
  if player == 0 then return hl.light_style(0, pattern) end
  core.send(player, 12, "\0" .. pattern .. "\0")
end

function hl.crosshair(player, pitch, yaw)
  player = receiver(player, "crosshair")
  local function byte(degrees)
    need(type(degrees) == "number" and degrees >= -25 and degrees <= 25,
      "crosshair: an angle is from -25 to 25 degrees", 4)
    degrees = degrees * 5
    degrees = degrees < 0 and math.ceil(degrees) or math.floor(degrees)
    return string.char(degrees % 256)
  end
  core.send(player, 47, byte(pitch) .. byte(yaw))
end

-- The bytes of a whole number, low byte first, and of a coordinate.
local function word(v)
  v = (v < 0 and math.ceil(v) or math.floor(v)) % 65536
  return string.char(v % 256, math.floor(v / 256))
end

local function place(v, what)
  need(type(v) == "number" and v > -4096 and v < 4096, what .. ": a place is three coordinates", 4)
  return word(v * 8)
end

local function byte(v, what)
  need(type(v) == "number" and v >= 0 and v <= 255 and v % 1 == 0,
    what .. ": a whole number from 0 to 255 is expected", 4)
  return string.char(v)
end

function hl.particle(x, y, z, dx, dy, dz, color, count, player)
  player = receiver(player, "particle")
  local function dir(v)
    need(type(v) == "number" and v == v, "particle: a direction is three numbers", 4)
    v = math.max(-128, math.min(127, v * 16))
    return string.char((v < 0 and math.ceil(v) or math.floor(v)) % 256)
  end
  core.send(player, 18, place(x, "particle") .. place(y, "particle") .. place(z, "particle")
    .. dir(dx) .. dir(dy) .. dir(dz) .. byte(count, "particle") .. byte(color, "particle"),
    player == 0 and 2 or 1)
end

function hl.fade_volume(player, percent, out_seconds, hold_seconds, in_seconds)
  player = num(player)
  need(core.info(player), "fade_volume: no such player")
  core.send(player, 48, byte(percent, "fade_volume") .. byte(hold_seconds, "fade_volume")
    .. byte(out_seconds, "fade_volume") .. byte(in_seconds, "fade_volume"))
end

function hl.make_static(ent)
  ent = num(ent)
  local model = hl.get(ent, "model")
  need(ent > hl.max_clients() and model ~= "", "make_static: an entity with a model is expected")
  local x, y, z = hl.get(ent, "origin")
  local pitch, yaw, roll = hl.get(ent, "angles")
  local function angle(v) return string.char(math.floor(v * 256 / 360) % 256) end
  local mode = hl.get(ent, "rendermode") % 256
  local body = word(hl.get(ent, "modelindex")) .. string.char(hl.get(ent, "sequence") % 256,
    math.floor(hl.get(ent, "frame")) % 256) .. word(hl.get(ent, "colormap"))
    .. string.char(hl.get(ent, "skin") % 256) .. place(x, "make_static") .. angle(pitch)
    .. place(y, "make_static") .. angle(yaw) .. place(z, "make_static") .. angle(roll)
    .. string.char(mode)
  if mode ~= 0 then
    local r, g, b = hl.get(ent, "rendercolor")
    body = body .. string.char(math.floor(hl.get(ent, "renderamt")) % 256, math.floor(r) % 256,
      math.floor(g) % 256, math.floor(b) % 256, hl.get(ent, "renderfx") % 256)
  end
  core.send(0, 20, body, nil, 5)
  hl.remove_entity(ent)
end

function hl.decal(x, y, z, name, player)
  player = receiver(player, "decal")
  local index = type(name) == "string" and hl.decal_index(name) or name
  need(type(index) == "number" and index >= 0 and index < 512, "decal: there is no such decal")
  local function coord(v)
    need(type(v) == "number" and v > -4096 and v < 4096, "decal: a place is three coordinates", 4)
    v = v * 8
    v = (v < 0 and math.ceil(v) or math.floor(v)) % 65536
    return string.char(v % 256, math.floor(v / 256))
  end
  -- TE_WORLDDECAL, or TE_WORLDDECALHIGH for an index over one byte.
  local kind = index < 256 and 116 or 117
  core.send(player, 23, string.char(kind) .. coord(x) .. coord(y) .. coord(z)
    .. string.char(index % 256))
end

local CREATE = { keys = true, fields = true, model = true, size = true, origin = true,
  angles = true, velocity = true, touch = true, think = true, blocked = true, use = true }

function hl.create(class, spec)
  spec = spec or {}
  need(type(spec) == "table", "create: a table is expected")
  for k in pairs(spec) do
    need(CREATE[k], "create: there is no setting " .. tostring(k))
  end
  local ent = hl.create_entity(class)
  local function apply(spawned)
    for k, v in pairs(spec.fields or {}) do
      -- The spawn refuses an object that moves or is solid already.
      if not spawned and (k == "solid" or k == "movetype") then
      elseif type(v) == "table" then hl.set(ent, k, unpack(v)) else hl.set(ent, k, v) end
    end
    if spec.model then hl.set_model(ent, spec.model) end
    if spec.size then
      local a, b = spec.size[1], spec.size[2]
      hl.set_size(ent, a[1], a[2], a[3], b[1], b[2], b[3])
    end
    if spec.angles then hl.set_angles(ent, unpack(spec.angles)) end
    if spec.velocity then hl.set_velocity(ent, unpack(spec.velocity)) end
    -- Last: it links the object into the world with its size and solidity.
    if spec.origin then hl.set_origin(ent, unpack(spec.origin)) end
  end
  local ok, err = pcall(function()
    for k, v in pairs(spec.keys or {}) do hl.set_key(ent, k, tostring(v)) end
    apply(false)
    if spec.touch or spec.think or spec.blocked or spec.use then
      hl.on_object(ent, { touch = spec.touch, think = spec.think, blocked = spec.blocked,
        use = spec.use })
    end
  end)
  if not ok then
    hl.remove_entity(ent)
    error("hl.create: " .. tostring(err), 2)
  end
  -- The spawn waits for the end of a frame and puts the class's own values over these, so
  -- they are written once more after it. The second timer is past that point.
  local ref = hl.ref(ent)
  hl.timer(0, function()
    hl.timer(0, function()
      if hl.valid(ref) then apply(true) end
    end)
  end)
  return ent
end

function hl.each(query)
  local list, handles, i = find(query), {}, 0
  for n, e in ipairs(list) do handles[n] = hl.ref(e) end
  return function()
    repeat
      i = i + 1
      if not list[i] then return nil end
    until find_valid(handles[i])
    return list[i]
  end
end

-- Punishments, with the lines a log reader knows.

local function tag(player)
  player = num(player)
  local i = player ~= 0 and core.info(player)
  if not i then return '"Console<0><Console><>"' end
  return fmt('"%s<%d><%s><>"', (i.name:gsub('[%c"]', "")), i.userid, i.steam_id)
end

local function quiet(s) return cut((tostring(s or ""):gsub('[%c";]', " ")), 128) end

-- Text of a player as part of a log line: it cannot end a field or the line.
local function clean(s) return cut((tostring(s or ""):gsub('[%c"]', "")), 128) end

-- Settings that name a file or a folder of the server, or a place players are sent to:
-- such a value can show a file to everybody.
local PLACE_CVARS = {
  motdfile = true, mapcyclefile = true, sv_downloadurl = true, logsdir = true,
  servercfgfile = true, lservercfgfile = true, mapchangecfgfile = true, bannedcfgfile = true,
  listipcfgfile = true, syserror_logfile = true, bot_profile_db = true, sv_skyname = true,
}
-- Settings that decide who has rights.
local RIGHTS_CVARS = {
  th_mode = true, th_show_activity = true, th_reservation = true, th_tempban_maxtime = true,
}

function hl.cvar_secrecy(name)
  name = name:lower()
  if PLACE_CVARS[name] or name:find("pass", 1, true) or name:find("rcon", 1, true)
    or name:find("_key", 1, true) then
    return "secret"
  end
  return RIGHTS_CVARS[name] and "rights" or nil
end

-- A line of the admin log: `Cmd: "who" <what>`. Every value is cleaned.
function hl.log_admin(admin, what, ...)
  local args, n = { ... }, select("#", ...)
  for i = 1, n do args[i] = clean(args[i]) end
  hl.log_message(fmt("Cmd: %s " .. what, tag(admin), unpack(args, 1, n)))
end

function hl.slap(player, damage, by)
  damage = damage or 0
  need(core.info(player), "slap: no such player")
  local health = hl.get(player, "health")
  if health <= 0 then return false end
  hl.log_message(fmt('Cmd: %s slap with %d damage %s', tag(by or 0), damage, tag(player)))
  if damage > 0 and damage >= health then
    hl.kill(player)
    return true
  end
  if damage > 0 then hl.set_health(player, health - damage) end
  local x, y, z = hl.get(player, "velocity")
  local function push() return math.random(50, 180) * (math.random(2) == 1 and 1 or -1) end
  hl.set_velocity(player, x + push(), y + push(), z + 200)
  hl.play_sound(player, "player/pl_pain" .. math.random(5, 7) .. ".wav")
  return true
end

function hl.slay(player, by)
  need(core.info(player), "slay: no such player")
  hl.log_message(fmt('Cmd: %s slay %s', tag(by or 0), tag(player)))
  hl.kill(player)
end

function hl.kick(player, reason, by)
  need(core.info(player), "kick: no such player")
  reason = quiet(reason)
  hl.log_message(fmt('Kick: %s kick %s (reason "%s")', tag(by or 0), tag(player), reason))
  hl.drop_client(player, reason ~= "" and ("Kicked: " .. reason) or "Kicked")
end

-- The filters of the players who are dropped first.
local unwritten = {}

-- The plugin or its map ends: its timers may not run any more.
local function write_waiting()
  while unwritten[1] do table.remove(unwritten, 1)() end
end

function hl.ban(who, opts)
  opts = opts or {}
  who = num(who)
  local minutes = floor(math.max(0, tonumber(opts.minutes) or 0))
  local reason = quiet(opts.reason)
  local info = type(who) == "number" and core.info(who)
  local target, id, ip
  if info then
    target, id, ip = tag(who), info.steam_id, info.ip
  else
    need(type(who) == "string", "ban: a player, a SteamID or an address is expected")
    if who:match("^%d+%.%d+%.%d+%.%d+$") then
      ip = who
    else
      need(who:match("^STEAM_%d+:%d+:%d+$") or who:match("^VALVE_%d+:%d+:%d+$"),
        "ban: a player, a SteamID or an address is expected")
      id = who
    end
    target = '"' .. who .. '"'
  end
  local by_ip = opts.ip or not (id and id:match("^%a+_%d+:%d+:%d+$"))
  if by_ip and not ip then return false end
  hl.log_message(fmt('Ban: %s ban and kick %s (minutes "%d") (reason "%s")',
    tag(opts.by or 0), target, minutes, reason))
  if info then
    hl.drop_client(who, reason ~= "" and ("Banned: " .. reason) or "Banned")
  end
  local function list()
    if by_ip then
      hl.server_command("addip", minutes, ip)
      if minutes == 0 then hl.server_command("writeip") end
    else
      hl.server_command("banid", minutes, id)
      if minutes == 0 then hl.server_command("writeid") end
    end
  end
  -- A player on the server goes first: the ban command drops with its own text.
  if info then
    unwritten[#unwritten + 1] = list
    hl.timer(0, write_waiting)
  else
    list()
  end
  return true
end

-- Languages.

local own_phrases, own_count = {}, 0

-- The phrases of the languages that have any: the files are read once.
local file_phrases = {}

local function phrase(code, key)
  local own = own_phrases[code]
  if own and own[key] then return own[key] end
  local file = file_phrases[code]
  if file == nil then
    file = core.phrases(code) or false
    file_phrases[code] = file
  end
  return file and file[key] or nil
end

-- `core.settings` is there for compiled code only.
local language_set, set_at = nil, nil

local function default_language()
  local at = core.settings and core.settings()
  if at and at == set_at then return language_set end
  local d = core.setting("language")
  language_set, set_at = type(d) == "string" and d:lower() or "en", at
  return language_set
end

function hl.languages()
  local seen, list = {}, {}
  for _, source in ipairs({ core.phrases(), own_phrases }) do
    for code in pairs(source) do
      if not seen[code] then
        seen[code] = true
        list[#list + 1] = code
      end
    end
  end
  table.sort(list)
  return list
end

function hl.has_language(code)
  if own_phrases[code] ~= nil then return true end
  local file = file_phrases[code]
  if file == nil then
    file = core.phrases(code) or false
    file_phrases[code] = file
  end
  return file ~= false
end

function hl.has_phrase(key, code)
  return phrase(code or "en", key) ~= nil
end

function hl.add_phrases(code, list)
  need(type(code) == "string" and type(list) == "table", "add_phrases takes a language and a table")
  code = code:lower()
  own_phrases[code] = own_phrases[code] or {}
  for k, v in pairs(list) do
    if not own_phrases[code][k] then
      need(own_count < MAX_LIST * 4, "add_phrases: too many phrases")
      own_count = own_count + 1
    end
    own_phrases[code][k] = tostring(v)
  end
end

function hl.language(player)
  if player ~= 0 then
    local code = core.user_info(player, "lang")
    if code ~= "" then
      code = code:lower()
      if hl.has_language(code) then return code end
    end
  end
  return default_language()
end

-- A text with places, as { text, name, text, name, ..., text }.
local MAX_TEMPLATES = 512
local templates, template_count = {}, 0

local function template(text)
  local parts, at = {}, 1
  for from, name, to in text:gmatch("(){([%w_]+)}()") do
    parts[#parts + 1], parts[#parts + 2] = text:sub(at, from - 1), name
    at = to
  end
  parts[#parts + 1] = text:sub(at)
  if template_count == MAX_TEMPLATES then templates, template_count = {}, 0 end
  templates[text], template_count = parts, template_count + 1
  return parts
end

local function translate(code, key, ...)
  local text = phrase(code, key) or phrase(default_language(), key) or phrase("en", key) or key
  if type(text) == "number" then text = tostring(text) end
  if not text:find("{", 1, true) then return text end
  local args, n = { ... }, select("#", ...)
  local named = n == 1 and type(args[1]) == "table" and args[1]
  local parts = templates[text] or template(text)
  local out = parts[1]
  for i = 2, #parts, 2 do
    local name, v = parts[i], nil
    if named then v = named[tonumber(name) or name] else v = args[tonumber(name)] end
    if v == nil then
      v = "{" .. name .. "}"
    else
      v = tostring(v)
      if v:find("[%z\1-\4]") then v = v:gsub("[%z\1-\4]", "") end
    end
    out = out .. v .. parts[i + 1]
  end
  return out
end

function hl.t(player, key, ...)
  return translate(hl.language(player), key, ...)
end

function hl.say_t(player, key, ...)
  local args, n = { ... }, select("#", ...)
  each(player, function(p) hl.chat(p, hl.t(p, key, unpack(args, 1, n))) end)
end

function hl.center_t(player, key, ...)
  local args, n = { ... }, select("#", ...)
  each(player, function(p) hl.center_print(p, hl.t(p, key, unpack(args, 1, n))) end)
end

-- Time.

hl.clock = core.now

function hl.date(format, time)
  return core.date(format or "%m/%d/%Y - %H:%M:%S", time or core.now())
end

function hl.mktime(t)
  return core.mktime(t.year, t.month, t.day, t.hour or 0, t.min or 0, t.sec or 0)
end

local PARTS = { Y = "year", m = "month", d = "day", H = "hour", M = "min", S = "sec" }

function hl.parse_time(text, format)
  local order = {}
  local pattern = (format or "%m/%d/%Y - %H:%M:%S"):gsub("[%^%$%(%)%.%[%]%*%+%-%?]", "%%%0")
  pattern = pattern:gsub("%%(%a)", function(c)
    order[#order + 1] = assert(PARTS[c], "hl.parse_time: unknown part %" .. c)
    return "(%d+)"
  end)
  local found = { text:match("^" .. pattern .. "$") }
  if #found == 0 or #found ~= #order then return nil end
  local now = core.now()
  local t = { year = tonumber(core.date("%Y", now)), month = tonumber(core.date("%m", now)),
    day = tonumber(core.date("%d", now)) }
  for i, part in ipairs(order) do t[part] = tonumber(found[i]) end
  return hl.mktime(t)
end

function hl.time_left()
  local limit = hl.cvar_number("mp_timelimit")
  if limit <= 0 then return nil end
  -- The limit counts from the last full restart of the game, where the game says when.
  local ok, start = pcall(hl.rules_get, "game_start_time")
  return math.max(0, (ok and start or 0) + limit * 60 - hl.time())
end

local UNITS = { { 604800, "week" }, { 86400, "day" }, { 3600, "hour" }, { 60, "minute" }, { 1, "second" } }

function hl.time_length(seconds, player)
  local parts, left = {}, floor(math.max(0, seconds))
  for _, u in ipairs(UNITS) do
    local n = floor(left / u[1])
    left = left - n * u[1]
    if n > 0 or (u[1] == 1 and #parts == 0) then
      local key = "th." .. u[2] .. (n == 1 and "" or "s")
      local word = hl.t(player or 0, key)
      if word == key then word = u[2] .. (n == 1 and "" or "s") end
      parts[#parts + 1] = n .. " " .. word
    end
  end
  return table.concat(parts, " ")
end

local timers = {}

local function stop(t)
  if t.stopped then return end
  t.stopped = true
  hl.cancel_timer(t.id)
  for i, other in ipairs(timers) do
    if other == t then
      table.remove(timers, i)
      break
    end
  end
end

local function dead(t)
  return (t.player and userid_of(t.player) ~= t.userid)
    or (t.until_map_end and core.map() ~= t.map)
end

local function arm(t)
  local poll = t.before_end or t.after_start
  t.id = hl.timer(poll and 0.5 or t.delay, function()
    if dead(t) then return stop(t) end
    if poll then
      if t.fired == core.map() then return end
      if t.before_end then
        local left = hl.time_left()
        if not left or left > t.delay then return end
      elseif hl.time() < t.delay then
        return
      end
      t.fired = core.map()
    end
    if t.count then
      t.count = t.count - 1
      if t.count <= 0 then stop(t) end
    end
    t.run(t)
  end, true)
end

-- Call inside a hook or callback: the timer needs the running map.
function hl.every(spec)
  need(type(spec) == "table" and type(spec.run) == "function" and tonumber(spec.delay),
    "every takes a table with delay and run")
  need(#timers < MAX_LIST, "every: too many timers")
  local t = { name = spec.name, delay = math.max(0.1, spec.delay), count = spec.count,
    run = spec.run, player = spec.player, until_map_end = spec.until_map_end,
    before_end = spec.before_map_end, after_start = spec.after_map_start }
  if t.player then
    t.userid = userid_of(t.player)
    need(t.userid, "every: no such player")
  end
  t.map = core.map()
  timers[#timers + 1] = t
  arm(t)
  return t
end

local function matching(which)
  local found = {}
  for i = #timers, 1, -1 do
    local t = timers[i]
    if dead(t) then
      stop(t)
    elseif t == which or (type(which) == "string" and t.name == which) then
      table.insert(found, 1, t)
    end
  end
  return found
end

function hl.find_timer(name) return matching(name)[1] end

function hl.stop_timer(which)
  local found = matching(which)
  for _, t in ipairs(found) do stop(t) end
  return #found
end

function hl.change_timer(which, delay)
  local found = matching(which)
  for _, t in ipairs(found) do
    t.delay = math.max(0.1, delay)
    hl.cancel_timer(t.id)
    arm(t)
  end
  return #found
end

-- Text.

hl.DEFAULT, hl.TEAM, hl.GREEN = "\1", "\3", "\4"

local TEAM_NAMES = { t = "TERRORIST", ct = "CT", spectator = "SPECTATOR" }
local COLOR_TEAMS = { red = "TERRORIST", blue = "CT", grey = "SPECTATOR" }

local function team_info(to, player, name)
  local w = hl.writer(64)
  w:byte(player)
  w:string(name)
  core.send(to, "TeamInfo", w:bytes())
end

-- A chat line whose `hl.TEAM` parts have the named color: "red", "blue" or "grey".
function hl.chat_color(player, text, color)
  need(not color or COLOR_TEAMS[color], "chat_color: red, blue or grey")
  local team = color and COLOR_TEAMS[color]
  if text:byte(1) == nil or text:byte(1) > 4 then text = "\1" .. text end
  text = cut(text, 173)
  each(player, function(p)
    local info = hl.player_info(p)
    if not info then return end
    local own = TEAM_NAMES[info.team] or "UNASSIGNED"
    if team then team_info(p, p, team) end
    local w = hl.writer(256)
    w:byte(p)
    -- The format "%s1" of every client: no `%` or `#` of the text is read as one.
    w:string("#Spec_PlayerItem")
    w:string(text)
    core.send(p, "SayText", w:bytes())
    if team then team_info(p, p, own) end
  end)
end

local function fixed(v, scale, low, high)
  return math.max(low, math.min(high, floor(v * scale)))
end

local function rgb(w, c)
  w:byte(c[1] % 256)
  w:byte(c[2] % 256)
  w:byte(c[3] % 256)
end

local function hud_options(opts)
  opts = opts or {}
  return {
    x = opts.x or -1, y = opts.y or 0.35, color = opts.color or { 200, 100, 0 },
    color2 = opts.color2 or { 255, 255, 250 }, effect = opts.effect or 0,
    fxtime = opts.fxtime or 6, hold = opts.hold or 12, fadein = opts.fadein or 0.1,
    fadeout = opts.fadeout or 0.2, channel = opts.channel, slot = opts.slot, big = opts.big,
  }
end

local function channel_of(o)
  if o.slot then return core.hud(tostring(o.slot)) end
  return fixed(o.channel or 1, 1, 1, 4)
end

function hl.hud(player, text, opts)
  local o = hud_options(opts)
  if o.big then
    text = cut(text, 127)
    local w = hl.writer(256)
    w:byte(#text + 31)
    w:byte(6)
    w:byte(o.effect)
    w:long(o.color[1] % 256 * 65536 + o.color[2] % 256 * 256 + o.color[3] % 256)
    for _, v in ipairs({ o.x, o.y, o.fadein, o.fadeout, o.hold, o.fxtime }) do w:float(v) end
    w:string(text)
    local body = w:bytes()
    return each(player, function(p) core.send(p, 51, body) end)
  end
  local w = hl.writer(600)
  w:byte(29)
  w:byte(channel_of(o))
  w:short(fixed(o.x, 8192, -32768, 32767))
  w:short(fixed(o.y, 8192, -32768, 32767))
  w:byte(o.effect)
  rgb(w, o.color)
  w:byte(0)
  rgb(w, o.color2)
  w:byte(0)
  for _, v in ipairs({ o.fadein, o.fadeout, o.hold }) do w:short(fixed(v, 256, 0, 65535)) end
  if o.effect == 2 then w:short(fixed(o.fxtime, 256, 0, 65535)) end
  w:string(cut(text, 479))
  local body = w:bytes()
  each(player, function(p) core.send(p, 23, body) end)
end

function hl.clear_hud(player, slot)
  hl.hud(player, "", { slot = type(slot) == "string" and slot or nil, channel = tonumber(slot), hold = 0 })
end

-- The window of the message of the day.
function hl.motd(player, text, title)
  text = cut(text, 1536)
  each(player, function(p)
    local function named(name)
      local w = hl.writer(80)
      w:string(cut(name, 63))
      core.send(p, "ServerName", w:bytes())
    end
    if title then named(title) end
    local rest = text
    repeat
      local part = cut(rest, 175)
      rest = rest:sub(#part + 1)
      local w = hl.writer(200)
      w:byte(rest == "" and 1 or 0)
      w:string(part)
      core.send(p, "MOTD", w:bytes())
    until rest == "" or part == ""
    if title then named(hl.get_cvar("hostname") or "") end
  end)
end

function hl.death_message(killer, victim, headshot, weapon)
  killer, victim = num(killer), num(victim)
  local w = hl.writer(64)
  w:byte(killer)
  w:byte(victim)
  w:byte(headshot and 1 or 0)
  w:string(((weapon or "world"):gsub("^weapon_", "")))
  core.send(0, "DeathMsg", w:bytes())
end

-- Tells everybody what an admin did. th.toml: show_activity = "name", "anonymous" or "off".
function hl.show_activity(admin, text, ...)
  local mode = hl.get_cvar("th_show_activity")
  if not mode or mode == "" then mode = core.setting("show_activity") or "name" end
  if mode == "off" or mode == false then return end
  local i = admin ~= 0 and core.info(admin)
  local who = mode == "name" and (i and i.name:gsub("[%z\1-\4]", "") or "CONSOLE")
  local args, n = { ... }, select("#", ...)
  each(0, function(p)
    local head = hl.t(p, "th.admin")
    if head == "th.admin" then head = "ADMIN" end
    if who then head = head .. " " .. who end
    local body = hl.has_phrase(text) and hl.t(p, text, unpack(args, 1, n)) or text
    hl.chat(p, head .. ": " .. body)
  end)
end

-- Menus.

local open, poll_id = {}, nil
local Menu = {}
Menu.__index = Menu

local function finish(player, reason)
  local s = open[player]
  if not s then return end
  open[player] = nil
  local on_close = s.menu.on_close
  if on_close then guard(on_close, player, reason, s.menu) end
end

local function ended(player, s)
  if userid_of(player) ~= s.userid then return "left" end
  if core.map() ~= s.map then return "map" end
  if s.serial ~= core.menu_serial(player) then return "replaced" end
  local ok, game = pcall(hl.get, player, "menu")
  if ok then
    if game ~= s.game_menu then
      -- 15 is the game's own word for "a plugin's menu".
      if game ~= 0 and game ~= 15 then return "replaced" end
      s.game_menu = game
    end
    if s.alive and hl.get(player, "health") <= 0 then return "dead" end
  end
  if s.deadline and hl.time() >= s.deadline then return "timeout" end
end

local function poll()
  -- on_close may open menus, so the table is walked before the first of them runs.
  local over = {}
  for player, s in pairs(open) do
    local why = ended(player, s)
    if why then over[#over + 1] = { player, s, why } end
  end
  for _, m in ipairs(over) do
    if open[m[1]] == m[2] then finish(m[1], m[3]) end
  end
  if not next(open) and poll_id then
    hl.cancel_timer(poll_id)
    poll_id = nil
  end
end

local function allowed(player, item)
  if item.right and not hl.has_right(player, item.right) then return false end
  if item.enabled ~= nil then
    if type(item.enabled) ~= "function" then return item.enabled and true or false end
    local ok, yes = pcall(item.enabled, player, item)
    if not ok then hl.log("error: " .. tostring(yes)) end
    return ok and yes and true or false
  end
  return true
end

local raw_show_menu = hl.show_menu

function hl.show_menu(player, keys, seconds, text)
  each(player, function(p) core.menu_claim(p) end)
  return raw_show_menu(player, keys, seconds, text)
end

local function label(player, key)
  local t = hl.t(player, "th." .. key)
  if t == "th." .. key then return (key:gsub("^%l", string.upper)) end
  return t
end

-- An item's text; a function is asked only when its page is shown.
local function item_text(player, item)
  local text = item.text
  if type(text) == "function" then
    local ok, made = pcall(text, player, item)
    if not ok then hl.log("error: " .. tostring(made)) end
    text = ok and made or nil
  end
  return tostring(text or "")
end

local function render(player, s)
  local menu = s.menu
  local shown = {}
  -- Only an item that hides has to be asked about before the pages are known.
  for index, item in ipairs(menu.items) do
    local plain = item.blank or item.label
    if plain or not (item.hide or menu.hide) or allowed(player, item) then
      shown[#shown + 1] = { index = index, item = item }
    end
  end
  local choices = 0
  for _, row in ipairs(shown) do
    if not (row.item.blank or row.item.label) then choices = choices + 1 end
  end
  local size = menu.page_size or (choices > 9 and 7 or 9)
  size = math.max(1, math.min(size, 9))
  -- With more than one page, 8 and 9 turn the page.
  if choices > size then size = math.min(size, 7) end
  local pages, n = { {} }, 0
  for _, row in ipairs(shown) do
    local choice = not (row.item.blank or row.item.label)
    if choice and n == size then
      pages[#pages + 1], n = {}, 0
    end
    if choice then n = n + 1 end
    table.insert(pages[#pages], row)
  end
  s.page = math.max(1, math.min(s.page, #pages))
  local rows = pages[s.page]
  local out = { "\\y" .. cut(menu.title or "", 96) }
  if #pages > 1 then out[1] = out[1] .. fmt(" %d/%d", s.page, #pages) end
  out[#out + 1] = "\\w"
  local keys, mask, key = {}, 0, 0
  for _, row in ipairs(rows) do
    local item = row.item
    if item.blank then
      out[#out + 1] = ""
    elseif item.label then
      out[#out + 1] = cut(item.label, 64)
    else
      key = key + 1
      local ok = allowed(player, item)
      local text = cut(item_text(player, item), 48)
      if ok then
        keys[key] = row.index
        mask = bit.bor(mask, bit.lshift(1, key - 1))
        out[#out + 1] = fmt("\\r%d.\\w %s", key, text)
      else
        out[#out + 1] = fmt("\\d%d. %s\\w", key, text)
      end
    end
  end
  out[#out + 1] = ""
  local function control(n, name, on)
    if on then
      mask = bit.bor(mask, bit.lshift(1, n - 1))
      out[#out + 1] = fmt("\\r%d.\\w %s", n % 10, label(player, name))
    end
  end
  if #pages > 1 then
    control(8, "back", s.page > 1)
    control(9, "next", s.page < #pages)
  end
  control(10, "exit", menu.exit ~= false)
  s.keys, s.paged = keys, #pages > 1
  if mask == 0 then mask = 512 end
  local left = s.deadline and math.max(1, math.ceil(s.deadline - hl.time())) or -1
  s.serial = core.menu_claim(player)
  raw_show_menu(player, mask, left, cut(table.concat(out, "\n") .. "\n", 500))
end

-- Shows the menu; it closes by itself after `seconds`, when that is given.
function Menu:show(player, seconds, page)
  player = num(player)
  local userid = userid_of(player)
  if not userid then return false end
  finish(player, "replaced")
  local ok, game = pcall(hl.get, player, "menu")
  local s = { menu = self, page = page or 1, userid = userid, map = core.map(),
    game_menu = ok and game or 0, alive = ok and hl.get(player, "health") > 0,
    deadline = seconds and seconds > 0 and hl.time() + seconds or nil }
  open[player] = s
  render(player, s)
  poll_id = poll_id or hl.timer(0.1, poll, true)
  return true
end

function Menu:close(player)
  if not open[player] or open[player].menu ~= self then return false end
  core.menu_claim(player)
  raw_show_menu(player, 0, 0, "\n")
  finish(player, "closed")
  return true
end

function Menu:add(item)
  need(#self.items < MAX_LIST, "menu: too many items")
  self.items[#self.items + 1] = item
  return #self.items
end

function hl.menu(spec)
  need(type(spec) == "table", "menu takes a table")
  spec.items = spec.items or {}
  need(#spec.items <= MAX_LIST, "menu: too many items")
  return setmetatable(spec, Menu)
end

function hl.menu_open(player)
  player = num(player)
  local s = open[player]
  if s and not ended(player, s) then return s.menu, s.page end
end

-- A menu of players. A choice reaches only the player who was listed.
function hl.player_menu(spec)
  local items = {}
  -- The name is read when its page is shown, and only for the player who was listed.
  local function name(_, item)
    if userid_of(item.player) ~= item.userid then return "-" end
    return (core.user_info(item.player, "name"):gsub("\\", ""))
  end
  for _, p in ipairs(hl.players(spec.players)) do
    items[#items + 1] = { text = name, player = p, userid = userid_of(p) }
  end
  local select = spec.on_select
  return hl.menu({ title = spec.title, items = items, on_close = spec.on_close,
    on_select = function(player, item, _, menu)
      if userid_of(item.player) == item.userid then
        if select then select(player, item.player, menu) end
      elseif spec.on_close then
        spec.on_close(player, "gone", menu)
      end
    end })
end

-- A menu is built and drawn once for a key: the JIT would cost more than it saves.
for _, fn in ipairs({ hl.player_info, hl.player_menu, hl.menu, Menu.show, render,
  item_text, allowed, label, cut }) do
  core.interpret(fn)
end

local function menu_key(player, key)
  local s = open[player]
  if not s then return end
  local why = ended(player, s)
  if why then return finish(player, why) end
  if key == 10 then return finish(player, "exit") end
  if s.paged and (key == 8 or key == 9) then
    s.page = s.page + (key == 9 and 1 or -1)
    return render(player, s)
  end
  local index = s.keys[key]
  local item = index and s.menu.items[index]
  if not item then return render(player, s) end
  if not allowed(player, item) then return render(player, s) end
  open[player] = nil
  local select = item.on_select or s.menu.on_select
  if select then select(player, item, index, s.menu) end
end

-- One event of one class: the handle stops and starts the handler.
local Handle = {}
Handle.__index = Handle
function Handle:stop() core.switch(self.id, false) end
function Handle:start() core.switch(self.id, true) end

local function class_hook(what, class, event, opts, fn)
  if fn == nil then fn, opts = opts, nil end
  need(type(class) == "string", what .. " needs a class name")
  need(type(event) == "string", what .. " needs an event name")
  need(opts == nil or type(opts) == "table", what .. ": the options are a table")
  need(type(fn) == "function", what .. " needs a function")
  local id = core.on_class(class, event, opts and opts.post and true or false, fn)
  return setmetatable({ id = id }, Handle)
end

function hl.on_class(class, event, opts, fn)
  return (class_hook("on_class", class, event, opts, fn))
end

function hl.on_player_event(event, opts, fn)
  return (class_hook("on_player_event", "player", event, opts, fn))
end

return menu_key, write_waiting
