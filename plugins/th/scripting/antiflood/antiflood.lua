-- Holds back the chat of a player who writes too fast.

hl.plugin{ name = "Flood protection", version = "1.0", author = "th" }

local cfg = hl.config{
  flood_time = { default = 0.75, min = 0, max = 60,
    help = "Seconds a chat line should stand apart from the one before; 0: off." },
}
local flood_time = hl.cvar{ name = "th_flood_time", default = cfg.flood_time, min = 0, max = 60,
  help = "Seconds between chat lines; 0: off." }

local state = {}
hl.on_map_start(function() state = {} end)

hl.on_client_command(function(player, line)
  local word = line:match("^%s*(%S+)")
  word = word and word:lower()
  if word ~= "say" and word ~= "say_team" then return end
  local wait = flood_time:number()
  local info = wait > 0 and hl.player_info(player)
  if not info then return end
  local s = state[player]
  if not s or s.userid ~= info.userid then
    s = { userid = info.userid, till = 0, strikes = 0 }
    state[player] = s
  end
  local now = hl.time()
  if s.till > now then
    if s.strikes >= 3 then
      s.till = now + wait + 3
      hl.chat(player, hl.t(player, "slow_down"))
      return hl.BLOCK, true
    end
    s.strikes = s.strikes + 1
  elseif s.strikes > 0 then
    s.strikes = s.strikes - 1
  end
  s.till = now + wait
end)
