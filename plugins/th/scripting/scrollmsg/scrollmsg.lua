-- A text that runs across the screen now and then.

hl.plugin{ name = "Scrolling message", version = "1.0", author = "th" }

local cfg = hl.config{
  message = { default = "Welcome to %hostname%", help = "The text; %hostname% is filled in." },
  frequency = { default = 600, min = 0, help = "Seconds between two runs; 0: none." },
}

local MAX_TEXT, WIDTH, STEP = 200, 40, 0.2
local message, frequency = cfg.message, cfg.frequency
local waited, running = 0, nil

hl.command{ name = "th_scrollmsg", places = { "server" }, args_min = 1,
  usage = "<text> [seconds]", help = "Set the scrolling text and how often it runs.",
  run = function(_, args)
    message = args[1]
    frequency = math.max(0, tonumber(args[2]) or frequency)
    waited = 0
    return true
  end }

local function stop()
  if running then
    hl.cancel_timer(running)
    running = nil
  end
end

local function run()
  stop()
  local text = hl.utf8_cut((message:gsub("%%hostname%%", function()
    return hl.get_cvar("hostname") or ""
  end)), MAX_TEXT)
  if text == "" or #hl.players{ bot = false } == 0 then return end
  local pad = string.rep(" ", WIDTH)
  local strip = pad .. text .. pad
  local at, last = 1, hl.utf8_len(strip) - WIDTH + 1
  running = hl.timer(STEP, function()
    local part = hl.utf8_sub(strip, at, at + WIDTH - 1)
    for _, player in ipairs(hl.players{ bot = false }) do
      hl.hud(player, part, { slot = "scroll", x = -1, y = 0.9, hold = STEP + 0.1,
        fadein = 0, fadeout = 0 })
    end
    at = at + 1
    if at > last then stop() end
  end, true)
end

local function tick()
  if frequency <= 0 or message == "" or running then return end
  waited = waited + 1
  if waited >= frequency then
    waited = 0
    run()
  end
end

local started = false
hl.on_map_start(function()
  stop()
  waited = 0
  if not started then
    started = true
    hl.timer(1, tick, true)
  end
end)
