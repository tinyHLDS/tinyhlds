-- Talk of and to the admins: say @, say_team @, and the message commands.

hl.plugin{ name = "Admin chat", version = "1.0", author = "th" }

local function reply(player, key, ...) hl.reply(player, hl.t(player, key, ...)) end

-- No colour or control byte of a player, and no longer than a message holds.
local function clean(text) return (text:gsub("%c", " ")) end

local COLORS = {
  { "white", "", { 255, 255, 255 } }, { "red", "r", { 255, 0, 0 } },
  { "green", "g", { 0, 255, 0 } }, { "blue", "b", { 0, 0, 255 } },
  { "yellow", "y", { 255, 255, 0 } }, { "magenta", "m", { 255, 0, 255 } },
  { "cyan", "c", { 0, 255, 255 } }, { "orange", "o", { 227, 96, 8 } },
}
local LINES = 4
local line = 0

local function name_of(player)
  local info = player ~= 0 and hl.player_info(player)
  return info and info.name or "CONSOLE"
end

-- A text on everybody's screen, named as th_show_activity says.
local function announce(admin, what, color, x, y, message)
  line = line % LINES + 1
  local mode = hl.get_cvar("th_show_activity")
  local body = clean(message)
  local text = (mode == nil or mode == "" or mode == "name") and name_of(admin) .. " :  " .. body
    or body
  for _, player in ipairs(hl.players()) do
    hl.hud(player, text, { x = x, y = y + line / 35, color = color, hold = 6, fadein = 0.5,
      fadeout = 0.15, slot = "th_chat" .. line })
    hl.reply(player, text)
  end
  if admin == 0 then hl.reply(0, text) end
  hl.log_admin(admin, '%s "%s"', what, body)
end

local function private(from, to, key, message)
  hl.chat(to, hl.t(to, key, name_of(from), message))
end

local function to_admins(from, message)
  local admin = from == 0 or hl.has_right(from, "chat")
  for _, player in ipairs(hl.players()) do
    if player == from or hl.has_right(player, "chat") then
      private(from, player, admin and "from_admin" or "from_player", message)
    end
  end
  if from == 0 then hl.reply(0, message) end
  hl.log_admin(from, 'chat "%s"', message)
end

local function command(name, args_min, usage, help, run)
  hl.command{ name = name, right = "chat", args_min = args_min, usage = usage, help = help,
    run = function(admin, args)
      run(admin, args)
      return true
    end }
end

local function rest(args, from) return clean(table.concat(args, " ", from)) end

command("th_say", 1, "<message>", "A message to all.", function(admin, args)
  local message = rest(args, 1)
  for _, player in ipairs(hl.players()) do
    private(admin, player, "to_all", message)
  end
  if admin == 0 then hl.reply(0, message) end
  hl.log_admin(admin, 'say "%s"', message)
end)

command("th_chat", 1, "<message>", "A message to the admins.", function(admin, args)
  to_admins(admin, rest(args, 1))
end)

command("th_psay", 2, "<name|#userid> <message>", "A private message.", function(admin, args)
  local found, why = hl.find_target(admin, args[1], { ignore_immunity = true })
  if not found then return hl.reply(admin, why) end
  local to, message = found[1], rest(args, 2)
  local to_name = name_of(to)
  private(admin, to, "private", message)
  if admin ~= to then
    if admin == 0 then
      reply(admin, "private_sent", to_name, message)
    else
      hl.chat(admin, hl.t(admin, "private_sent", to_name, message))
    end
  end
  hl.log_admin(admin, 'psay to "%s" "%s"', to_name, message)
end)

local function colored(name, x, y)
  command(name, 2, "<color> <message>", "A message on the screen.", function(admin, args)
    local color, from = COLORS[1][3], 1
    for _, c in ipairs(COLORS) do
      if args[1]:lower() == c[1] then color, from = c[3], 2 end
    end
    announce(admin, name:sub(4), color, x, y, rest(args, from))
  end)
end
colored("th_tsay", 0.05, 0.55)
colored("th_csay", -1, 0.1)

-- say @text is on the screen, with more @ in other places; @r text is red.
local PLACES = { { 0.05, 0.55 }, { -1, 0.2 }, { -1, 0.7 } }
local flood = {}
hl.on_map_start(function() flood = {} end)

local function too_fast(player)
  local wait = hl.cvar_number("th_flood_time") or 0
  local info = hl.player_info(player)
  if wait <= 0 or not info then return false end
  local s = flood[player]
  if not s or s.userid ~= info.userid then
    s = { userid = info.userid, till = 0, strikes = 0 }
    flood[player] = s
  end
  local now = hl.time()
  if s.till > now then
    if s.strikes >= 3 then
      s.till = now + wait + 3
      return true
    end
    s.strikes = s.strikes + 1
  elseif s.strikes > 0 then
    s.strikes = s.strikes - 1
  end
  s.till = now + wait
  return false
end

hl.on_client_command(function(player, said)
  local word, text = said:match("^%s*(%S+)%s*(.-)%s*$")
  word = word and word:lower()
  if word ~= "say" and word ~= "say_team" then return end
  text = text:match('^"(.*)"$') or text:match('^"(.*)$') or text
  local ats = text:match("^@+")
  if not ats or not hl.player_info(player) then return end
  if word == "say_team" then
    local message = clean(text:sub(2)):match("^%s*(.-)%s*$")
    if message ~= "" and not too_fast(player) then to_admins(player, message) end
    return hl.BLOCK, true
  end
  if #ats > #PLACES or not hl.has_right(player, "chat") then return end
  local message = text:sub(#ats + 1)
  local color = COLORS[1][3]
  local letter, after = message:match("^(%a)%s+(.*)$")
  for _, c in ipairs(COLORS) do
    if letter and c[2] == letter:lower() then color, message = c[3], after end
  end
  message = message:match("^%s*(.-)%s*$")
  if message ~= "" then
    announce(player, "tsay", color, PLACES[#ats][1], PLACES[#ats][2], message)
  end
  return hl.BLOCK, true
end)
