-- `hl.ui` and `hl.show_only`: panels of text, the game's own HUD, marks in the world that
-- only some players see, and screens with a mouse. `core` is what Rust gives only to this
-- file.
local hl, core = ...

local type, pairs, ipairs, tostring, tonumber = type, pairs, ipairs, tostring, tonumber
local floor, ceil, max, min, sqrt = math.floor, math.ceil, math.max, math.min, math.sqrt
local concat, rep, format = table.concat, string.rep, string.format
local setmetatable, pcall, error, next = setmetatable, pcall, error, next
local remove, rad, cos, sin = table.remove, math.rad, math.cos, math.sin
local userid, time, valid = hl.userid, hl.time, hl.valid

local function need(ok, what, level)
  if not ok then error("hl." .. what, level or 3) end
end

local ui = {}
hl.ui = ui

local WHITE = { 255, 255, 255 }

local function is_player(p)
  return type(p) == "number" and p % 1 == 0 and p >= 1 and p <= hl.max_clients()
end

-- The number of a player who is there. `zero` lets 0 through, which is everybody.
local function player_of(p, what, zero)
  if type(p) == "userdata" then p = hl.ent(p) end
  need((zero and p == 0) or (is_player(p) and userid(p)), what .. ": no such player", 4)
  return p
end

local function color_of(c, what)
  need(type(c) == "table" and tonumber(c[1]) and tonumber(c[2]) and tonumber(c[3]),
    what .. ": a color is {red, green, blue}", 4)
  return { c[1], c[2], c[3] }
end

-- The players who play now and have a screen: no bots and no HLTV.
local list, ids, human = {}, {}, {}

local function watchers()
  hl.players(nil, list)
  for i = 1, #list do
    local p = list[i]
    local id = userid(p)
    if ids[p] ~= id then
      local info = core.info(p)
      ids[p], human[p] = id, info and not info.bot and not info.hltv or false
    end
  end
  return list
end

local function alive(p)
  return hl.get(p, "health") > 0 and hl.get(p, "deadflag") == 0
end

-- Both clocks stop when nothing needs them.
local slow, fast
local slow_tick, fast_tick

local function wake_slow()
  slow = slow or hl.timer(0.1, slow_tick, true)
end

local function wake_fast()
  fast = fast or hl.timer(0.001, fast_tick, true)
end

-- Panels. What a line shows is made when its value is set; only a clock changes by itself.

local KINDS = { text = true, number = true, bar = true, time = true, list = true }
local HOLD, AGAIN = 6, 5
local panels = {}
local named = 0

local Panel = {}
Panel.__index = Panel

