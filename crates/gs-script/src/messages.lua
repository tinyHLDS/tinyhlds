-- `hl.on_message` and `hl.on_log`. `core` is what Rust gives only to this file.
local hl, core = ...

local floor, type, pairs, ipairs, tostring = math.floor, type, pairs, ipairs, tostring
local sbyte, ssub = string.byte, string.sub
local MAX_LISTENERS, MAX_VARIABLE, MAX_ENGINE = 256, 192, 640

local function need(ok, what, level)
  if not ok then error("hl." .. what, level or 3) end
end

-- The messages of the engine that carry something to show.
local ENGINE = {
  [8] = "svc_print", [9] = "svc_stufftext", [12] = "svc_lightstyle", [47] = "svc_crosshairangle",
  [23] = "svc_temp_entity", [26] = "svc_centerprint",
  [30] = "svc_intermission", [32] = "svc_cdtrack", [35] = "svc_weaponanim",
  [37] = "svc_roomtype", [51] = "svc_director",
}

-- What the game writes into each of its messages, as its client reads it: b byte, c char,
-- s short, l long, C coord, a angle, S string, e entity. A body may end early. One that does
-- not fit is given as its bytes.
local LAYOUT = {
  CurWeapon = "bbc", Geiger = "b", Flashlight = "bb", FlashBat = "b", Health = "b",
  Damage = "bblCCC", Battery = "s", Train = "b", HudText = "Sb", HudTextPro = "Sb",
  SayText = "bSSSS", TextMsg = "bSSSSS", WeaponList = "Sbbbbbbbb", ResetHUD = "",
  InitHUD = "", ViewMode = "", GameTitle = "b", DeathMsg = "bbbSl", ScoreAttrib = "bb",
  ScoreInfo = "bssss", TeamInfo = "bS", TeamScore = "Ss", GameMode = "b", MOTD = "bS",
  ServerName = "S", AmmoPickup = "bb", WeapPickup = "b", ItemPickup = "S", HideWeapon = "b",
  SetFOV = "b", ShowMenu = "scbS", ScreenShake = "sss", ScreenFade = "sssbbbb",
  AmmoX = "bb", SendAudio = "bSs", RoundTime = "s", Money = "lb", ArmorType = "b",
  BlinkAcct = "b", StatusValue = "bs", StatusText = "bS", StatusIcon = "bSbbb",
  BarTime = "s", BarTime2 = "ss", ReloadSound = "bb", Crosshair = "b", NVGToggle = "b",
  Radar = "bCCC", Spectator = "bb", VGUIMenu = "bscbS", TutorClose = "", AllowSpec = "b",
  BombDrop = "CCCb", BombPickup = "", ClCorpse = "SlllCCClbbbb", HostagePos = "bbCCC",
  HostageK = "b", HLTV = "bb", Scenario = "bSbs", ShowTimer = "", SpecHealth = "b",
  SpecHealth2 = "bb", ForceCam = "bbb", ADStop = "", Location = "bS", ItemStatus = "b",
  BotVoice = "bb", BuyClose = "", Account = "bl", HealthInfo = "bl", ShadowIdx = "l", ReqState = "", VoiceMask = "ll",
  svc_print = "S", svc_stufftext = "S", svc_centerprint = "S", svc_intermission = "",
  svc_cdtrack = "bb", svc_weaponanim = "bb", svc_roomtype = "s",
}

local LAYOUT_KILL = "bbbSl"
local TYPE = { b = "byte", c = "char", s = "short", l = "long", C = "coord", a = "angle",
  S = "string", e = "entity" }
local SIZE = { b = 1, c = 1, s = 2, l = 4, C = 2, a = 1, e = 2 }
local RANGE = { b = { 0, 255 }, c = { -128, 127 }, s = { -32768, 65535 },
  l = { -2147483648, 4294967295 }, e = { 0, 32767 } }

local function signed(v, bits) return v >= 2 ^ (bits - 1) and v - 2 ^ bits or v end

