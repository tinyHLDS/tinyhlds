-- Goes through the map cycle, says which map comes next, and changes to the map that a
-- vote or an admin has set in th_nextmap.

hl.plugin{ name = "Next map", version = "1.0", author = "th" }

local upcoming = hl.cvar{ name = "th_nextmap", default = "",
  help = "The map that comes next; a vote or an admin may set it." }
local memory = hl.store("th_nextmap")

local cycle, at, auto, leaving = {}, 0, "", false

local function fits(entry, players)
  return (entry.min == 0 or players >= entry.min) and (entry.max == 0 or players <= entry.max)
end

-- The entry after the current one that suits the number of players.
local function pick()
  if #cycle == 0 then return hl.map_name() end
  local players = #hl.players{ bot = false }
  for step = 1, #cycle do
    local entry = cycle[(at + step - 1) % #cycle + 1]
    if fits(entry, players) then return entry.map end
  end
  return cycle[at % #cycle + 1].map
end

local function same(a, b) return a:lower() == b:lower() end

hl.on_map_start(function()
  leaving = false
  cycle = hl.map_cycle()
  local current = hl.map_name()
  local stored = tonumber((memory:get("at"))) or 0
  local found
  if cycle[stored] and same(cycle[stored].map, current) then
    found = stored
  else
    -- The first place after the one we were at, so that a map listed twice keeps the order.
    for step = 1, #cycle do
      local i = (stored + step - 1) % #cycle + 1
      if same(cycle[i].map, current) then
        found = i
        break
      end
    end
  end
  if found then
    at = found
    memory:set("at", found)
  else
    -- A map from outside the cycle: it goes on where it was.
    at = stored
  end
  auto = pick()
  upcoming:set(auto)
end)

hl.on_change_level(function()
  if leaving then return hl.BLOCK end
  local map = upcoming:get()
  -- Nobody has chosen: the bounds of players are looked at now.
  if same(map, auto) then map = pick() end
  if not hl.is_map_valid(map) then return end
  leaving = true
  hl.log_message(string.format('Next map is "%s"', map))
  hl.change_level(map)
  -- Should the change not happen, it is tried again.
  hl.timer(5, function() leaving = false end)
  return hl.BLOCK
end)

local function answer(name, help, run)
  hl.command{ name = name, places = { "chat" }, plain = true, help = help,
    run = function()
      run()
      return false
    end }
end

answer("nextmap", "The map that comes next.", function()
  hl.say_t(0, "next", upcoming:get())
end)
answer("currentmap", "The map that runs.", function()
  hl.say_t(0, "current", hl.map_name())
end)
answer("ff", "Whether friendly fire is on.", function()
  hl.say_t(0, hl.cvar_bool("mp_friendlyfire") and "ff_on" or "ff_off")
end)
