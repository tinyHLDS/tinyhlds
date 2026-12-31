-- Lets the players choose the next map near the end of this one, or keep it for longer.

hl.plugin{ name = "Map chooser", version = "1.0", author = "th" }

local cfg = hl.config{
  maps = { default = {}, type = "list", help = "Maps to choose from; empty: the map cycle." },
  choices = { default = 5, min = 1, max = 7, help = "Maps in the vote." },
  vote_time = { default = 15, min = 5, max = 60, help = "Seconds the vote is open." },
  start_before = { default = 130, min = 30, max = 600,
    help = "Seconds before the end of the time limit at which the vote starts." },
  extendmap_max = { default = 90, min = 0, help = "A map is extended up to so many minutes." },
  extendmap_step = { default = 15, min = 1, help = "Minutes an extension adds." },
}

local extend_max = hl.cvar{ name = "th_extendmap_max", default = cfg.extendmap_max, min = 0,
  help = "A map is extended up to so many minutes." }
local extend_step = hl.cvar{ name = "th_extendmap_step", default = cfg.extendmap_step, min = 1,
  help = "Minutes an extension adds." }
local memory = hl.store("th_mapchooser")

local ROUNDS_STEP = 5
local vote, chosen -- the open vote; whether this map's choice is made
local extended = {} -- cvar -> { own, written }: the limits this map's extensions changed

local function candidates()
  local out, seen = {}, { [hl.map_name():lower()] = true }
  local last = memory:get("last")
  if last then seen[tostring(last):lower()] = true end
  local function add(map)
    if not seen[map:lower()] and hl.is_map_valid(map) then
      seen[map:lower()] = true
      out[#out + 1] = map
    end
  end
  if #cfg.maps > 0 then
    for _, map in ipairs(cfg.maps) do add(map) end
  else
    for _, entry in ipairs(hl.map_cycle()) do add(entry.map) end
  end
  return out
end

-- What an extension would change: a setting and the step, or nil at the limit.
local function extension()
  local limit = hl.cvar_number("mp_timelimit")
  if limit > 0 then
    if limit + extend_step:number() > extend_max:number() then return end
    return "mp_timelimit", extend_step:number()
  end
  for _, name in ipairs({ "mp_maxrounds", "mp_winlimit" }) do
    if hl.cvar_number(name) > 0 then return name, ROUNDS_STEP end
  end
end

local function extend(name, step)
  local before = extended[name] or { own = hl.get_cvar(name) }
  hl.set_cvar(name, hl.cvar_number(name) + step)
  before.written = hl.get_cvar(name)
  extended[name] = before
end

-- An extension lasts for its map. A value set since by somebody else stays.
local function shorten()
  for name, value in pairs(extended) do
    if hl.get_cvar(name) == value.written then hl.set_cvar(name, value.own) end
  end
  extended = {}
end

local function tally(this)
  if vote ~= this then return end
  vote = nil
  local counts, best, cast = {}, {}, 0
  -- One choice of each player who is still here.
  for _, player in ipairs(hl.players{ bot = false }) do
    if this.menus[player] then this.menus[player]:close(player) end
    local choice = this.votes[hl.userid(player)]
    if choice then
      counts[choice] = (counts[choice] or 0) + 1
      cast = cast + 1
    end
  end
  local top = 0
  for i = 1, #this.options do
    local n = counts[i] or 0
    if n > top then
      top, best = n, { i }
    elseif n == top and n > 0 then
      best[#best + 1] = i
    end
  end
  local option
  if cast == 0 then
    option = this.options[math.random(this.maps)]
  else
    option = this.options[best[math.random(#best)]]
  end
  if option.extend then
    local name, step = extension()
    if name then
      extend(name, step)
      hl.say_t(0, "extended")
      chosen = false
    end
  elseif option.map then
    hl.set_cvar("th_nextmap", option.map)
    hl.say_t(0, "chosen", option.map, top)
  else
    hl.say_t(0, "none")
  end
  hl.log_message(string.format('Map vote: "%s" (%d of %d)',
    option.map or (option.extend and "extend" or "none"), top, cast))
end

local function start()
  local maps = candidates()
  chosen = true
  if #maps == 0 or #hl.players{ bot = false } == 0 then return end
  local options = {}
  while #options < cfg.choices and #maps > 0 do
    options[#options + 1] = { map = table.remove(maps, math.random(#maps)) }
  end
  local count = #options
  if extension() then options[#options + 1] = { extend = true } end
  options[#options + 1] = {}
  local this = { options = options, maps = count, votes = {}, menus = {} }
  vote = this
  -- An admin's vote would replace the menu; it has to wait.
  if hl.cvar_exists("th_last_voting") then
    hl.set_cvar("th_last_voting", math.ceil(hl.clock()) + cfg.vote_time + 1)
  end
  for _, player in ipairs(hl.players{ bot = false }) do
    local items = {}
    for i, option in ipairs(options) do
      items[i] = { text = option.map or hl.t(player, option.extend and "extend" or "keep",
          hl.map_name()),
        on_select = function(by)
          if vote == this then this.votes[hl.userid(by)] = i end
        end }
    end
    this.menus[player] = hl.menu{ title = hl.t(player, "title"), items = items }
    this.menus[player]:show(player, cfg.vote_time)
  end
  hl.say_t(0, "started")
  hl.timer(cfg.vote_time + 1, function() tally(this) end)
end

local function near_the_end()
  if hl.cvar_number("mp_timelimit") > 0 then
    local left = hl.time_left()
    if left and left <= cfg.start_before then return true end
  end
  local rounds = hl.rules_get("max_rounds")
  if rounds > 0 and rounds - hl.rules_get("total_rounds_played") <= 2 then return true end
  local wins = hl.rules_get("max_rounds_won")
  return wins > 0 and wins - math.max(hl.rules_get("ct_wins"), hl.rules_get("t_wins")) <= 1
end

local function check()
  if chosen or vote or hl.rules_get("game_over") ~= 0 then return end
  if near_the_end() then start() end
end

local started = false
hl.on_map_start(function()
  vote, chosen = nil, false
  if not started then
    started = true
    hl.timer(5, check, true)
  end
end)

hl.on_map_end(function()
  memory:set("last", hl.map_name())
  shorten()
end)

hl.on_plugin_end(shorten)
