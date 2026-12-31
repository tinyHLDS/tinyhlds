-- The time left and the time of day: asked in the chat, and called out on the screen or by
-- the announcer's voice when the map nears its end.

hl.plugin{ name = "Time left", version = "1.0", author = "th" }

local cfg = hl.config{
  time_voice = { default = true, help = "Speak the answers of thetime and timeleft." },
  display = { default = { "ab 600", "ab 300", "ab 60", "bcde 10" }, type = "list",
    help = "When to call the time out: \"flags seconds\". a: on screen, b: voice, c: no "
      .. "\"remaining\", d: no unit words, e: every second from then on." },
}

local voice = hl.cvar{ name = "th_time_voice", default = cfg.time_voice and 1 or 0, min = 0,
  max = 1, help = "Speak the answers of thetime and timeleft." }
local shown = hl.cvar{ name = "th_timeleft", default = "00:00",
  help = "The time left of the map; set by the server." }

local MAX_ENTRIES = 32
local entries = {}

local function add(flags, seconds)
  seconds = tonumber(seconds)
  if not seconds or seconds < 0 or seconds > 360000 or not flags:match("^[abcde]+$") then
    return false
  end
  if #entries >= MAX_ENTRIES then return false end
  entries[#entries + 1] = { flags = flags, at = math.floor(seconds) }
  return true
end

for _, line in ipairs(cfg.display) do
  local flags, seconds = line:match("^(%a+)%s+(%d+)$")
  if not flags or not add(flags, seconds) then hl.log("a bad display entry: " .. line) end
end

hl.command{ name = "th_time_display", places = { "server" }, args_min = 1,
  usage = "<flags> <seconds> | clear", help = "When the time left is called out.",
  run = function(_, args)
    if args[1] == "clear" then
      entries = {}
    elseif not add(args[1], args[2]) then
      hl.reply(0, "usage: th_time_display <a-e> <seconds> | clear")
    end
    return true
  end }

local ONES = { "one", "two", "three", "four", "five", "six", "seven", "eight", "nine", "ten",
  "eleven", "twelve", "thirteen", "fourteen", "fifteen", "sixteen", "seventeen", "eighteen",
  "nineteen" }
local TENS = { [2] = "twenty", [3] = "thirty", [4] = "fourty", [5] = "fifty" }

local function number_words(n, out)
  if n >= 100 then
    number_words(math.floor(n / 100), out)
    out[#out + 1] = "hundred"
    n = n % 100
  end
  if n >= 60 then
    out[#out + 1] = ONES[math.floor(n / 10)]
    out[#out + 1] = ONES[n % 10] or "zero"
  elseif n >= 20 then
    out[#out + 1] = TENS[math.floor(n / 10)]
    out[#out + 1] = ONES[n % 10]
  elseif n > 0 then
    out[#out + 1] = ONES[n]
  end
end

local function time_words(seconds, units)
  local out = {}
  for _, part in ipairs({ { 3600, "hour" }, { 60, "minute" }, { 1, "second" } }) do
    local n = math.floor(seconds / part[1])
    seconds = seconds - n * part[1]
    if n > 0 then
      number_words(n % 1000, out)
      -- The announcer has the plural of hours, minutes and seconds.
      if units then out[#out + 1] = n == 1 and part[2] or part[2] .. "s" end
    end
  end
  return out
end

local function speak(player, words)
  if #words > 0 then hl.client_command(player, "spk", "vox/" .. table.concat(words, " ")) end
end

local function humans(fn)
  for _, player in ipairs(hl.players{ bot = false }) do fn(player) end
end

local function announce(entry, seconds)
  local has = function(f) return entry.flags:find(f, 1, true) ~= nil end
  humans(function(player)
    if has("a") then
      hl.hud(player, hl.t(player, "left", hl.time_length(seconds, player)),
        { slot = "timeleft", x = -1, y = 0.85, hold = has("e") and 1.1 or 6 })
    end
    if has("b") then
      local words = time_words(seconds, not has("d"))
      if not has("c") then words[#words + 1] = "remaining" end
      speak(player, words)
    end
  end)
end

local last

local function tick()
  local left = hl.time_left()
  if not left or hl.rules_get("game_over") ~= 0 then
    last = nil
    if shown:get() ~= "00:00" then shown:set("00:00") end
    return
  end
  local seconds = math.floor(left + 0.5)
  shown:set(string.format("%02d:%02d", math.floor(seconds / 60), seconds % 60))
  if last and seconds < last and seconds > 0 then
    for _, entry in ipairs(entries) do
      local crossed = last > entry.at and seconds <= entry.at
      local counting = entry.flags:find("e", 1, true) and seconds <= entry.at
      if crossed or counting then
        announce(entry, seconds)
        break
      end
    end
  end
  last = seconds
end

local started = false
hl.on_map_start(function()
  last = nil
  if not started then
    started = true
    hl.timer(1, tick, true)
  end
end)

hl.command{ name = "timeleft", places = { "chat" }, plain = true,
  help = "The time left of the map.", run = function(player)
    local left = hl.time_left()
    if left then
      hl.say_t(0, "left", hl.time_length(left))
    else
      hl.say_t(0, "no_limit")
    end
    local rounds = hl.rules_get("max_rounds")
    if rounds > 0 then
      hl.say_t(0, "rounds", math.max(0, rounds - hl.rules_get("total_rounds_played")))
    end
    if left and voice:number() ~= 0 then
      local words = time_words(math.floor(left), true)
      words[#words + 1] = "remaining"
      speak(player, words)
    end
    return false
  end }

hl.command{ name = "thetime", places = { "chat" }, plain = true, help = "The time of day.",
  run = function(player)
    hl.say_t(0, "time", hl.date("%H:%M, %d.%m.%Y"))
    if voice:number() ~= 0 then
      local words = { "time", "is" }
      number_words(tonumber(hl.date("%H")), words)
      number_words(tonumber(hl.date("%M")), words)
      speak(player, words)
    end
    return false
  end }
