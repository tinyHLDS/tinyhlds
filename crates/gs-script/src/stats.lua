-- `hl.stats`: counts of shots, hits, damage, kills and objectives, and saved ranks.
-- `core` is what Rust gives only to this file.
local hl, core = ...

local type, pairs, ipairs, error, unpack = type, pairs, ipairs, error, unpack

local function need(ok, what)
  if not ok then error("hl.stats: " .. what, 3) end
end

local OPTIONS = { key = true, bots = true, max_entries = true, keep_days = true, formula = true }
local EVENTS = {
  damage = true, death = true, grenade = true, planting = true, planted = true,
  exploded = true, defusing = true, defused = true,
}
-- The arguments that are true or false.
local FLAGS = { damage = 6, death = 5 }
local MAX_LISTENERS = 64

local listeners, count, started = {}, 0, false

local function tell(name, ...)
  local list = listeners[name]
  if not list then return end
  local args, flag = { ... }, FLAGS[name]
  if flag then args[flag] = args[flag] ~= 0 end
  for i = 1, #list do list[i](unpack(args)) end
end

local function handler(name, ...) tell(name, ...) end

local function drain()
  local function step(name, ...)
    if not name then return false end
    tell(name, ...)
    return true
  end
  while step(core("next")) do end
end

local function planting_message(msg)
  -- The bar of three seconds is the bomb being armed.
  local player = msg.player
  if msg:get(1) == 3 and player and player > 0 and hl.get(player, "deadflag") == 0 then
    tell("planting", player)
  end
end

local S = {}

function S.get(player, scope, weapon)
  if scope == "rank" then
    local r = core("rank", player)
    return r and r.stats
  end
  return core("get", player, scope or "round", weapon)
end

local function pair(which, player, other)
  local counts, weapon = core("pair", which, player, other or 0)
  if counts then counts.weapon = weapon end
  return counts
end

function S.victim(player, victim) return pair("victims", player, victim) end
function S.attacker(player, attacker) return pair("attackers", player, attacker) end
function S.reset(player) core("reset", player) end
function S.rank(player) return core("rank", player) end
function S.top(n, from) return core("top", n or 15, from or 1) end
function S.ranked() return core("count") end
function S.clear_ranks() core("clear") end

function S.on(name, fn)
  need(EVENTS[name], "there is no event " .. tostring(name))
  need(type(fn) == "function", "on: a function")
  need(count < MAX_LISTENERS, "too many listeners")
  local list = listeners[name]
  if not list then
    list = {}
    listeners[name] = list
    if name == "planting" then hl.on_message("BarTime", planting_message) end
  end
  list[#list + 1], count = fn, count + 1
end

function S.custom_weapon(name, opts)
  opts = opts or {}
  need(type(name) == "string" and type(opts) == "table", "custom_weapon: a name and options")
  return core("add_weapon", name, opts.melee, opts.log_name or name)
end

function S.weapon_shot(weapon, player) core("shot", weapon, player) end

function S.weapon_damage(weapon, attacker, victim, damage, part)
  core("damage", weapon, attacker, victim, damage, part)
  drain()
end

-- The game's weapons as `hl.weapon_info` has them; 0 to 30, and a script's from 33.
function S.weapon(id)
  need(type(id) == "number", "weapon: a number")
  local name, log_name, melee = core("weapon", id)
  if name then return { id = id, name = name, log_name = log_name, melee = melee } end
  if id >= 33 then return nil end
  local info = hl.weapon_info(id)
  if not info then return nil end
  local short = info.name:gsub("^weapon_", "")
  -- The HE grenade's kills are "grenade" in the log.
  if short == "hegrenade" then short = "grenade" end
  return { id = id, name = info.name, log_name = short, melee = short == "knife" }
end

local OBJECTIVES = {
  bomb = { "func_bomb_target", "info_bomb_target" },
  hostage = { "hostage_entity", "func_hostage_rescue", "info_hostage_rescue" },
  vip = { "info_vip_start", "func_vip_safetyzone" },
  escape = { "func_escapezone" },
}

-- What the map is about.
function S.map_objectives()
  local found = {}
  for what, classes in pairs(OBJECTIVES) do
    for _, class in ipairs(classes) do
      if hl.find_entity(0, "classname", class) ~= 0 then found[what] = true end
    end
  end
  return found
end

function hl.stats(opts)
  opts = opts or {}
  need(type(opts) == "table", "the options are a table")
  for k in pairs(opts) do need(OPTIONS[k], "unknown option " .. tostring(k)) end
  need(opts.formula == nil or type(opts.formula) == "function", "formula is a function")
  core("use", opts.key, opts.bots, opts.max_entries, opts.keep_days, opts.formula)
  if not started then
    core("handler", handler)
    started = true
  end
  return S
end
