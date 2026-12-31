-- `hl.json`, `hl.file`, `hl.store` and `hl.database`. `core` is what Rust gives only to
-- this file.
local hl, core = ...

local type, error = type, error

-- JSON.

local encode = core.json_encode

hl.json = {
  null = core.null,
  array = core.json_array,
  decode = core.json_decode,
  encode = encode,
  valid = core.json_valid,
  -- Names are written in order, so two equal values give the same text.
  equals = function(a, b)
    local x, e = encode(a)
    if not x then error("hl.json.equals: " .. e, 2) end
    local y, f = encode(b)
    if not y then error("hl.json.equals: " .. f, 2) end
    return x == y
  end,
}

-- Files.

local select, unpack, setmetatable = select, unpack, setmetatable

local function file(op, path, second, done)
  return core.file(op, path, second, done)
end

hl.file = {
  read = function(path, done) return file("read", path, nil, done) end,
  write = function(path, data, done) return file("write", path, data, done) end,
  append = function(path, data, done) return file("append", path, data, done) end,
  delete = function(path, done) return file("delete", path, nil, done) end,
  rename = function(from, to, done) return file("rename", from, to, done) end,
  list = function(path, done)
    if type(path) == "function" then path, done = "", path end
    return file("list", path or "", nil, done)
  end,
  exists = function(path, done) return file("exists", path, nil, done) end,
  size = function(path, done) return file("size", path, nil, done) end,
  time = function(path, done) return file("time", path, nil, done) end,
  mkdir = function(path, done) return file("mkdir", path, nil, done) end,
  rmdir = function(path, done) return file("rmdir", path, nil, done) end,
}

-- One number, or a list of them, as bytes.
function hl.file.pack(kind, ...)
  local first = ...
  if type(first) == "table" then return core.pack(kind, unpack(first)) end
  return core.pack(kind, ...)
end

function hl.file.unpack(kind, bytes, place, count)
  local list = core.unpack(kind, bytes, place or 1, count or 1)
  if count then return list end
  return list[1]
end

local SIZES = { i8 = 1, u8 = 1, i16 = 2, u16 = 2, i32 = 4, u32 = 4, f32 = 4 }

local Handle = {}
Handle.__index = Handle

local function op(self, name, a, b) return core.file_handle(name, self.id, a, b) end

function Handle:read(bytes) return op(self, "read", bytes) end
function Handle:line() return op(self, "line") end
function Handle:lines() return function() return op(self, "line") end end
function Handle:write(...)
  for i = 1, select("#", ...) do
    local ok, e = op(self, "write", (select(i, ...)))
    if not ok then return nil, e end
  end
  return true
end
function Handle:seek(whence, offset) return op(self, "seek", whence or "cur", offset or 0) end
function Handle:tell() return op(self, "seek", "cur", 0) end
function Handle:eof() return op(self, "eof") end
function Handle:flush() return op(self, "flush") end
function Handle:close() return op(self, "close") end
function Handle:read_num(kind, count)
  local size = SIZES[kind]
  if not size then error("a number kind is i8, u8, i16, u16, i32, u32 or f32", 2) end
  local want = size * (count or 1)
  local bytes, e = op(self, "read", want)
  if not bytes then return nil, e end
  if count then return hl.file.unpack(kind, bytes, 1, count) end
  if #bytes < size then return nil end
  return hl.file.unpack(kind, bytes)
end
function Handle:write_num(kind, ...) return op(self, "write", hl.file.pack(kind, ...)) end

function hl.file.open(path, mode)
  local id, e = core.file_open(path, mode)
  if not id then return nil, e end
  return setmetatable({ id = id }, Handle)
end

-- Stores.

local Store = {}
Store.__index = Store

local function store(self, op, a, b, c) return core.store(op, self.name, a, b, c) end

function Store:get(key) return store(self, "get", key) end
function Store:set(key, value, keep) return store(self, "set", key, value, keep) end
function Store:touch(key) return store(self, "touch", key) end
function Store:remove(key) return store(self, "remove", key) end
function Store:prune(age) return store(self, "prune", age) end
function Store:keys(start) return store(self, "keys", start) end

function hl.store(name)
  core.store("open", name)
  return setmetatable({ name = name }, Store)
end

-- Databases.

local Database = {}
Database.__index = Database

function Database:query(sql, values, done)
  if type(values) == "function" then values, done = nil, values end
  return core.query(self.name, sql, values, done, false)
end

function Database:transaction(queries, done)
  return core.query(self.name, queries, nil, done, true)
end

function Database:escape(text) return core.escape(self.name, text) end

function hl.database(name)
  core.database(name)
  return setmetatable({ name = name }, Database)
end
