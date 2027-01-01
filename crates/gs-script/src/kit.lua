-- `hl.fx`, `hl.screen`, `hl.sound`, a player's weapons, and code that waits. `core` is what
-- Rust gives only to this file.
local hl, core = ...

local type, error, pcall, setmetatable, tostring = type, error, pcall, setmetatable, tostring
local char, floor, traceback = string.char, math.floor, core.traceback
local create, resume, yield, running, status =
  coroutine.create, coroutine.resume, coroutine.yield, coroutine.running, coroutine.status

local function need(ok, what, level)
  if not ok then error("hl." .. what, level or 3) end
end

local NONE = {}
local WHITE = { 255, 255, 255 }

-- What the effects are made of. The level of the errors is the line of the plugin.

local function options(o, what)
  need(o == nil or type(o) == "table", what .. ": the options are a table", 4)
  return o or NONE
end

-- A number in one byte: `v` times `times`, held between 0 and 255.
local function byte(v, default, times, what)
  if v == nil then v = default end
  need(type(v) == "number" and v == v, what .. ": a number is expected", 4)
  v = floor(v * (times or 1) + 0.5)
  return v < 0 and 0 or v > 255 and 255 or v
end

-- A number in two bytes, low byte first, held between 0 and 32767.
local function short(v, default, times, what)
  if v == nil then v = default end
  need(type(v) == "number" and v == v, what .. ": a number is expected", 4)
  v = floor(v * (times or 1) + 0.5)
  v = v < 0 and 0 or v > 32767 and 32767 or v
  return char(v % 256, floor(v / 256))
end

local function coord(v)
  v = floor(v * 8) % 65536
  return v % 256, floor(v / 256)
end

local function place_bytes(x, y, z, what)
  need(type(x) == "number" and type(y) == "number" and type(z) == "number"
    and x > -4096 and x < 4096 and y > -4096 and y < 4096 and z > -4096 and z < 4096,
    what .. ": three numbers between -4096 and 4096 are expected", 4)
  local a, b = coord(x)
  local c, d = coord(y)
  local e, f = coord(z)
  return char(a, b, c, d, e, f)
end

-- A place: a point, or the middle of an entity.
local function point(at, what)
  if type(at) ~= "table" then
    need(at ~= nil, what .. ": a place is {x, y, z} or an entity", 4)
    at = hl.center(at)
  end
  return at
end

local function place(at, what)
  return place_bytes(at[1], at[2], at[3], what)
end

local function color(o, default, what)
  local c = o.color or default
  need(type(c) == "table", what .. ": a color is {red, green, blue}", 4)
  return byte(c[1], 0, 1, what), byte(c[2], 0, 1, what), byte(c[3], 0, 1, what)
end

-- The two bytes of a model or sprite that the map loaded.
local function model(which, default, what)
  which = which or default
  local index = type(which) == "string" and core.model_index(which) or which
  need(type(index) == "number", what .. ": " .. tostring(which)
    .. " is not loaded, see hl.precache_model", 4)
  return char(index % 256, floor(index / 256))
end

-- Sends the effect to the player `to` or, without one, to everybody who could see `at`.
-- Without a place too it goes to everybody.
local function show(o, at, bytes, what)
  local to = o.to
  if to ~= nil then to = hl.ent(to) end
  if to and to ~= 0 then
    need(core.info(to), what .. ": no such player", 4)
    core.send(to, 23, bytes, nil, 1)
  elseif at and not to then
    core.send(0, 23, bytes, nil, 3, at[1], at[2], at[3])
  else
    core.send(0, 23, bytes, nil, 2)
  end
end

local fx = {}
hl.fx = fx

local BEAM = "sprites/laserbeam.spr"

-- What all beams end with. The width of a ring counts in units, that of a beam in tenths.
local function look(o, wide, what)
  local r, g, b = color(o, WHITE, what)
  return model(o.sprite, BEAM, what) .. char(byte(o.frame, 0, 1, what),
    byte(o.fps, 0, 10, what), byte(o.life, 1, 10, what), byte(o.width, wide and 16 or 2,
    wide and 1 or 10, what), byte(o.noise, 0, 1, what), r, g, b,
    byte(o.brightness, 255, 1, what), byte(o.speed, 0, 10, what))
