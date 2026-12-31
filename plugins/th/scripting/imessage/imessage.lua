-- Shows information texts in turns, such as a welcome.

hl.plugin{ name = "Info messages", version = "1.0", author = "th" }

local cfg = hl.config{
  frequency = { default = 180, min = 0, help = "Seconds between two texts; 0: none." },
  messages = { default = { "0 255 0|Welcome to %hostname%" }, type = "list",
    help = "Entries \"red green blue|text\". %hostname%, %map% and %players% are filled in." },
}

local every = hl.cvar{ name = "th_freq_imessage", default = cfg.frequency, min = 0,
  help = "Seconds between two information texts; 0: none." }

local MAX_MESSAGES, MAX_TEXT = 16, 160
local messages, turn, waited = {}, 0, 0

local function add(text, r, g, b)
  if #messages >= MAX_MESSAGES or text == "" then return false end
  local function byte(v) return math.max(0, math.min(255, tonumber(v) or 0)) end
  messages[#messages + 1] = { text = hl.utf8_cut(text, MAX_TEXT),
    color = { byte(r), byte(g), byte(b) } }
  return true
end

for _, line in ipairs(cfg.messages) do
  local r, g, b, text = line:match("^(%d+) (%d+) (%d+)|(.+)$")
  if not text or not add(text, r, g, b) then hl.log("a bad message entry: " .. line) end
end

hl.command{ name = "th_imessage", places = { "server" }, args_min = 2,
  usage = "<text> <rrrgggbbb>", help = "Add an information text.",
  run = function(_, args)
    local r, g, b = args[2]:match("^(%d%d%d)(%d%d%d)(%d%d%d)$")
    if not r or not add(args[1], r, g, b) then
      hl.reply(0, "usage: th_imessage <text> <rrrgggbbb>")
    end
    return true
  end }

local function filled(text)
  local values = { hostname = hl.get_cvar("hostname") or "", map = hl.map_name(),
    players = tostring(#hl.players{ connecting = true }) }
  return (text:gsub("%%(%a+)%%", values))
end

local function tick()
  local frequency = every:number()
  if frequency <= 0 or #messages == 0 then return end
  waited = waited + 1
  if waited < frequency then return end
  waited = 0
  turn = turn % #messages + 1
  local message = messages[turn]
  local text = filled(message.text)
  for _, player in ipairs(hl.players{ bot = false }) do
    hl.hud(player, text, { slot = "imessage", x = -1, y = 0.2, hold = 8,
      color = message.color })
    hl.chat(player, text)
  end
end

local started = false
hl.on_map_start(function()
  waited = 0
  if not started then
    started = true
    hl.timer(1, tick, true)
  end
end)