local function decode(code, raw)
  if code == "S" then return ssub(raw, 1, -2) end
  local a, b, c, d = sbyte(raw, 1, 4)
  if code == "b" then return a end
  if code == "c" then return signed(a, 8) end
  if code == "a" then return signed(a, 8) * 360 / 256 end
  local v = a + b * 256
  if code == "s" or code == "e" then return signed(v, 16) end
  if code == "C" then return signed(v, 16) / 8 end
  return signed(v + c * 65536 + d * 16777216, 32)
end

local function le(v, n)
  local out = {}
  v = v % 2 ^ (8 * n)
  for i = 1, n do
    out[i] = string.char(v % 256)
    v = floor(v / 256)
  end
  return table.concat(out)
end

-- The bytes of `v` as an argument of type `code`, or nil and why not.
local function encode(code, v)
  if code == "S" or code == "*" then
    if type(v) ~= "string" then return nil, "a string is expected" end
    if code == "*" then return v end
    if v:find("%z") then return nil, "a string holds no zero byte" end
    return v .. "\0"
  end
  if type(v) ~= "number" or v ~= v then return nil, "a number is expected" end
  local n = v
  if code == "C" then n = floor(v * 8) end
  if code == "a" then n = floor(v * 256 / 360) % 256 end
  local r = RANGE[code] or (code == "C" and RANGE.s)
  if r and (n < r[1] or n > r[2] or n % 1 ~= 0) then
    return nil, "not a " .. TYPE[code] .. ": " .. tostring(v)
  end
  return le(n, SIZE[code])
end

-- A kill by another player has flags after the weapon, which say what follows: 1 the place
-- of the victim, 2 who helped, 4 what was rare about the kill.
local function after_flags(flags)
  return (flags % 2 >= 1 and "CCC" or "") .. (flags % 4 >= 2 and "b" or "")
    .. (flags % 8 >= 4 and "l" or "")
end