local function shown(line, value, what)
  local kind, text = line.kind, nil
  if kind == "time" then
    need(tonumber(value), what .. ": " .. line.name .. " takes seconds", 4)
    return time() + (line.up and -value or value)
  elseif kind == "bar" then
    need(tonumber(value), what .. ": " .. line.name .. " takes a number", 4)
    local part = max(0, min(1, value / line.max))
    local full = floor(part * line.width + 0.5)
    text = "[" .. rep(line.full, full) .. rep(line.empty, line.width - full) .. "]"
    if line.show then text = text .. " " .. format("%.14g", value) end
  elseif kind == "number" then
    need(tonumber(value), what .. ": " .. line.name .. " takes a number", 4)
    text = format(line.format, value)
  elseif kind == "list" then
    need(type(value) == "table", what .. ": " .. line.name .. " takes a list", 4)
    local rows = {}
    for i = 1, min(#value, line.limit) do rows[i] = tostring(value[i]) end
    if #rows == 0 then return false end
    return (line.label and line.label .. "\n" or "") .. concat(rows, "\n")
  else
    text = tostring(value)
  end
  return line.label and line.label .. " " .. text or text
end

local function clock(line, at, now)
  local s = line.up and floor(now - at + 0.001) or ceil(at - now - 0.001)
  if s < 0 then s = 0 end
  local text = format("%d:%02d", floor(s / 60), s % 60)
  return line.label and line.label .. " " .. text or text
end

function ui.panel(spec)
  need(type(spec) == "table" and type(spec.lines) == "table",
    "ui.panel takes a table with lines")
  named = named + 1
  local panel = setmetatable({
    lines = {}, by_name = {}, values = {}, people = {}, hidden = spec.hidden and true or false,
    look = { slot = tostring(spec.name or "panel " .. named), x = spec.x or 0.02,
      y = spec.y or 0.3, hold = HOLD, fadein = 0, fadeout = 0 },
    tint = color_of(spec.color or WHITE, "ui.panel"),
  }, Panel)
  for i, row in ipairs(spec.lines) do
    if type(row) == "string" then
      panel.lines[i] = { fixed = row }
    else
      need(type(row) == "table", "ui.panel: a line is a text or a table")
      local name = row.name or row[1]
      need(type(name) == "string" and not panel.by_name[name],
        "ui.panel: line " .. i .. " needs a name of its own")
      local kind = row.kind or "text"
      need(KINDS[kind], "ui.panel: a line is text, number, bar, time or list")
      local line = { name = name, kind = kind, label = row.label, up = row.up,
        show = row.show, max = tonumber(row.max) or 100,
        width = max(1, min(60, floor(tonumber(row.width) or 20))),
        full = row.full or "|", empty = row.empty or ".",
        format = row.format or "%.14g", limit = tonumber(row.limit) or 8 }
      need(line.max > 0, "ui.panel: max is more than 0")
      panel.lines[i], panel.by_name[name] = line, line
      panel.timed = panel.timed or kind == "time"
      if row.value ~= nil then panel.values[name] = shown(line, row.value, "ui.panel") end
    end
  end
  panels[#panels + 1] = panel
  wake_slow()
  return panel
end

-- What a panel knows of a player, until that player leaves.
local function person(panel, p)
  local id = userid(p)
  local s = panel.people[p]
  if not s or s.id ~= id then
    s = { id = id, values = {}, stale = true }
    panel.people[p] = s
  end
  return s
end

local function touch_all(panel)
  for _, s in pairs(panel.people) do s.stale = true end
end

local function text_for(panel, s, now)
  local rows = {}
  for i = 1, #panel.lines do
    local line = panel.lines[i]
    local v = line.fixed
    if not v then
      v = s.values[line.name]
      if v == nil then v = panel.values[line.name] end
      if v and line.kind == "time" then v = clock(line, v, now) end
    end
    if v then rows[#rows + 1] = v end
  end
  return concat(rows, "\n")
end

-- Sends the panel when the player's copy is old or about to fade.
local function draw(panel, p, now)
  local s = person(panel, p)
  local hidden = s.hidden
  if hidden == nil then hidden = panel.hidden end
  local again = s.sent and (now >= s.sent + AGAIN or now < s.sent)
  if not (s.stale or again or (panel.timed and not hidden)) then return end
  s.stale = false
  local text = hidden and "" or text_for(panel, s, now)
  if text == (s.text or "") and not (again and text ~= "") and not s.recolor then return end
  s.recolor, s.text = nil, text
  local look = panel.look
  if text == "" then
    s.sent = nil
    hl.clear_hud(p, look.slot)
  else
    s.sent = now
    look.color = s.tint or panel.tint
    hl.hud(p, text, look)
  end
end

function Panel:set(player, name, value)
  player = player_of(player, "Panel:set", true)
  local line = self.by_name[name]
  need(line, "Panel:set: there is no line " .. tostring(name))
  if value then value = shown(line, value, "Panel:set") end
  if player == 0 then
    for _, s in pairs(self.people) do
      if s.values[name] ~= nil then s.values[name], s.stale = nil, true end
    end
    if self.values[name] == value then return end
    self.values[name] = value
    return touch_all(self)
  end
  local s = person(self, player)
  if s.values[name] ~= value then s.values[name], s.stale = value, true end
end

local function show(panel, player, hidden, what)
  player = player_of(player or 0, what, true)
  if player ~= 0 then
    local s = person(panel, player)
    if s.hidden ~= hidden then s.hidden, s.stale = hidden, true end
    return
  end
  panel.hidden = hidden
  for _, s in pairs(panel.people) do s.hidden, s.stale = nil, true end
end

function Panel:show(player) show(self, player, false, "Panel:show") end
function Panel:hide(player) show(self, player, true, "Panel:hide") end

function Panel:color(player, color)
  player = player_of(player, "Panel:color", true)
  color = color and color_of(color, "Panel:color")
  if player ~= 0 then
    local s = person(self, player)
    s.tint, s.stale, s.recolor = color, true, true
    return
  end
  self.tint = color or WHITE
  for _, s in pairs(self.people) do s.tint, s.stale, s.recolor = nil, true, true end
end

local function wipe(panel)
  for p, s in pairs(panel.people) do
    if s.sent and userid(p) == s.id then hl.clear_hud(p, panel.look.slot) end
  end
end

function Panel:remove()
  for i, panel in ipairs(panels) do
    if panel == self then
      remove(panels, i)
      return wipe(self)
    end
  end
end

-- The game's own HUD. Each is the message the game sends, so its next one takes over.
-- `hl.block_message` holds only the game's: a block does not stop these.

local function send(player, name, values)
  return hl.send_message(player, name, values, { listen = false })
end

local TEAMS = { t = 1, ct = 2, spectator = 3 }
local TEAM_NAMES = { t = "TERRORIST", ct = "CT" }

local function whole(v, low, high, what)
  need(tonumber(v), what .. ": a number is expected", 4)
  return max(low, min(high, floor(v)))
end

function ui.timer(player, seconds)
  player = player_of(player, "ui.timer", true)
  send(player, "RoundTime", { whole(seconds, 0, 32767, "ui.timer") })
end

function ui.money(player, amount, flash)
  player = player_of(player, "ui.money", true)
  send(player, "Money", { whole(amount, 0, 999999, "ui.money"), flash and 1 or 0 })
end

function ui.score(player, opts)
  player = player_of(player, "ui.score")
  local o = opts or {}
  need(type(o) == "table", "ui.score: the options are a table")
  need(o.team == nil or TEAMS[o.team], "ui.score: a team is t, ct or spectator")
  local to = player_of(o.to or 0, "ui.score", true)
  send(to, "ScoreInfo", { player,
    whole(o.frags or hl.get(player, "frags"), -32768, 32767, "ui.score"),
    whole(o.deaths or hl.get(player, "deaths"), -32768, 32767, "ui.score"),
    0, TEAMS[o.team] or hl.get(player, "player_team") })
  if o.dead ~= nil or o.bomb ~= nil or o.vip ~= nil then
    send(to, "ScoreAttrib",
      { player, (o.dead and 1 or 0) + (o.bomb and 2 or 0) + (o.vip and 4 or 0) })
  end
end

function ui.team_score(team, score, to)
  need(TEAM_NAMES[team], "ui.team_score: a team is t or ct")
  to = player_of(to or 0, "ui.team_score", true)
  send(to, "TeamScore",
    { TEAM_NAMES[team], whole(score, -32768, 32767, "ui.team_score") })
end

function ui.objective(player, icon, opts)
  player = player_of(player, "ui.objective", true)
  if not icon then return send(player, "Scenario", { 0 }) end
  need(type(icon) == "string", "ui.objective: the name of an icon is expected")
  local o = opts or {}
  local values = { 1, icon, whole(o.alpha or 255, 0, 255, "ui.objective") }
  if o.flash then values[4] = whole(o.flash * 10, 1, 32767, "ui.objective") end
  send(player, "Scenario", values)
end

function ui.status(player, text)
  player = player_of(player, "ui.status", true)
  send(player, "StatusText", { 0, hl.utf8_cut(tostring(text or ""), 120) })
end

-- The hidden parts are written again when the game shows them, as it does at a spawn.
local PARTS = { weapons = 1, flashlight = 2, health = 8, timer = 16, money = 32, crosshair = 64 }
local concealed = {}

local function has(bits, bit) return floor(bits / bit) % 2 == 1 end

local function conceal(p, s)
  -- A player who just comes in has no HUD yet: the clock tries again.
  local there, now = pcall(hl.get, p, "hide_hud")
  if not there then return end
  local bits = now
  for _, bit in pairs(PARTS) do
    local want = s.user[bit] or s.screen
    if want and not has(bits, bit) then
      bits = bits + bit
      s.ours[bit] = true
    elseif not want and s.ours[bit] then
      if has(bits, bit) then bits = bits - bit end
      s.ours[bit] = nil
    end
  end
  if bits ~= now then hl.set(p, "hide_hud", bits) end
  if not next(s.user) and not s.screen then concealed[p] = nil end
end

local function concealed_of(p)
  local s = concealed[p]
  if not s or s.id ~= userid(p) then
    s = { id = userid(p), user = {}, ours = {} }
    concealed[p] = s
  end
  wake_slow()
  return s
end

function ui.hide(player, parts)
  player = player_of(player, "ui.hide", true)
  if type(parts) == "string" then parts = { parts } end
  local bits = {}
  for _, part in ipairs(parts or {}) do
    need(PARTS[part], "ui.hide: there is no part " .. tostring(part))
    bits[PARTS[part]] = true
  end
  for _, p in ipairs(player == 0 and hl.players() or { player }) do
    local s = concealed_of(p)
    s.user = bits
    conceal(p, s)
  end
end

-- Who sees an object: a bit for each player, 0 for everybody. Bit 0 says that it is a choice.

local function mask_of(who, what)
  if who == nil or who == 0 then return 0 end
  local mask, kind = 1, type(who)
  if kind == "string" then
    need(TEAMS[who], what .. ": a team is t, ct or spectator", 4)
    for _, p in ipairs(hl.players({ team = who })) do mask = mask + 2 ^ p end
  elseif kind == "function" then
    for _, p in ipairs(hl.players()) do
      if who(p) then mask = mask + 2 ^ p end
    end
  else
    for _, p in ipairs(kind == "table" and who or { who }) do
      if type(p) == "userdata" then p = valid(p) and hl.ent(p) end
      -- One who left is not an error: a list may be older than that.
      need(p == false or is_player(p), what .. ": a player, a list, a team or a function", 4)
      if p and not has(mask, 2 ^ p) then mask = mask + 2 ^ p end
    end
  end
  return mask
end

function hl.show_only(ent, who)
  need(ent ~= 0 and valid(ent), "show_only: there is no such object")
  core.only(ent, mask_of(who, "show_only"))
end

-- Marks in the world.

local MODES = { additive = 5, solid = 4, glow = 3 }
local MAX_MARKS = 256
local marks, made = {}, 0

local Marker = {}
Marker.__index = Marker

local function make(file, fields, origin, mask, angles)
  need(made < MAX_MARKS, "ui: a plugin has at most " .. MAX_MARKS .. " marks and screen items", 4)
  fields.movetype, fields.solid = 8, 0
  -- Sent without a look at the walls between.
  fields.effects = 2048
  local spec = { model = file, fields = fields, origin = origin, angles = angles }
  local ent = hl.create("info_target", spec)
  core.only(ent, mask)
  made = made + 1
  return { ref = hl.ref(ent), spec = spec, mask = mask }
end

local function unmake(piece)
  made = made - 1
  if valid(piece.ref) then hl.remove_entity(piece.ref) end
end

-- The object is written only when something changed. `spec` is what the game's spawn, which
-- comes a moment after the creation, puts back.
local function place(piece, x, y, z)
  local o = piece.spec.origin
  if o[1] == x and o[2] == y and o[3] == z then return end
  piece.spec.origin = { x, y, z }
  hl.set_origin(piece.ref, x, y, z)
end

local function field(piece, name, a, b, c)
  local fields = piece.spec.fields
  if c then
    fields[name] = { a, b, c }
    hl.set(piece.ref, name, a, b, c)
  elseif fields[name] ~= a then
    fields[name] = a
    hl.set(piece.ref, name, a)
  end
end

local function see(piece, mask)
  if piece.mask ~= mask then
    piece.mask = mask
    core.only(piece.ref, mask)
  end
end

local function target(at, what)
  if type(at) == "table" then
    need(tonumber(at[1]) and tonumber(at[2]) and tonumber(at[3]),
      what .. ": a place is {x, y, z} or an object", 4)
    return { at[1], at[2], at[3] }
  end
  need(at ~= nil and valid(at), what .. ": a place is {x, y, z} or an object", 4)
  return hl.ref(at)
end

-- Where the mark is now, or nil when what it follows is gone.
local function spot(m)
  local at = m.at
  if type(at) == "table" then return at[1], at[2], at[3] + m.height end
  if not valid(at) then return nil end
  local x, y, z = hl.get(at, "origin")
  return x, y, z + m.height
end

local function looks(m)
  return { rendermode = m.mode, renderamt = m.alpha, scale = m.scale, frame = m.frame,
    rendercolor = { m.color[1], m.color[2], m.color[3] } }
end

local function wanted_mask(m)
  local at = m.at
  if type(at) ~= "table" then
    local ent = hl.ent(at)
    -- A dead player's mark waits for the next life.
    if is_player(ent) and not alive(ent) then return 1 end
  end
  return mask_of(m.to, "ui.marker")
end

-- One object for each viewer, in front of the wall that hides the place.
local function through(m, x, y, z)
  local mask = m.seen
  for _, p in ipairs(list) do
    local view = m.views[p]
    if human[p] and (mask == 0 or has(mask, 2 ^ p)) then
      local ex, ey, ez = hl.get(p, "origin")
      local _, _, up = hl.get(p, "view_ofs")
      ez = ez + up
      local dx, dy, dz = x - ex, y - ey, z - ez
      local far = max(1, sqrt(dx * dx + dy * dy + dz * dz))
      local hit = hl.trace({ ex, ey, ez }, { x, y, z }, { monsters = false }).pos
      local hx, hy, hz = hit[1] - ex, hit[2] - ey, hit[3] - ez
      local near = sqrt(hx * hx + hy * hy + hz * hz)
      near = near >= far - 1 and far or max(8, near - 6)
      local part = near / far
      local scale = max(0.02, m.same_size and m.scale * near / 256 or m.scale * part)
      x, y, z = ex + dx * part, ey + dy * part, ez + dz * part
      if view and not valid(view.ref) then
        made = made - 1
        view = nil
      end
      if not view then
        view = make(m.file, looks(m), { x, y, z }, 1 + 2 ^ p)
        m.views[p] = view
      end
      place(view, x, y, z)
      field(view, "scale", scale)
      x, y, z = ex + dx, ey + dy, ez + dz
    elseif view then
      unmake(view)
      m.views[p] = nil
    end
  end
  for p, view in pairs(m.views) do
    if not userid(p) then
      unmake(view)
      m.views[p] = nil
    end
  end
end

local function pieces(m)
  if m.views then return m.views end
  return { m.piece }
end

function ui.marker(spec)
  need(type(spec) == "table", "ui.marker takes a table")
  local file = spec.sprite or spec.model
  need(type(file) == "string", "ui.marker needs a sprite or a model")
  local mode = spec.mode or (spec.sprite and "additive")
  need(not mode or MODES[mode], "ui.marker: a mode is additive, solid or glow")
  local at = target(spec.at, "ui.marker")
  local m = setmetatable({
    file = file, at = at, to = spec.to, mode = mode and MODES[mode] or 0,
    height = tonumber(spec.height) or (type(at) ~= "table" and 45 or 0),
    scale = tonumber(spec.scale) or 1, alpha = tonumber(spec.alpha) or 255,
    frame = tonumber(spec.frame) or 0, color = color_of(spec.color or WHITE, "ui.marker"),
    same_size = spec.same_size, views = spec.through_walls and {} or nil,
  }, Marker)
  m.seen = wanted_mask(m)
  if not m.views then
    m.piece = make(file, looks(m), { spot(m) }, m.seen)
  end
  marks[#marks + 1] = m
  wake_slow()
  if m.views or type(at) ~= "table" then wake_fast() end
  return m
end

local function drop(m)
  for i, other in ipairs(marks) do
    if other == m then
      remove(marks, i)
      break
    end
  end
  for _, piece in pairs(pieces(m)) do unmake(piece) end
  m.views, m.piece, m.gone = nil, nil, true
end

function Marker:remove()
  if not self.gone then drop(self) end
end

function Marker:is_valid() return not self.gone end

function Marker:move(at)
  need(not self.gone, "Marker:move: the marker is gone")
  self.at = target(at, "Marker:move")
  if self.views or type(self.at) ~= "table" then return wake_fast() end
  place(self.piece, spot(self))
end

function Marker:show_to(who)
  need(not self.gone, "Marker:show_to: the marker is gone")
  self.to = who
  self.seen = wanted_mask(self)
  if self.piece then see(self.piece, self.seen) end
end

function Marker:set(name, value)
  need(not self.gone, "Marker:set: the marker is gone")
  if name == "color" then
    self.color = color_of(value, "Marker:set")
  else
    need(name == "scale" or name == "alpha" or name == "frame" or name == "height",
      "Marker:set: color, scale, alpha, frame or height")
    need(tonumber(value), "Marker:set: a number is expected")
    self[name] = value
  end
  local c = self.color
  for _, piece in pairs(pieces(self)) do
    if valid(piece.ref) then
      if name == "color" then
        field(piece, "rendercolor", c[1], c[2], c[3])
      elseif name == "alpha" then
        field(piece, "renderamt", value)
      elseif name == "frame" or (name == "scale" and not self.views) then
        field(piece, name, value)
      elseif name == "height" and not self.views then
        place(piece, spot(self))
      end
    end
  end
end

-- Screens: a camera that stands still, items before it, and a cursor the mouse moves.

-- Half the width of the screen in degrees of the mouse, and how high it is for its width.
local SWEEP, TALL = 30, 0.75
local ATTACK, ATTACK2 = 1, 2048
local open = {}

local Screen = {}
Screen.__index = Screen

local function held(s)
  return userid(s.player) == s.id and core.map() == s.map
end

-- The point of the screen at x and y, from -1 to 1, this far from the camera.
local function on_screen(s, x, y, distance)
  local o, f, r, u = s.origin, s.forward, s.right, s.up
  x, y = x * distance, y * distance * TALL
  return o[1] + f[1] * distance + r[1] * x + u[1] * y,
    o[2] + f[2] * distance + r[2] * x + u[2] * y,
    o[3] + f[3] * distance + r[3] * x + u[3] * y
end

local function look_at(p, pitch, yaw)
  hl.set(p, "angles", pitch, yaw, 0)
  hl.set(p, "fixangle", 1)
end

local function shut(s, why)
  local p, screen = s.player, s.screen
  if open[p] == s then open[p] = nil end
  for _, piece in ipairs(s.pieces) do unmake(piece) end
  if not held(s) then return end
  core.camera(p)
  hl.attach_view(p)
  screen.title:hide(p)
  screen.text:hide(p)
  draw(screen.title, p, time())
  draw(screen.text, p, time())
  local c = concealed_of(p)
  c.screen = nil
  conceal(p, c)
  if alive(p) then
    if s.walk then hl.set(p, "movetype", s.walk) end
    -- The click that picked an item is no shot.
    hl.set(p, "next_attack", 0.3)
    look_at(p, s.old[1], s.old[2])
  end
  if why and screen.on_close then screen.on_close(p, why, screen) end
end

function ui.screen(spec)
  need(type(spec) == "table" and type(spec.items) == "table",
    "ui.screen takes a table with items")
  local cam = spec.camera
  need(cam == nil or (type(cam) == "table" and type(cam.origin) == "table"),
    "ui.screen: a camera has an origin and angles")
  local name = "screen " .. named
  local screen = setmetatable({
    items = {}, camera = cam, seconds = tonumber(spec.seconds), stay = spec.stay,
    cursor = spec.cursor or "sprites/ledglow.spr", cursor_scale = tonumber(spec.cursor_scale) or 0.1,
    glow = color_of(spec.color or { 255, 180, 0 }, "ui.screen"),
    on_select = spec.on_select, on_close = spec.on_close,
  }, Screen)
  for i, item in ipairs(spec.items) do
    need(type(item) == "table" and (item.model or item.sprite),
      "ui.screen: item " .. i .. " needs a model or a sprite")
    local copy = {}
    for k, v in pairs(item) do copy[k] = v end
    local n = #spec.items
    copy.x = tonumber(item.x) or (n == 1 and 0 or -0.6 + 1.2 * (i - 1) / (n - 1))
    copy.y = tonumber(item.y) or 0
    copy.distance = max(8, tonumber(item.distance) or 100)
    copy.width = tonumber(item.width) or min(0.5, 1.2 / n)
    copy.height = tonumber(item.height) or 1
    screen.items[i] = copy
  end
  screen.title = ui.panel({ name = name .. " title", x = -1, y = 0.08, hidden = true,
    color = spec.color, lines = { { name = "text", value = spec.title } } })
  screen.text = ui.panel({ name = name .. " text", x = -1, y = 0.82, hidden = true,
    lines = { { name = "text" } } })
  return screen
end

-- The way out of the eight around the eye with the most room.
local function room(p)
  local x, y, z = hl.get(p, "origin")
  local _, _, up = hl.get(p, "view_ofs")
  local _, yaw = hl.get(p, "v_angle")
  local best, angle = -1, yaw
  z = z + up
  for i = 0, 7 do
    local a = rad(yaw + i * 45)
    local hit = hl.trace({ x, y, z },
      { x + cos(a) * 512, y + sin(a) * 512, z }, { ignore = p }).pos
    local dx, dy = hit[1] - x, hit[2] - y
    local long = sqrt(dx * dx + dy * dy)
    if long > best + 1 then best, angle = long, yaw + i * 45 end
    if best > 400 then break end
  end
  return { x, y, z }, { 0, angle, 0 }
end

function Screen:show(player)
  player = player_of(player, "Screen:show")
  local info = core.info(player)
  if info.bot or info.hltv then return false end
  if open[player] then shut(open[player], "replace") end
  local cam = self.camera
  local origin, angles
  if cam then
    origin, angles = cam.origin, cam.angles or { 0, 0, 0 }
  else
    origin, angles = room(player)
  end
  local forward, right, up = hl.angle_vectors(angles)
  local pitch, yaw = hl.get(player, "v_angle")
  local living = alive(player)
  local s = { player = player, id = userid(player), map = core.map(), screen = self,
    origin = { origin[1], origin[2], origin[3] }, forward = forward, right = right, up = up,
    x = 0, y = 0, old = { pitch, yaw }, began = time(), down = true, living = living,
    walk = living and hl.get(player, "movetype") or nil, pieces = {}, items = {} }
  local mask = 1 + 2 ^ player
  -- Before the first object: an error on the way takes the rest away again.
  local ok, why = pcall(function()
    local function add(...)
      local piece = make(...)
      s.pieces[#s.pieces + 1] = piece
      return piece
    end
    -- An object is sent to clients only with a model; nothing of it is drawn.
    local lens = add("models/player.mdl", { rendermode = 4, renderamt = 0 }, s.origin, mask,
      { angles[1], angles[2], 0 })
    s.lens = lens
    for i, item in ipairs(self.items) do
      local turn = item.angles or { 0, angles[2] + 180, 0 }
      s.items[i] = add(item.model or item.sprite, { sequence = item.sequence or 0,
        framerate = item.sequence and 1 or 0, animtime = time(), skin = item.skin or 0,
        body = item.body or 0, scale = item.scale or 0, rendermode = item.sprite and 5 or 0,
        renderamt = item.sprite and 255 or 0, renderfx = 0, rendercolor = { 0, 0, 0 } },
        { on_screen(s, item.x, item.y, item.distance) }, mask, turn)
    end
    s.cursor = add(self.cursor, { rendermode = 5, renderamt = 255, scale = self.cursor_scale,
      rendercolor = { 255, 255, 255 } }, { on_screen(s, 0, 0, 24) }, mask)
  end)
  if not ok then
    for _, piece in ipairs(s.pieces) do unmake(piece) end
    error(why, 2)
  end
  open[player] = s
  core.camera(player, s.lens.ref, 0)
  hl.attach_view(player, s.lens.ref)
  look_at(player, 0, yaw)
  local c = concealed_of(player)
  c.screen = true
  conceal(player, c)
  self.text:set(player, "text", nil)
  self.title:show(player)
  self.text:show(player)
  draw(self.title, player, time())
  wake_fast()
  return true
end

function Screen:close(player)
  player = player_of(player, "Screen:close")
  local s = open[player]
  if s and s.screen == self then shut(s, "closed") end
end

function Screen:is_open(player)
  local s = open[player]
  return s ~= nil and s.screen == self and held(s)
end

local function under(s)
  for i, item in ipairs(s.screen.items) do
    local dx, dy = s.x - item.x, s.y - item.y
    if dx < 0 then dx = -dx end
    if dy < 0 then dy = -dy end
    if dx <= item.width / 2 and dy <= item.height / 2 then return i end
  end
end

local function hover(s, index, now)
  if s.over == index then return end
  local screen, was = s.screen, s.over
  s.over = index
  for _, i in ipairs({ was or 0, index or 0 }) do
    local piece = s.items[i]
    if piece and screen.items[i].model then
      local lit, c = i == index, screen.glow
      field(piece, "renderfx", lit and 19 or 0)
      field(piece, "renderamt", lit and 8 or 0)
      field(piece, "rendercolor", c[1], c[2], c[3])
    end
  end
  local item = index and screen.items[index]
  screen.text:set(s.player, "text", item and item.text or nil)
  draw(screen.text, s.player, now)
end

local function turn(s, now)
  local p, screen = s.player, s.screen
  if not held(s) then return shut(s) end
  if not valid(s.lens.ref) then return shut(s, "gone") end
  if s.living and not alive(p) then return shut(s, "dead") end
  if screen.seconds and now >= s.began + screen.seconds then return shut(s, "time") end
  if s.living then
    if hl.get(p, "movetype") ~= 0 then hl.set(p, "movetype", 0) end
    hl.set(p, "next_attack", 0.5)
  end
  local pitch, yaw = hl.get(p, "v_angle")
  -- The client turns level a moment after it was told.
  if not s.yaw or now < s.began + 0.3 then s.pitch, s.yaw = pitch, yaw end
  local x = ((s.yaw - yaw + 180) % 360 - 180) / SWEEP
  local y = (s.pitch - pitch) / (SWEEP * TALL)
  -- Past the edge the cursor stays, and the way back starts there.
  local cx, cy = max(-1, min(1, x)), max(-1, min(1, y))
  if cx ~= x then s.yaw = yaw + cx * SWEEP end
  if cy ~= y then s.pitch = pitch + cy * SWEEP * TALL end
  s.x, s.y = cx, cy
  place(s.cursor, on_screen(s, cx, cy, 24))
  hover(s, under(s), now)
  local buttons = hl.get(p, "button")
  local attack, leave = has(buttons, ATTACK), has(buttons, ATTACK2)
  local clicked = not s.down
  s.down = attack or leave
  if not clicked then return end
  if leave then return shut(s, "exit") end
  if attack and s.over then
    local index = s.over
    local item = screen.items[index]
    if not (item.stay or screen.stay) then shut(s) end
    local select = item.on_select or screen.on_select
    if select then select(p, item, index, screen) end
  end
end

-- The clocks.

local next_through = 0

slow_tick = function()
  local now = time()
  watchers()
  for i = 1, #panels do
    for j = 1, #list do
      if human[list[j]] then draw(panels[i], list[j], now) end
    end
  end
  for p, s in pairs(concealed) do
    if userid(p) ~= s.id then
      concealed[p] = nil
    else
      conceal(p, s)
    end
  end
  for i = #marks, 1, -1 do
    local m = marks[i]
    if not spot(m) or (m.piece and not valid(m.piece.ref)) then
      drop(m)
    else
      m.seen = wanted_mask(m)
      if m.piece then see(m.piece, m.seen) end
    end
  end
  if not (panels[1] or marks[1] or next(concealed)) then
    hl.cancel_timer(slow)
    slow = nil
  end
end

fast_tick = function()
  local now, busy = time(), false
  local trace = now >= next_through or now < next_through - 1
  if trace then next_through = now + 0.05 end
  for i = #marks, 1, -1 do
    local m = marks[i]
    if m.views or type(m.at) ~= "table" then
      busy = true
      local x, y, z = spot(m)
      if not x or (m.piece and not valid(m.piece.ref)) then
        drop(m)
      elseif m.piece then
        place(m.piece, x, y, z)
      elseif trace then
        through(m, x, y, z)
      end
    end
  end
  for p = 1, hl.max_clients() do
    local s = open[p]
    if s then
      busy = true
      turn(s, now)
    end
  end
  if not busy then
    hl.cancel_timer(fast)
    fast = nil
  end
end

-- The plugin or its map ends: nobody stays at a camera or behind a hidden HUD. A panel lives
-- on with its values, but the time begins anew with the next map.
return function()
  for _, s in pairs(open) do pcall(shut, s) end
  for p, s in pairs(concealed) do
    if userid(p) == s.id then
      s.user, s.screen = {}, nil
      conceal(p, s)
    end
  end
  while marks[1] do drop(marks[1]) end
  next_through = 0
  for _, panel in ipairs(panels) do
    pcall(wipe, panel)
    for _, s in pairs(panel.people) do s.text, s.sent, s.stale = nil, nil, true end
    for _, line in ipairs(panel.lines) do
      if line.kind == "time" then
        panel.values[line.name] = nil
        for _, s in pairs(panel.people) do s.values[line.name] = nil end
      end
    end
  end
end