end

local function entity_bytes(ent)
  ent = hl.ent(ent)
  return char(ent % 256, floor(ent / 256))
end

function fx.beam(from, to, opts)
  local o = options(opts, "fx.beam")
  local tail = look(o, false, "fx.beam")
  if type(from) == "table" and type(to) ~= "table" then from, to = to, from end
  local at = point(from, "fx.beam")
  if type(from) == "table" then
    show(o, at, "\0" .. place(from, "fx.beam") .. place(to, "fx.beam") .. tail, "fx.beam")
  elseif type(to) == "table" then
    show(o, at, "\1" .. entity_bytes(from) .. place(to, "fx.beam") .. tail, "fx.beam")
  else
    need(to ~= nil, "fx.beam: a place is {x, y, z} or an entity")
    show(o, at, "\8" .. entity_bytes(from) .. entity_bytes(to) .. tail, "fx.beam")
  end
end

local RING = { cylinder = "\21", disk = "\20", torus = "\19" }

function fx.ring(at, radius, opts)
  local o = options(opts, "fx.ring")
  local kind = RING[o.shape or "cylinder"]
  need(kind, "fx.ring: shape is cylinder, disk or torus")
  need(type(radius) == "number", "fx.ring: a radius is expected")
  at = point(at, "fx.ring")
  show(o, at, kind .. place(at, "fx.ring")
    .. place_bytes(at[1], at[2], math.min(at[3] + radius, 4095), "fx.ring")
    .. look(o, true, "fx.ring"), "fx.ring")
end

function fx.trail(ent, opts)
  local o = options(opts, "fx.trail")
  local r, g, b = color(o, WHITE, "fx.trail")
  show(o, nil, "\22" .. entity_bytes(ent) .. model(o.sprite, BEAM, "fx.trail")
    .. char(byte(o.life, 1, 10, "fx.trail"), byte(o.width, 4, 1, "fx.trail"), r, g, b,
    byte(o.brightness, 255, 1, "fx.trail")), "fx.trail")
end

function fx.stop_beams(ent, opts)
  show(options(opts, "fx.stop_beams"), nil, "\99" .. entity_bytes(ent), "fx.stop_beams")
end

function fx.explosion(at, opts)
  local o = options(opts, "fx.explosion")
  at = point(at, "fx.explosion")
  local flags = (o.light == false and 2 or 0) + (o.sound == false and 4 or 0)
    + (o.particles == false and 8 or 0)
  show(o, at, "\3" .. place(at, "fx.explosion")
    .. model(o.sprite, "sprites/zerogxplode.spr", "fx.explosion")
    .. char(byte(o.scale, 2.5, 10, "fx.explosion"), byte(o.fps, 15, 1, "fx.explosion"), flags),
    "fx.explosion")
end

function fx.sprite(at, opts)
  local o = options(opts, "fx.sprite")
  at = point(at, "fx.sprite")
  show(o, at, "\17" .. place(at, "fx.sprite")
    .. model(o.sprite, "sprites/zerogxplode.spr", "fx.sprite")
    .. char(byte(o.scale, 1, 10, "fx.sprite"), byte(o.brightness, 255, 1, "fx.sprite")),
    "fx.sprite")
end

function fx.glow(at, opts)
  local o = options(opts, "fx.glow")
  at = point(at, "fx.glow")
  show(o, at, "\23" .. place(at, "fx.glow") .. model(o.sprite, "sprites/ledglow.spr", "fx.glow")
    .. char(byte(o.life, 1, 10, "fx.glow"), byte(o.scale, 1, 10, "fx.glow"),
    byte(o.brightness, 200, 1, "fx.glow")), "fx.glow")
end

function fx.smoke(at, opts)
  local o = options(opts, "fx.smoke")
  at = point(at, "fx.smoke")
  show(o, at, "\5" .. place(at, "fx.smoke") .. model(o.sprite, "sprites/steam1.spr", "fx.smoke")
    .. char(byte(o.scale, 2, 10, "fx.smoke"), byte(o.fps, 10, 1, "fx.smoke")), "fx.smoke")
end

