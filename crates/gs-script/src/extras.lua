-- `hl.regex`, texts of all alphabets, hashes, `hl.geo`, `hl.socket`, `hl.http` and what
-- plugins do together. `core` is what Rust gives only to this file.
local hl, core = ...

local type, error, setmetatable, select, ipairs, pairs = type, error, setmetatable, select, ipairs, pairs
local rad, sin, cos, asin, sqrt, min = math.rad, math.sin, math.cos, math.asin, math.sqrt, math.min

local function need(ok, what)
  if not ok then error("hl." .. what, 3) end
end

-- Regular expressions.

local Regex = {}
Regex.__index = Regex

function hl.regex(pattern, flags)
  need(type(pattern) == "string", "regex needs a pattern")
  flags = flags or ""
  local ok, why = core.regex("check", pattern, flags)
  if not ok then return nil, why end
  return setmetatable({ pattern = pattern, flags = flags }, Regex)
end

function hl.regex_escape(text)
  return (text:gsub("[%^%$%.%|%?%*%+%(%)%[%]{}\\#&%-~]", "\\%0"))
end

local quick_match, quick_test = core.quick_match, core.quick_test

function Regex:match(text, start)
  if quick_match then
    local found = quick_match(self.pattern, self.flags, text, start)
    if found ~= false then return found end
  end
  return core.regex("match", self.pattern, self.flags, text, start)
end

function Regex:test(text)
  if quick_test then
    local found = quick_test(self.pattern, self.flags, text)
    if found ~= nil then return found end
  end
  return core.regex("match", self.pattern, self.flags, text) ~= nil
end

function Regex:all(text, limit)
  return core.regex("all", self.pattern, self.flags, text, limit)
end

function Regex:replace(text, with, limit)
  if type(with) ~= "function" then
    return core.regex("replace", self.pattern, self.flags, text, with, limit)
  end
  local out, at, count = {}, 1, 0
  for _, found in ipairs(self:all(text, limit)) do
    local new = with(found)
    out[#out + 1] = text:sub(at, found.from - 1)
    out[#out + 1] = new or found[0]
    at, count = found.to + 1, count + 1
  end
  out[#out + 1] = text:sub(at)
  return table.concat(out), count
end

-- Texts of all alphabets.

function hl.upper(text) return core.text("upper", text) end
function hl.lower(text) return core.text("lower", text) end
function hl.title(text) return core.text("title", text) end
function hl.utf8_len(text) return core.text("len", text) end
function hl.utf8_sub(text, first, last) return core.text("sub", text, first, last) end
function hl.utf8_cut(text, bytes) return core.text("cut", text, bytes) end

local CLASSES = {
  letter = "\\p{L}", upper = "\\p{Lu}", lower = "\\p{Ll}", digit = "\\p{Nd}",
  alnum = "[\\p{L}\\p{Nd}]", space = "\\s", punct = "\\p{P}", symbol = "\\p{S}",
  control = "\\p{Cc}",
}

function hl.is_text(text, class)
  local set = CLASSES[class]
  need(set, "is_text: the classes are letter, upper, lower, digit, alnum, space, punct, symbol and control")
  return core.regex("match", "\\A" .. set .. "+\\z", "", text) ~= nil
end

-- Hashes.

function hl.hash(kind, text) return core.hash(kind, text) end

function hl.hash_file(kind, path, done)
  core.hash(kind, "") -- an error for a kind that is not one
  return core.file(kind, path, nil, done)
end

-- Where an address is.

function hl.geo(who, language)
  if type(who) == "number" then
    local info = hl.player_info(who)
    if not info or not info.ip then return nil end
    return core.geo(info.ip, language or hl.language(who))
  end
  need(type(who) == "string", "geo needs a player or an address")
  return core.geo(who, language or hl.language(0))
end

local function place(at)
  if type(at) ~= "table" then at = hl.geo(at) end
  if at and at.latitude and at.longitude then return rad(at.latitude), rad(at.longitude) end
end

-- Kilometres over the ground, or nil when a place is not known.
function hl.geo_distance(a, b)
  local la, oa = place(a)
  local lb, ob = place(b)
  if not la or not lb then return nil end
  local h = sin((lb - la) / 2) ^ 2 + cos(la) * cos(lb) * sin((ob - oa) / 2) ^ 2
  return 2 * 6371 * asin(min(1, sqrt(h)))
end

-- Sockets and requests.

local Socket = {}
Socket.__index = Socket

local function nothing() end

function hl.socket(spec)
  need(type(spec) == "table", "socket takes a table")
  local s = setmetatable({}, Socket)
  local function given(fn)
    if not fn then return nothing end
    return function(x) return fn(s, x) end
  end
  local id, why = core.socket(spec.type or "tcp", spec.host, spec.port, spec.timeout,
    given(spec.on_connect), given(spec.on_data), given(spec.on_close))
  if not id then return nil, why end
  s.id = id
  return s
end

function Socket:send(bytes) return core.send(self.id, bytes) end
function Socket:close() core.close(self.id) end

local function request(method, url, body, opts, done)
  if type(opts) == "function" then opts, done = nil, opts end
  opts = opts or {}
  local headers = {}
  for name, value in pairs(opts.headers or {}) do
    headers[#headers + 1] = name
    headers[#headers + 1] = value
  end
  return core.http(method, url, body, headers, opts.timeout, done)
end

hl.http = {
  get = function(url, opts, done) return request("get", url, nil, opts, done) end,
  head = function(url, opts, done) return request("head", url, nil, opts, done) end,
  delete = function(url, opts, done) return request("delete", url, nil, opts, done) end,
  post = function(url, body, opts, done) return request("post", url, body, opts, done) end,
  put = function(url, body, opts, done) return request("put", url, body, opts, done) end,
  patch = function(url, body, opts, done) return request("patch", url, body, opts, done) end,
}

-- Plugins together.

-- What the functions of serve.lua need; nothing without compiled code.
local count, arg, answer, held = core.count, core.arg, core.answer, core.held
local caller_of = core.caller_of or function(go) return go end
local firer_of = core.firer_of or caller_of

function hl.provide(name, functions)
  core.provide(name, functions, count, arg, answer, held)
end

function hl.use(name, opts)
  local there, why = core.use(name, opts and opts.optional)
  if not there then return nil, why end
  return setmetatable({}, {
    __index = function(proxy, fn)
      local call = caller_of(core.func(name, fn))
      rawset(proxy, fn, call)
      return call
    end,
  })
end

function hl.event(name, opts)
  need(type(name) == "string", "event needs a name")
  local stop = opts and opts.stop and true or false
  return { name = name, stop = stop, fire = firer_of(core.caster(name, stop)) }
end

function hl.on_event(name, handler, opts)
  core.hear(name, opts and opts.priority or 0, handler, count, arg, answer, held)
end

hl.shared = setmetatable({}, {
  __index = function(_, name) return core.shared_get(name) end,
  __newindex = function(_, name, value) core.shared_set(name, value) end,
  __metatable = false,
})

function hl.caller() return core.caller() end
function hl.plugins() return core.plugins() end

function hl.plugin_info(name)
  for _, plugin in ipairs(core.plugins()) do
    if plugin.name == name then return plugin end
  end
end
