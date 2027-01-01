-- The fast way of the calls plugins make most: see fast.rs. Each function here takes the
-- plain arguments, and gives everything else to the C function that it stands in front of.
-- Runs before the other built-in files, so that they use these functions too. No value of
-- `ffi` may leave this file.
local hl, core, ffi, host_at, out_at, new_table, F, IDS, KINDS, RULES, RULE_KINDS = ...

local type, select, rawget, ipairs, next = type, select, rawget, ipairs, next
local unpack = unpack
local find, sub = string.find, string.sub
local cast, text_of = ffi.cast, ffi.string

-- Never assigned again: LuaJIT then puts them into the compiled code as constants.
local host = cast("void *", host_at)
local out = cast([[struct {
  int32_t count;
  int32_t kinds[4];
  double numbers[4];
  const char *texts[4];
  int32_t lens[4];
  double n[12];
  const char *text;
  uint8_t list[32];
  int32_t spans[32];
  uint16_t ents[64];
} *]], out_at)
local N, LIST, ENTS, SPANS = out.n, out.list, out.ents, out.spans
local KIND, NUM, TXT, LEN = out.kinds, out.numbers, out.texts, out.lens

local get_number = cast("double (*)(void *, double, int)", F.get_number)
local get_vector = cast("int (*)(void *, double, int)", F.get_vector)
local get_text = cast("int (*)(void *, double, int)", F.get_text)
local set_number = cast("int (*)(void *, double, int, double)", F.set_number)
local set_vector = cast("int (*)(void *, double, int, double, double, double)", F.set_vector)
local rules_number = cast("double (*)(void *, int)", F.rules_number)
local cvar_number = cast("double (*)(void *, double)", F.cvar)
local cvar_text = cast("int (*)(void *, double)", F.cvar_text)
local is_valid = cast("int (*)(void *, double)", F.valid)
local userid = cast("int (*)(void *, double)", F.userid)
local user_info = cast("int (*)(void *, double, const char *, int)", F.user_info)
local players = cast("int (*)(void *, int, int, int)", F.players)
local forward = cast("int (*)(void *, double)", F.forward)
local trace = cast(
  "int (*)(void *, double, double, double, double, double, double, int, double)", F.trace)
local contents = cast("int (*)(void *, double, double, double)", F.contents)
local near = cast("int (*)(void *, double, double, double, double)", F.near)
local settings = cast("double (*)(void *)", F.settings)
local message = cast("int (*)(void *, double, int, const char *, int, int)", F.message)
local regex_match = cast(
  "int (*)(void *, const char *, int, const char *, int, const char *, int, double)",
  F.regex_match)

-- The kinds of a row. An entity is nil for none, which the engine keeps as -1 and the
-- game as 0.
local NUMBER, VECTOR, TEXT, ENTITY, GAME_ENTITY = 1, 2, 3, 4, 5

-- Why all functions here end in `...`: LuaJIT compiles a function that is called often on its
-- own, for the kind of value that it had then. A loop that needs another kind goes on from
-- that code and is not compiled as a whole, which makes it two or three times slower.
-- LuaJIT never does this to a function with `...`; it becomes a part of each loop.

local c_get = hl.get
function hl.get(ent, field, ...)
  local id = IDS[field]
  if id and type(ent) == "number" then
    local kind = KINDS[id]
    if kind == NUMBER then
      local n = get_number(host, ent, id)
      if n == n then return n end
    elseif kind == VECTOR then
      if get_vector(host, ent, id) ~= 0 then return N[0], N[1], N[2] end
    elseif kind == TEXT then
      local len = get_text(host, ent, id)
      if len >= 0 then return text_of(out.text, len) end
    else
      local n = get_number(host, ent, id)
      if n == (kind == ENTITY and -1 or 0) then return nil end
      if n == n then return n end
    end
  end
  return c_get(ent, field)
end

local c_set = hl.set
function hl.set(ent, field, ...)
  local id = IDS[field]
  if id and type(ent) == "number" then
    local count = select("#", ...)
    if count == 1 then
      local v = ...
      if type(v) == "number" and set_number(host, ent, id, v) ~= 0 then return end
    elseif count == 3 and KINDS[id] == VECTOR then
      local x, y, z = ...
      if type(x) == "number" and type(y) == "number" and type(z) == "number"
        and set_vector(host, ent, id, x, y, z) ~= 0 then
        return
      end
    end
  end
  return c_set(ent, field, ...)
end

local c_rules_get = hl.rules_get
function hl.rules_get(name, ...)
  local id = type(name) == "string" and RULES[name]
  if id then
    local n = rules_number(host, id)
    if n == 0 and RULE_KINDS[id] == GAME_ENTITY then return nil end
    if n == n then return n end
  end
  return c_rules_get(name)