-- The arguments of `body`: their types and their bytes.
local function split(layout, body)
  if layout then
    local codes, parts, at = {}, {}, 1
    local i = 1
    while i <= #layout and at <= #body do
      local code = ssub(layout, i, i)
      i = i + 1
      local last
      if code == "S" then last = body:find("\0", at, true)
      elseif at + SIZE[code] - 1 <= #body then last = at + SIZE[code] - 1 end
      if not last then break end
      codes[#codes + 1], parts[#parts + 1] = code, ssub(body, at, last)
      at = last + 1
      if #codes == 5 and layout == LAYOUT_KILL then
        local flags = decode(code, parts[5])
        layout, i = layout .. after_flags(flags), 6
      end
    end
    if at > #body then return codes, parts end
  end
  return { "*" }, { body }
end

-- The messages the plugin has named, by number and by name.
local by_id, by_name = {}, {}
for id, name in pairs(ENGINE) do
  by_id[id], by_name[name] = { name = name }, id
end

-- Asks the game for one message. A table of all of them costs most of a frame's budget.
local function look_up(which)
  local id, name, size = core.message(which)
  if id then by_id[id], by_name[name] = { name = name, size = size }, id end
end

local function info(id)
  if not by_id[id] then look_up(id) end
  return by_id[id]
end

local function number_of(which)
  if type(which) == "number" then return which end
  if not by_name[which] then look_up(which) end
  return by_name[which]
end

function hl.message_id(name) return number_of(name) end

function hl.message_name(id)
  local m = info(id)
  return m and m.name
end

-- Why a body of `n` bytes is not one of message `id`.
local function wrong_size(id, n, exact)
  local m = info(id)
  local size = m and m.size
  if not size then
    return n > MAX_ENGINE and "a message holds at most " .. MAX_ENGINE .. " bytes"
  end
  if size < 0 then
    return n > MAX_VARIABLE and "a message holds at most " .. MAX_VARIABLE .. " bytes"
  end
  if n > size or (exact and n ~= size) then
    return m.name .. " holds " .. size .. " bytes, not " .. n
  end
end

local listeners, logs, blocks = {}, {}, {}
local count = 0

local function count_keys(t)
  local n = 0
  for _ in pairs(t) do n = n + 1 end
  return n
end

local function update()
  local kinds, seen = {}, {}
  local function add(which)
    local id = number_of(which)
    if id and id >= 0 and id < 256 and not seen[id] then
      seen[id] = true
      kinds[#kinds + 1] = id
    end
  end
  for _, l in ipairs(listeners) do add(l.which) end
  for which in pairs(blocks) do add(which) end
  core.tap_set(kinds, #logs > 0)
end

-- A handle that stops and starts `entry` of `list`, at its end or first.
local function handle(list, entry, first)
  local function at()
    for i, l in ipairs(list) do if l == entry then return i end end
  end
  local h = {}
  entry.handle = h
  function h:stop()
    local i = at()
    if not i then return false end
    table.remove(list, i)
    count = count - 1
    update()
    return true
  end
  function h:start()
    if at() then return false end
    need(count < MAX_LISTENERS, "on_message: too many listeners", 3)
    table.insert(list, first and 1 or #list + 1, entry)
    count = count + 1
    update()
    return true
  end
  h:start()
  return h
end

local OPTIONS = { player = true, alive = true, dead = true, bots = true, once = true,
  where = true, after = true, block = true }

function hl.on_message(which, opts, fn)
  if type(opts) == "function" then opts, fn = nil, opts end
  opts = opts or {}
  need(type(which) == "string" or type(which) == "number", "on_message: a name or a number")
  need(type(opts) == "table", "on_message: the options are a table")
  for k in pairs(opts) do need(OPTIONS[k], "on_message: unknown option " .. tostring(k)) end
  need(type(fn) == "function" or (opts.block and fn == nil), "on_message: a function")
  return handle(listeners, { which = which, opts = opts, fn = fn })
end

-- The game registers its messages with the map, so a block is kept by what the script said.
function hl.block_message(which, mode)
  need(mode == nil or mode == "once" or mode == "always", "block_message: once, always or nil")
  need(type(which) == "string" or type(which) == "number", "block_message: a name or a number")
  local id = number_of(which)
  local name = id and hl.message_name(id)
  if id then blocks[id] = nil end
  if name then blocks[name] = nil end
  need(mode == nil or count_keys(blocks) < MAX_LISTENERS, "block_message: too many")
  blocks[which] = mode
  update()
end

-- The key of the block that holds message `id`, and its mode.
local function block_of(id)
  if blocks[id] then return id, blocks[id] end
  local name = by_id[id] and by_id[id].name
  if name and blocks[name] then return name, blocks[name] end
end

function hl.message_blocked(which)
  local id = number_of(which)
  if not id then return blocks[which] end
  info(id)
  return select(2, block_of(id))
end

local Message = {}
Message.__index = Message

function Message:count() return #self.codes end

function Message:type(i)
  local code = self.codes[i]
  return code == "*" and "bytes" or TYPE[code]
end

function Message:get(i)
  local code = self.codes[i]
  if code == "*" then return self.parts[i] end
  if code then return decode(code, self.parts[i]) end
end

function Message:args()
  local out = {}
  for i = 1, #self.codes do out[i] = self:get(i) end
  return out
end

function Message:set(i, value)
  need(not self.after, "on_message: a listener after the send changes nothing")
  local code = self.codes[i]
  need(code, "on_message: no argument " .. tostring(i))
  local bytes, why = encode(code, value)
  need(bytes, "on_message: " .. tostring(why))
  local total = #bytes - #self.parts[i]
  for _, p in ipairs(self.parts) do total = total + #p end
  local wrong = wrong_size(self.id, total)
  need(not wrong, "on_message: " .. tostring(wrong))
  self.parts[i], self.changed = bytes, true
end

function Message:stop()
  need(not self.after, "on_message: a listener after the send changes nothing")
  self.stopped = true
end

local function matches(value, wanted)
  if type(wanted) == "function" then return wanted(value) end
  return value == wanted
end

local function wants(l, m)
  local o = l.opts
  if (o.after or false) ~= m.after then return false end
  if o.player and o.player ~= m.player then return false end
  if o.alive or o.dead or o.bots == false then
    local i = m.player and core.info(m.player)
    if o.bots == false and i and i.bot then return false end
    if o.alive and not (i and i.alive) then return false end
    if o.dead and not (i and not i.alive) then return false end
  end
  for at, wanted in pairs(o.where or {}) do
    if not matches(m:get(at), wanted) then return false end
  end
  return true
end

-- The listeners of a list, as it was when the event came.
local function each(list, event, fits)
  local now = {}
  for i, l in ipairs(list) do now[i] = l end
  for _, l in ipairs(now) do
    local ok, e = pcall(function()
      if not fits(l, event) then return end
      if l.opts.once then l.handle:stop() end
      if l.opts.block then event:stop() end
      if l.fn and l.fn(event) == hl.BLOCK then event:stop() end
    end)
    if not ok then hl.log("error: " .. tostring(e)) end
    if event.stopped then break end
  end
end

local function on_send(id, dest, ent, body, after, x, y, z, placed)
  info(id)
  local key, mode = block_of(id)
  if mode then
    if after then return end
    if mode == "once" then
      blocks[key] = nil
      update()
    end
    return false
  end
  local name = by_id[id] and by_id[id].name
  local codes, parts = split(LAYOUT[name], body)
  -- Constants first: `fast.lua` says why.
  local m = { id = 0, name = "", dest = "", after = false, codes = false, parts = false }
  m.id, m.name, m.dest, m.after, m.codes, m.parts = id, name, dest, after, codes, parts
  m.origin = placed and { x, y, z } or nil
  setmetatable(m, Message)
  if ent ~= 0 then
    m.entity = ent
    if ent <= hl.max_clients() then m.player = ent end
  end
  local mine = {}
  for _, l in ipairs(listeners) do
    if number_of(l.which) == id then mine[#mine + 1] = l end
  end
  each(mine, m, wants)
  if m.stopped then return false end
  if m.changed then return table.concat(m.parts) end
end

-- A player as a log line names one: "Name<userid><authid><team>".
function hl.parse_log_player(text)
  local name, userid, auth, team = tostring(text):match("^(.-)<(%-?%d+)><([^<>]*)><([^<>]*)>$")
  if not name then return nil end
  userid = tonumber(userid)
  local player
  for p = 1, hl.max_clients() do
    if core.userid(p) == userid then player = p end
  end
  return { name = name, userid = userid, auth = auth, team = team, player = player }
end

local Line = {}
Line.__index = Line

function Line:stop() self.stopped = true end

-- The parts of a line: what stands in quotes, in parentheses, and between them.
local function parse_line(text)
  local args, quoted, players = {}, {}, {}
  local function plain(s)
    s = s:match("^%s*(.-)%s*$")
    if s ~= "" then args[#args + 1] = s end
  end
  local at = 1
  while at <= #text do
    local first, _, open = text:find('(["(])', at)
    if not first then break end
    local last = text:find(open == '"' and '"' or ")", first + 1, true)
    if not last then break end
    plain(ssub(text, at, first - 1))
    local inside = ssub(text, first + 1, last - 1)
    -- `(position "1 2 3")` stays one part.
    args[#args + 1] = inside
    if open == '"' then
      quoted[#quoted + 1] = inside
      players[#players + 1] = hl.parse_log_player(inside)
    end
    at = last + 1
  end
  plain(ssub(text, at))
  return setmetatable({ text = text, args = args, quoted = quoted, players = players }, Line)
end

local LOG_OPTIONS = { match = true, count = true, where = true, once = true, block = true }

function hl.on_log(opts, fn)
  if type(opts) == "function" then opts, fn = nil, opts end
  opts = opts or {}
  need(type(opts) == "table", "on_log: the options are a table")
  for k in pairs(opts) do need(LOG_OPTIONS[k], "on_log: unknown option " .. tostring(k)) end
  need(type(fn) == "function" or (opts.block and fn == nil), "on_log: a function")
  return handle(logs, { opts = opts, fn = fn })
end

local function line_fits(l, line)
  local o = l.opts
  if o.count and o.count ~= #line.args then return false end
  if o.match then
    local found = false
    for _, a in ipairs(line.args) do found = found or a == o.match end
    if not found then return false end
  end
  for at, wanted in pairs(o.where or {}) do
    if not matches(line.args[at], wanted) then return false end
  end
  return true
end

local function on_line(text)
  local line = parse_line((text:gsub("[\r\n]+$", "")))
  each(logs, line, line_fits)
  if line.stopped then return false end
end

core.tap(function(what, ...)
  if what == "message" then return on_send(...) end
  if what == "log" then return on_line(...) end
  if #listeners + #logs > 0 or next(blocks) then update() end
end)

local REACH = { unreliable = 1, broadcast = 2, pvs = 3, pas = 4 }

-- A message of a script has the right size, or the script gets an error. A list of values
-- is written as the message's layout says.
local quick_message = core.quick_message

-- The layout of the user message `id` when it is numbers alone, else false.
local function numbers_of(id)
  local m = info(id)
  if m.numbers == nil then
    local layout = id >= 64 and LAYOUT[m.name]
    m.numbers = layout and #layout <= 12 and not layout:find("S", 1, true) and layout or false
  end
  return m.numbers, m.size or -1
end

function hl.send_message(player, name, data, opts)
  local id = number_of(name)
  if not id then return false end
  if quick_message and opts == nil and type(data) == "table" and info(id) then
    local numbers, size = numbers_of(id)
    if numbers then
      local sent = quick_message(player, id, numbers, data, size)
      if sent ~= nil then return sent end
    end
  end
  data = data or ""
  if type(data) == "table" then
    local m = info(id)
    local layout = m and LAYOUT[m.name]
    need(layout, "send_message: " .. tostring(name) .. " takes bytes")
    need(#data <= #layout, "send_message: " .. tostring(name) .. " takes " .. #layout .. " values")
    local parts = {}
    for i = 1, #data do
      local bytes, why = encode(layout:sub(i, i), data[i])
      need(bytes, "send_message: value " .. i .. ": " .. tostring(why))
      parts[i] = bytes
    end
    data = table.concat(parts)
  end
  need(type(data) == "string", "send_message: bytes or a list of values")
  local wrong = wrong_size(id, #data, true)
  need(not wrong, "send_message: " .. tostring(wrong))
  -- Where else than to one player or all: see the guide.
  local reach = opts and opts.reach
  need(reach == nil or REACH[reach], "send_message: reach is unreliable, broadcast, pvs or pas")
  local o = opts and opts.origin or {}
  if reach == "pvs" or reach == "pas" then
    need(type(o[1]) == "number" and type(o[2]) == "number" and type(o[3]) == "number",
      "send_message: " .. reach .. " needs origin = {x, y, z}")
  end
  return core.send(player, id < 64 and id or info(id).name, data, opts and opts.listen or false,
    reach and REACH[reach], o[1], o[2], o[3])
end

-- `hl.kill(player, {silent = true})` leaves the kill out of the players' kill list.
local kill = hl.kill
function hl.kill(player, opts, ...)
  -- Anything but options goes to the action, which says what is wrong with it.
  if opts == nil then return kill(player) end
  if type(opts) ~= "table" then return kill(player, opts, ...) end
  need(select("#", ...) == 0, "kill: too many arguments")
  if type(player) == "userdata" then player = hl.ent(player) end
  if opts.silent and number_of("DeathMsg") then
    local until_ = hl.clock() + 1
    local quiet
    -- First, so that no other listener hears of this kill.
    quiet = handle(listeners, { which = "DeathMsg", opts = {}, fn = function(m)
      local late = hl.clock() > until_
      if late or m:get(2) == player then
        quiet:stop()
        if not late then m:stop() end
      end
    end }, true)
  end
  return kill(player)
end