function fx.fire(at, opts)
  local o = options(opts, "fx.fire")
  at = point(at, "fx.fire")
  -- Some of the sprites rise, they play over and over, and they shine.
  show(o, at, "\123" .. place(at, "fx.fire") .. short(o.radius, 60, 1, "fx.fire")
    .. model(o.sprite, "sprites/fexplo1.spr", "fx.fire")
    .. char(byte(o.count, 10, 1, "fx.fire"), 38, byte(o.life, 2, 10, "fx.fire")), "fx.fire")
end

function fx.light(at, opts)
  local o = options(opts, "fx.light")
  local r, g, b = color(o, WHITE, "fx.light")
  at = point(at, "fx.light")
  show(o, at, "\27" .. place(at, "fx.light") .. char(byte(o.radius, 200, 0.1, "fx.light"),
    r, g, b, byte(o.life, 1, 10, "fx.light"), byte(o.decay, 0, 0.1, "fx.light")), "fx.light")
end

local function simple(kind, at, opts, what)
  local o = options(opts, what)
  at = point(at, what)
  show(o, at, kind .. place(at, what), what)
end

function fx.sparks(at, opts) return simple("\9", at, opts, "fx.sparks") end
function fx.teleport(at, opts) return simple("\11", at, opts, "fx.teleport") end
function fx.gunshot(at, opts) return simple("\2", at, opts, "fx.gunshot") end

function fx.ricochet(at, opts)
  local o = options(opts, "fx.ricochet")
  at = point(at, "fx.ricochet")
  show(o, at, "\111" .. place(at, "fx.ricochet") .. char(byte(o.scale, 1, 10, "fx.ricochet")),
    "fx.ricochet")
end

function fx.blood(at, opts)
  local o = options(opts, "fx.blood")
  at = point(at, "fx.blood")
  show(o, at, "\115" .. place(at, "fx.blood") .. model(nil, "sprites/bloodspray.spr", "fx.blood")
    .. model(nil, "sprites/blood.spr", "fx.blood")
    .. char(byte(o.palette, 247, 1, "fx.blood"), byte(o.scale, 10, 1, "fx.blood")), "fx.blood")
end

function fx.tracer(from, to, opts)
  local o = options(opts, "fx.tracer")
  from, to = point(from, "fx.tracer"), point(to, "fx.tracer")
  show(o, from, "\6" .. place(from, "fx.tracer") .. place(to, "fx.tracer"), "fx.tracer")
end

function fx.burst(at, opts)
  local o = options(opts, "fx.burst")
  at = point(at, "fx.burst")
  show(o, at, "\122" .. place(at, "fx.burst") .. short(o.radius, 50, 1, "fx.burst")
    .. char(byte(o.palette, 250, 1, "fx.burst"), byte(o.life, 1, 10, "fx.burst")), "fx.burst")
end

function fx.implosion(at, opts)
  local o = options(opts, "fx.implosion")
  at = point(at, "fx.implosion")
  show(o, at, "\14" .. place(at, "fx.implosion") .. char(byte(o.radius, 100, 1, "fx.implosion"),
    byte(o.count, 40, 1, "fx.implosion"), byte(o.life, 0.5, 10, "fx.implosion")), "fx.implosion")
end

function fx.fountain(from, to, opts)
  local o = options(opts, "fx.fountain")
  from, to = point(from, "fx.fountain"), point(to, "fx.fountain")
  show(o, from, "\15" .. place(from, "fx.fountain") .. place(to, "fx.fountain")
    .. model(o.sprite, "sprites/ledglow.spr", "fx.fountain")
    .. char(byte(o.count, 10, 1, "fx.fountain"), byte(o.life, 1, 10, "fx.fountain"),
    byte(o.scale, 0.5, 10, "fx.fountain"), byte(o.speed, 100, 0.1, "fx.fountain"),
    byte(o.spread, 50, 0.1, "fx.fountain")), "fx.fountain")
end

local function dotted(kind, from, to, opts, what)
  local o = options(opts, what)
  local r, g, b = color(o, WHITE, what)
  from, to = point(from, what), point(to, what)
  show(o, from, kind .. place(from, what) .. place(to, what) .. short(o.life, 1, 10, what)
    .. char(r, g, b), what)
