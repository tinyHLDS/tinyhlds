-- Softens a map change: the screen goes to black before the server leaves the map, and
-- comes back when a player enters the next one and when they first spawn there.

hl.plugin{ name = "Map fade", version = "1.0", author = "th" }

local cfg = hl.config{
  fade_out = { default = 1.0, min = 0, max = 5,
    help = "Seconds the screen takes to go black before the map changes; 0: no fade." },
  fade_in = { default = 1.0, min = 0, max = 5,
    help = "Seconds the picture takes to come back on the new map; 0: no fade." },
}

local OUT, IN = 1, 0 -- the flags of a fade: to black, from black
-- Black lasts so long after the fade. Should the map stay, the picture comes back by itself.
local HOLD = 2
-- Black a moment before it fades in, over the first pictures of the map.
local COVER = 0.2

local function fade(player, seconds, hold, kind)
  local function units(s) return math.floor(s * 4096) end
  hl.send_message(player, "ScreenFade", { units(seconds), units(hold), kind, 0, 0, 0, 255 })
end

local function fade_out(seconds)
  for _, player in ipairs(hl.players{ bot = false, hltv = false }) do
    fade(player, seconds, HOLD, OUT)
  end
end

-- The game leaves the map when the score screen ends. mp_chattime can still move that.
local watching = false
hl.on_post_go_to_intermission(function()
  if cfg.fade_out == 0 or watching then return end
  watching = true
  hl.every{ delay = 0.1, until_map_end = true, run = function(timer)
    local left = hl.rules_get("intermission_end") - hl.time()
    if left > cfg.fade_out then return end
    fade_out(math.max(left, 0.1))
    hl.stop_timer(timer)
  end }
end)

-- A plugin says that it changes the map in so many seconds.
hl.on_event("map:changing", function(seconds)
  if cfg.fade_out == 0 or type(seconds) ~= "number" then return end
  local time = math.min(cfg.fade_out, seconds)
  hl.timer(math.max(seconds - time, 0), function() fade_out(math.max(time, 0.1)) end)
end)

local fresh = {} -- the players who have not spawned on this map yet

hl.on_map_start(function() watching, fresh = false, {} end)

local function fade_in(player)
  if cfg.fade_in > 0 then fade(player, cfg.fade_in, COVER, IN) end
end

hl.on_post_client_put_in_server(function(player)
  local info = hl.player_info(player)
  fresh[player] = info and not info.bot and not info.hltv or nil
  -- What a player is sent while they enter is thrown away: the next frame is the first one.
  hl.timer(0, function()
    if fresh[player] and hl.player_info(player) then fade_in(player) end
  end)
end)

hl.on_post_player_spawn(function(player)
  if fresh[player] and hl.player_info(player).alive then
    fresh[player] = nil
    fade_in(player)
  end
end)