end

local CLASSNAME, ORIGIN = IDS.classname, IDS.origin

local c_classname = hl.classname
function hl.classname(ent, ...)
  if type(ent) == "number" then
    local len = get_text(host, ent, CLASSNAME)
    if len >= 0 then return text_of(out.text, len) end
  end
  return c_classname(ent)
end

local c_origin = hl.origin
function hl.origin(ent, ...)
  if type(ent) == "number" and get_vector(host, ent, ORIGIN) ~= 0 then
    return N[0], N[1], N[2]
  end
  return c_origin(ent)
end

for _, name in ipairs({ "time", "real_time", "host_frame_time", "max_clients" }) do
  local c, f = hl[name], cast("double (*)(void *)", F[name])
  hl[name] = function()
    local n = f(host)
    if n == n then return n end
    return c()
  end
end

local c_valid = hl.valid
function hl.valid(ent, ...)
  if type(ent) == "number" then
    local there = is_valid(host, ent)
    if there >= 0 then return there == 1 end
  end
  return c_valid(ent)
end

local c_userid = core.userid
function core.userid(player, ...)
  if type(player) == "number" then
    local id = userid(host, player)
    if id > 0 then return id end
    if id == 0 then return nil end
  end
  return c_userid(player)
end

local c_user_info = core.user_info
function core.user_info(player, key, ...)
  if type(player) == "number" and type(key) == "string" then
    local len = user_info(host, player, key, #key)
    if len >= 0 then return text_of(out.text, len) end
  end
  return c_user_info(player, key)
end

local c_cvar = hl.cvar
function hl.cvar(options, ...)
  local cvar = c_cvar(options)
  local handle, c_number, c_bool, c_text = N[0], cvar.number, cvar.bool, cvar.get
  function cvar.number()
    local n = cvar_number(host, handle)
    if n == n then return n end
    return c_number()
  end
  function cvar.bool()
    local n = cvar_number(host, handle)
    if n == n then return n ~= 0 end
    return c_bool()
  end
  function cvar.get()
    local len = cvar_text(host, handle)
    if len >= 0 then return text_of(out.text, len) end
    return c_text()
  end
  return cvar
end

-- A table here with fields starts from a constructor of constants alone, which are then
-- replaced. The bytecode that all plugins but the first load forgets the fields
-- without a constant value, and such a table grows step by step at each use.

-- A loop of a few rounds inside a script's loop keeps LuaJIT from compiling the outer one
-- as a whole, so what is short here is written out.
local function put(list, from, i, count, ...)
  if i > count then return true end
  list[i] = from[i - 1]
end

-- Writes the first `count` numbers of `from` to the list `l`.
local function fill(l, from, count, ...)
  if put(l, from, 1, count) or put(l, from, 2, count) or put(l, from, 3, count)
    or put(l, from, 4, count) or put(l, from, 5, count) or put(l, from, 6, count)
    or put(l, from, 7, count) or put(l, from, 8, count) or put(l, from, 9, count)
    or put(l, from, 10, count) or put(l, from, 11, count) or put(l, from, 12, count)
    or put(l, from, 13, count) or put(l, from, 14, count) or put(l, from, 15, count)
    or put(l, from, 16, count) or put(l, from, 17, count) or put(l, from, 18, count)
    or put(l, from, 19, count) or put(l, from, 20, count) or put(l, from, 21, count)
    or put(l, from, 22, count) or put(l, from, 23, count) or put(l, from, 24, count) then
    return l
  end
  for i = 25, count do l[i] = from[i - 1] end
  return l
end

-- The players that are alive or not, of a team (1 to 3), and also those still connecting.
-- nil for what is not asked. They go to the list `into`, or to a new one. No list when the
-- slow way must answer.
function core.players(alive, team, connecting, into, ...)
  local count = players(host, alive == nil and -1 or alive and 1 or 0, team or -1,
    connecting and 1 or 0)
  if count < 0 then return nil end
  if into == nil then return fill(new_table(count, 0), LIST, count) end
  if into[count + 1] ~= nil then core.cut(into, count) end
  return fill(into, LIST, count)
end

-- A number that changes when the settings are read again.
function core.settings(...) return settings(host) end

-- The three numbers of the direction `ent` looks in.
function core.forward(ent, ...)
  if type(ent) == "number" and forward(host, ent) ~= 0 then
    return N[0], N[1], N[2]
  end
end

local function point(p, ...)
  if type(p) == "table" then
    local x, y, z = rawget(p, 1), rawget(p, 2), rawget(p, 3)
    if type(x) == "number" and type(y) == "number" and type(z) == "number" then return x, y, z end
  end
end

local c_trace = hl.trace
function hl.trace(from, to, options, ...)
  local x, y, z = point(from)
  local tx, ty, tz = point(to)
  local flags, ignore = 0, -1
  local plain = x and tx
  if plain and options ~= nil then
    plain = type(options) == "table" and rawget(options, "hull") == nil
      and rawget(options, "model") == nil and rawget(options, "box") == nil
    if plain then
      ignore = rawget(options, "ignore")
      if ignore == nil then
        ignore = -1
      elseif type(ignore) ~= "number" or ignore < 0 then
        plain = false
      end
      if rawget(options, "monsters") == false then flags = 1 end
      if rawget(options, "glass") == false then flags = flags + 0x100 end
    end
  end
  if plain and trace(host, x, y, z, tx, ty, tz, flags, ignore) ~= 0 then
    local n = N
    local bits = n[10]
    local t = {
      hit = 0, fraction = 0, pos = 0, normal = 0, dist = 0, hitgroup = 0, start_solid = 0,
      all_solid = 0, open = 0, water = 0,
    }
    t.hit, t.fraction, t.dist, t.hitgroup = n[8], n[6], n[7], n[9]
    t.pos, t.normal = { n[0], n[1], n[2] }, { n[3], n[4], n[5] }
    t.start_solid, t.all_solid = bits % 2 >= 1, bits % 4 >= 2
    t.open, t.water = bits % 8 >= 4, bits >= 8
    return t
  end
  return c_trace(from, to, options)
end

-- What is near a point or an entity, when nothing else is asked.
local c_find = hl.find
function hl.find(query, ...)
  if type(query) == "table" then
    local a = next(query)
    local b = next(query, a)
    if a == "near" and b == "radius" or a == "radius" and b == "near" then
      local radius, x, y, z = rawget(query, "radius"), rawget(query, "near"), nil, nil
      if type(x) == "number" then
        if get_vector(host, x, ORIGIN) == 0 then return c_find(query) end
        x, y, z = N[0], N[1], N[2]
      else
        x, y, z = point(x)
      end
      if x and type(radius) == "number" and next(query, b) == nil then
        local count = near(host, x, y, z, radius)
        if count >= 0 then return fill(new_table(count, 0), ENTS, count) end
      end
    end
  end
  return c_find(query)
end

local c_contents = hl.point_contents
function hl.point_contents(p, ...)
  local x, y, z = point(p)
  if x then
    local n = contents(host, x, y, z)
    if n ~= 0 then return n end
  end
  return c_contents(p)
end

-- The value `i` of a message. True goes on, false ends the list, nil is no number.
local function number(data, i, count, ...)
  if i > count then return false end
  local v = data[i]
  if type(v) ~= "number" then return nil end
  N[i - 1] = v
  return true
end

-- `core.send` of a message of numbers alone: `codes` are their types in the message's
-- layout and `size` its length, -1 for any. nil for what `core.send` must do or refuse.
function core.quick_message(player, id, codes, data, size, ...)
  local count = #codes
  if type(player) ~= "number" or #data ~= count then return nil end
  local more = number(data, 1, count) and number(data, 2, count) and number(data, 3, count)
    and number(data, 4, count) and number(data, 5, count) and number(data, 6, count)
    and number(data, 7, count) and number(data, 8, count) and number(data, 9, count)
    and number(data, 10, count) and number(data, 11, count) and number(data, 12, count)
  if more == nil then return nil end
  local sent = message(host, player, id, codes, count, size)
  if sent >= 0 then return sent == 1 end
end

-- A group of the last match.
local function group(text, i, ...)
  local from = SPANS[2 * i]
  if from >= 0 then return sub(text, from + 1, SPANS[2 * i + 1]) end
end

-- `core.regex("match", ...)`, with false for what that must do.
function core.quick_match(pattern, flags, text, start, ...)
  if type(text) ~= "string" then return false end
  if start == nil then start = 1 elseif type(start) ~= "number" then return false end
  local count = regex_match(host, pattern, #pattern, flags, #flags, text, #text, start)
  if count == 0 then return nil end
  if count < 0 then return false end
  local from, to = SPANS[0] + 1, SPANS[1]
  local whole = sub(text, from, to)
  local found
  if count == 1 then
    found = { [0] = "", from = 0, to = 0 }
  elseif count == 2 then
    found = { [0] = "", "", from = 0, to = 0 }
    found[1] = group(text, 1)
  elseif count == 3 then
    found = { [0] = "", "", "", from = 0, to = 0 }
    found[1], found[2] = group(text, 1), group(text, 2)
  else
    found = new_table(count - 1, 2)
    found[1], found[2], found[3] = group(text, 1), group(text, 2), group(text, 3)
  end
  found[0], found.from, found.to = whole, from, to
  for i = 4, count - 1 do found[i] = group(text, i) end
  return found
end

-- What `serve.lua` takes the arguments of a call from another plugin with, and gives the
-- results back with: see `Plain` in fast.rs.
function core.count(...) return out.count end

function core.arg(i, ...)
  local kind = KIND[i]
  if kind == 1 then return NUM[i] end
  if kind == 0 then return nil end
  if kind == 4 then return text_of(TXT[i], LEN[i]) end
  return kind == 3
end

-- Whether `v` is plain, and then has the place `i`.
local function give(i, v, ...)
  local kind = type(v)
  if kind == "number" then
    KIND[i], NUM[i] = 1, v
  elseif kind == "nil" then
    KIND[i] = 0
  elseif kind == "boolean" then
    KIND[i] = v and 3 or 2
  elseif kind == "string" and #v <= 262144 then
    -- It is read before this state runs again, so nothing collects it.
    KIND[i], TXT[i], LEN[i] = 4, v, #v
  else
    return false
  end
  return true
end

-- The function that a script calls for `go`, which calls into another plugin. Numbers and
-- booleans go through memory. `go` is called last, as LuaJIT cannot compile what follows.
function core.caller_of(go)
  return function(...)
    local count = select("#", ...)
    local a, b, c, d = ...
    if count == 0 or count <= 4 and type(a) ~= "string" and give(0, a)
      and (count < 2 or type(b) ~= "string" and give(1, b))
      and (count < 3 or type(c) ~= "string" and give(2, c))
      and (count < 4 or type(d) ~= "string" and give(3, d)) then
      out.count = count
      return go()
    end
    -- The stack holds a text until it is read.
    out.count = -1
    return go(...)
  end
end

-- The same for `fire` of an event.
function core.firer_of(go)
  return function(event, ...)
    local count = select("#", ...)
    local a, b, c, d = ...
    if type(event) == "table" and (count == 0 or count <= 4 and type(a) ~= "string" and give(0, a)
      and (count < 2 or type(b) ~= "string" and give(1, b))
      and (count < 3 or type(c) ~= "string" and give(2, c))
      and (count < 4 or type(d) ~= "string" and give(3, d))) then
      out.count = count
      return go()
    end
    out.count = -1
    return go(event, ...)
  end
end

local held, held_count

-- False for plain results. True for others, which `core.held` then returns.
function core.answer(...)
  local count = select("#", ...)
  if count == 0 then
    out.count = 0
    return false
  end
  local a, b, c, d = ...
  if count <= 4 and give(0, a) and (count < 2 or give(1, b)) and (count < 3 or give(2, c))
    and (count < 4 or give(3, d)) then
    out.count = count
    return false
  end
  out.count = -1
  held, held_count = { ... }, count
  return true
end

function core.held()
  local list = held
  held = nil
  return unpack(list, 1, held_count)
end

-- Whether an expression matches; nil for what `core.regex` must do.
function core.quick_test(pattern, flags, text, ...)
  if type(text) ~= "string" then return nil end
  local count = regex_match(host, pattern, #pattern, flags, #flags, text, #text, 1)
  if count >= 0 then return count > 0 end
end

-- `string.gsub` of a pattern that stands for one text, by a plain text. LuaJIT compiles
-- all of it, where it leaves compiled code for the C function. That one is called last in
-- the function, so its errors name the script's line.
local gsub = string.gsub
local MOST_LITERALS, MOST_FOUND = 256, 8
local literals, literal_count = {}, 0

-- The text that `pattern` stands for, or false.
local function learn(pattern, ...)
  local rest = gsub(pattern, "%%%p", "")
  local text = pattern ~= "" and not find(rest, "[%^%$%(%)%%%.%[%]%*%+%-%?%z]")
    and gsub(pattern, "%%(%p)", "%1")
  if literal_count == MOST_LITERALS then literals, literal_count = {}, 0 end
  literals[pattern], literal_count = text, literal_count + 1
  return text
end

function string.gsub(s, pattern, new, limit, ...)
  if limit == nil and type(s) == "string" and type(pattern) == "string"
    and type(new) == "string" then
    local text = literals[pattern]
    if text == nil then text = learn(pattern) end
    if text and not find(new, "%", 1, true) then
      local from, to = find(s, text, 1, true)
      if not from then return s, 0 end
      local done, at, count = "", 1, 0
      while from do
        count = count + 1
        -- Each step copies what is done: many matches are better off in C.
        if count > MOST_FOUND then return gsub(s, pattern, new) end
        done, at = done .. sub(s, at, from - 1) .. new, to + 1
        from, to = find(s, text, at, true)
      end
      return done .. sub(s, at), count
    end
  end
  return gsub(s, pattern, new, limit)
end