end

function fx.line(from, to, opts) return dotted("\30", from, to, opts, "fx.line") end
function fx.box(mins, maxs, opts) return dotted("\31", mins, maxs, opts, "fx.box") end

local MATERIAL = { glass = 1, metal = 2, flesh = 4, wood = 8, concrete = 64 }

function fx.break_model(at, which, opts)
  local o = options(opts, "fx.break_model")
  at = point(at, "fx.break_model")
  local size, speed = o.size or { 16, 16, 16 }, o.velocity or { 0, 0, 100 }
  local material = MATERIAL[o.material or "metal"]
  need(material, "fx.break_model: material is glass, metal, flesh, wood or concrete")
  show(o, at, "\108" .. place(at, "fx.break_model") .. place(size, "fx.break_model")
    .. place(speed, "fx.break_model") .. char(byte(o.spread, 100, 0.1, "fx.break_model"))
    .. model(which, nil, "fx.break_model") .. char(byte(o.count, 10, 1, "fx.break_model"),
    byte(o.life, 2.5, 10, "fx.break_model"), material), "fx.break_model")
end

function fx.throw_model(at, which, opts)
  local o = options(opts, "fx.throw_model")
  at = point(at, "fx.throw_model")
  local yaw = o.yaw or 0
  need(type(yaw) == "number", "fx.throw_model: yaw is a number")
  show(o, at, "\106" .. place(at, "fx.throw_model")
    .. place(o.velocity or { 0, 0, 200 }, "fx.throw_model")
    .. char(floor(yaw * 256 / 360) % 256) .. model(which, nil, "fx.throw_model")
    .. char(0, byte(o.life, 2.5, 10, "fx.throw_model")), "fx.throw_model")
end

function fx.icon(player, sprite, opts)
  local o = options(opts, "fx.icon")
  player = hl.ent(player)
  need(core.info(player), "fx.icon: no such player")
  local height = o.height or 35
  need(type(height) == "number" and height > -4096 and height < 4096,
    "fx.icon: height is a number")
  show(o, nil, "\124" .. char(player, coord(height)) .. model(sprite, nil, "fx.icon")
    .. short(o.life, 2, 10, "fx.icon"), "fx.icon")
end

function fx.stop_icons(player, opts)
  player = hl.ent(player)
  need(core.info(player), "fx.stop_icons: no such player")
  show(options(opts, "fx.stop_icons"), nil, "\125" .. char(player), "fx.stop_icons")
end

function fx.raw(bytes, opts)
  local o = options(opts, "fx.raw")
  need(type(bytes) == "string" and #bytes > 0, "fx.raw: the bytes of an effect are expected")
  show(o, o.at and point(o.at, "fx.raw"), bytes, "fx.raw")
end

-- The screen of one player, or of everybody for 0.

local screen = {}
hl.screen = screen

local function watcher(player, what)
  need(player ~= nil, what .. ": a player is expected, or 0 for everybody", 4)
  player = hl.ent(player)
  need(player == 0 or core.info(player), what .. ": no such player", 4)
  return player
end

function screen.fade(player, opts)
  local o = options(opts, "screen.fade")
  player = watcher(player, "screen.fade")
  local r, g, b = color(o, { 0, 0, 0 }, "screen.fade")
  local flags = (o.out and 1 or 0) + (o.stay and 4 or 0)
  core.send(player, "ScreenFade", short(o.seconds, 1, 4096, "screen.fade")
    .. short(o.hold, 0, 4096, "screen.fade")
    .. char(flags, 0, r, g, b, byte(o.alpha, 255, 1, "screen.fade")))
end

function screen.shake(player, opts)
  local o = options(opts, "screen.shake")
  player = watcher(player, "screen.shake")
  core.send(player, "ScreenShake", short(o.strength, 4, 4096, "screen.shake")
    .. short(o.seconds, 1, 4096, "screen.shake") .. short(o.speed, 40, 256, "screen.shake"))
end

function screen.progress(player, seconds)
  player = watcher(player, "screen.progress")
  core.send(player, "BarTime", short(seconds, 0, 1, "screen.progress"))
end

function screen.icon(player, name, opts)
  need(type(name) == "string" and #name > 0 and #name < 32 and not name:find("%z"),
    "screen.icon: the name of an icon is expected")
  local o = options(opts ~= false and opts or nil, "screen.icon")
  player = watcher(player, "screen.icon")
  local r, g, b = color(o, { 0, 160, 0 }, "screen.icon")
  local state = opts == false and 0 or o.flash and 2 or 1
  local tail = state == 0 and "" or char(r, g, b)
  core.send(player, "StatusIcon", char(state) .. name .. "\0" .. tail)
end

-- Sounds.

function hl.sound(source, file, opts)
  local o = options(opts, "sound")
  need(type(file) == "string", "sound: the name of a sound is expected")
  local ent, x, y, z, placed = source, 0, 0, 0, 0
  if type(source) == "table" then
    x, y, z = source[1], source[2], source[3]
    need(type(x) == "number" and type(y) == "number" and type(z) == "number",
      "sound: a place is {x, y, z} or an entity")
    ent, placed = 0, 4
  end
  hl.emit_sound2(ent, o.to or 0, o.channel or (placed == 4 and 6 or 0), file, o.volume or 1,
    o.attenuation or 0.8, o.stop and 32 or 0, o.pitch or 100, placed, x, y, z)
end

-- Weapons.

local SLOTS = { "item_slot1", "item_slot2", "item_slot3", "item_slot4", "item_slot5" }

function hl.weapons(player)
  local list = {}
  for i = 1, 5 do
    local ent = hl.get(player, SLOTS[i])
    while ent and ent ~= 0 do
      list[#list + 1] = ent
      ent = hl.get(ent, "next_item")
    end
  end
  return list
end

function hl.weapon(player, class)
  if class == nil then
    local ent = hl.get(player, "active_item")
    return ent ~= 0 and ent or nil
  end
  need(type(class) == "string", "weapon: the class of a weapon is expected")
  for _, ent in ipairs(hl.weapons(player)) do
    if hl.classname(ent) == class then return ent end
  end
end

-- Models and ways.

function hl.model_index(name)
  need(type(name) == "string", "model_index: the name of a file is expected")
  return core.model_index(name)
end

function hl.model_info(ent) return core.model_info(ent) end

function hl.path(from, to)
  return core.path(point(from, "path"), point(to, "path"))
end

-- Code that waits.

-- Both weak: a task that nothing can wake is freed.
local tasks = setmetatable({}, { __mode = "kv" })

local Task = {}
Task.__index = Task

function Task:stop()
  self.done = true
  if self.timer then
    hl.cancel_timer(self.timer)
    self.timer = nil
  end
end

-- Runs the task up to its next wait.
local function step(task, ...)
  if task.done then return end
  local ok, why = resume(task.thread, ...)
  if not ok then
    task.done = true
    error(traceback(task.thread, why), 0)
  end
  if status(task.thread) == "dead" then task.done = true end
end

function hl.run(fn, ...)
  need(type(fn) == "function", "run needs a function")
  local task = setmetatable({ thread = create(fn), done = false }, Task)
  tasks[task.thread] = task
  step(task, ...)
  return task
end

local function current(what)
  local thread = running()
  local task = thread and tasks[thread]
  need(task, what .. " works only inside hl.run", 4)
  return task
end

function hl.wait(seconds)
  local task = current("wait")
  need(type(seconds) == "number" and seconds >= 0, "wait: a number of seconds is expected")
  if not task.done then
    task.timer = hl.timer(seconds, function()
      task.timer = nil
      step(task)
    end)
  end
  yield()
end

local function pack(...) return { n = select("#", ...), ... } end

function hl.await(start)
  local task = current("await")
  need(type(start) == "function", "await needs a function")
  local answer, waits
  local started, why = start(function(...)
    if answer then return end
    answer = pack(...)
    if waits then step(task, unpack(answer, 1, answer.n)) end
  end)
  if answer and not task.done then return unpack(answer, 1, answer.n) end
  -- What could not start never calls back.
  if not started and why ~= nil then
    answer = pack(nil, why)
    return nil, why
  end
  waits = true
  return yield()
end
