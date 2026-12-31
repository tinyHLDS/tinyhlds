-- Votes an admin starts: a question, a map, a kick or a ban.

hl.plugin{ name = "Admin votes", version = "1.0", author = "th" }

local cfg = hl.config{
  vote_ratio = { default = 0.02, min = 0, max = 1,
    help = "Share of the cast votes an answer of th_vote needs." },
  votekick_ratio = { default = 0.40, min = 0, max = 1, help = "Share of yes to kick." },
  voteban_ratio = { default = 0.40, min = 0, max = 1, help = "Share of yes to ban." },
  votemap_ratio = { default = 0.40, min = 0, max = 1, help = "Share a map needs." },
  vote_time = { default = 10, min = 1, max = 60, help = "Seconds a vote is open." },
  vote_answers = { default = true, help = "Say who voted for what." },
  vote_delay = { default = 60, min = 0, help = "Seconds between two votes." },
}

local function setting(name, value, low, high, help)
  return hl.cvar{ name = "th_" .. name, default = value, min = low, max = high, help = help }
end
local vote_ratio = setting("vote_ratio", cfg.vote_ratio, 0, 1, "Share th_vote needs.")
local kick_ratio = setting("votekick_ratio", cfg.votekick_ratio, 0, 1, "Share of yes to kick.")
local ban_ratio = setting("voteban_ratio", cfg.voteban_ratio, 0, 1, "Share of yes to ban.")
local map_ratio = setting("votemap_ratio", cfg.votemap_ratio, 0, 1, "Share a map needs.")
local vote_time = setting("vote_time", cfg.vote_time, 1, 60, "Seconds a vote is open.")
local vote_answers = setting("vote_answers", cfg.vote_answers and 1 or 0, 0, 1,
  "Say who voted for what.")
local vote_delay = setting("vote_delay", cfg.vote_delay, 0, nil, "Seconds between two votes.")
-- The time of day, in seconds, from which the next vote may start.
local next_vote = hl.cvar{ name = "th_last_voting", default = "0",
  help = "When the next vote may start; set by the server." }

local BAN_MINUTES, CONFIRM_SECONDS, MAX_TEXT = 30, 10, 64

local changing = hl.event("map:changing") -- in how many seconds the map changes
local running -- the vote that is open or waits for the caller's yes

local function reply(player, key, ...) hl.reply(player, hl.t(player, key, ...)) end
local function clean(text) return (text:gsub("%c", " "):sub(1, MAX_TEXT)) end

local function people()
  local list = {}
  for _, player in ipairs(hl.players{}) do
    local info = hl.player_info(player)
    if not info.bot and not info.hltv then list[#list + 1] = { ent = player, info = info } end
  end
  return list
end

-- The entity of the connection `userid`, while it is there. A slot taken by somebody else
-- has another number.
local function find(userid)
  for _, player in ipairs(hl.players{ connecting = true }) do
    if hl.player_info(player).userid == userid then return player end
  end
end

local function close(vote)
  for _, seat in ipairs(vote.seats or {}) do
    local player = find(seat.userid)
    if player then seat.menu:close(player) end
  end
  vote.seats = nil
end

local function may_start(admin)
  if running then return reply(admin, "running") end
  local wait = math.ceil((tonumber(next_vote:get()) or 0) - hl.clock())
  -- A time set further ahead than any vote could have set it is not believed.
  if wait > 0 and wait <= vote_delay:number() + 61 then return reply(admin, "wait", wait) end
  return true
end

local function tally(vote)
  if running ~= vote then return end
  close(vote)
  local counts, cast = {}, 0
  for i = 1, #vote.options do counts[i] = 0 end
  -- Only those who are still here count.
  for userid, choice in pairs(vote.choices) do
    if find(userid) then
      counts[choice] = counts[choice] + 1
      cast = cast + 1
    end
  end
  local best = 1
  if not vote.yes_no then
    for i = 2, #counts do
      if counts[i] > counts[best] then best = i end
    end
  end
  local need = math.max(1, math.ceil(vote.ratio * cast - 1e-9))
  if counts[best] < need then
    running = nil
    hl.say_t(0, "failed", counts[best], need)
    hl.log_admin(0, 'vote failed: "%s" (%d of %d)', vote.title, counts[best], need)
    return
  end
  hl.say_t(0, "passed", vote.options[best], counts[best], cast)
  hl.log_admin(0, 'vote passed: "%s" answer "%s" (%d of %d)', vote.title, vote.options[best],
    counts[best], cast)
  if not vote.done then
    running = nil
    return
  end
  local function act()
    if running ~= vote then return end
    running = nil
    local by = vote.by ~= 0 and find(vote.by) or 0
    vote.done(by, best)
  end
  local admin = vote.by ~= 0 and find(vote.by)
  if not admin then return hl.timer(2, act) end
  if not hl.has_right(admin, "vote") then
    running = nil
    return
  end
  local answered = false
  hl.menu{ title = hl.t(admin, "confirm", vote.title), items = {
    { text = hl.t(admin, "yes"), right = "vote", on_select = function()
      answered = true
      hl.timer(0, act)
    end },
    { text = hl.t(admin, "no"), on_select = function()
      answered = true
      if running == vote then
        running = nil
        hl.say_t(0, "refused")
      end
    end },
  } }:show(admin, CONFIRM_SECONDS)
  hl.timer(CONFIRM_SECONDS + 1, function()
    if not answered and running == vote then
      running = nil
      hl.say_t(0, "refused")
    end
  end)
end

-- Opens a vote. `done(by, choice)` runs when it passes and the caller agrees.
local function start(admin, title, options, ratio, yes_no, done)
  local info = admin ~= 0 and hl.player_info(admin)
  local vote = { by = info and info.userid or 0, title = title, options = options,
    ratio = ratio, yes_no = yes_no, done = done, choices = {}, seats = {} }
  running = vote
  local seconds = vote_time:number()
  next_vote:set(string.format("%.0f", hl.clock() + seconds + vote_delay:number()))
  for _, voter in ipairs(people()) do
    local userid, name = voter.info.userid, voter.info.name
    local items = {}
    for i, option in ipairs(options) do items[i] = { text = option } end
    local menu = hl.menu{ title = title, items = items, on_select = function(player, _, index)
      local now = hl.player_info(player)
      if running ~= vote or not now or now.userid ~= userid or vote.choices[userid] then
        return
      end
      vote.choices[userid] = index
      if vote_answers:number() ~= 0 then hl.say_t(0, "voted", name, options[index]) end
    end }
    vote.seats[#vote.seats + 1] = { userid = userid, menu = menu }
    menu:show(voter.ent, seconds)
  end
  hl.log_admin(admin, 'vote "%s"', title)
  hl.show_activity(admin, "started", title)
  hl.timer(seconds, function() tally(vote) end)
end

local function command(name, args_min, usage, help, run)
  hl.command{ name = name, right = "vote", args_min = args_min, usage = usage, help = help,
    run = function(admin, args)
      run(admin, args)
      return true
    end }
end

local function yes_no(admin) return { hl.t(admin, "yes"), hl.t(admin, "no") } end

command("th_vote", 3, "<question> <answer> <answer> [answer] [answer]", "Ask everybody.",
  function(admin, args)
    if not may_start(admin) then return end
    local options = {}
    for i = 2, math.min(#args, 5) do options[#options + 1] = clean(args[i]) end
    start(admin, clean(args[1]), options, vote_ratio:number(), false)
  end)

command("th_votemap", 1, "<map> [map] [map] [map]", "Vote for the next map to play now.",
  function(admin, args)
    if not may_start(admin) then return end
    local maps = {}
    for i = 1, math.min(#args, 4) do
      local map = args[i]
      if not map:match("^[%w_%-]+$") or not hl.is_map_valid(map) then
        return reply(admin, "no_map", clean(map))
      end
      maps[#maps + 1] = map
    end
    local options = { unpack(maps) }
    local single = #maps == 1
    if single then options = yes_no(admin) else options[#options + 1] = hl.t(admin, "none") end
    local title = single and hl.t(admin, "ask_map", maps[1]) or hl.t(admin, "ask_maps")
    start(admin, title, options, map_ratio:number(), single, function(by, choice)
      local map = maps[choice]
      if map and hl.is_map_valid(map) then
        hl.log_admin(by, 'changelevel "%s"', map)
        changing:fire(2)
        hl.timer(2, function() hl.change_level(map) end)
      end
    end)
  end)

-- A vote about a player: the target is checked now and again when the vote has passed.
local function about(admin, text, ban)
  if not may_start(admin) then return end
  local found, why = hl.find_target(admin, text)
  if not found then return hl.reply(admin, why) end
  local info = hl.player_info(found[1])
  if ban and info.bot then return reply(admin, "is_bot", info.name) end
  local userid, name, ip = info.userid, info.name, info.ip
  local key = info.steam_id:match("^%a+_%d+:%d+:%d+$") and info.steam_id or ip
  local title = hl.t(admin, ban and "ask_ban" or "ask_kick", name)
  local ratio = (ban and ban_ratio or kick_ratio):number()
  start(admin, title, yes_no(admin), ratio, true, function(by)
    local player = find(userid)
    local protected = player and by ~= player and hl.has_right(player, "immunity")
      and not (by ~= 0 and hl.has_right(by, "ignore_immunity"))
    -- What the console started goes through, as its other commands do.
    if protected and admin ~= 0 then return reply(by, "immune", name) end
    if ban then
      hl.server_command("th_addban", key, BAN_MINUTES, "vote")
      if player then hl.kick(player, "Banned by vote", by) end
    elseif player then
      hl.kick(player, "Kicked by vote", by)
    end
  end)
end

command("th_votekick", 1, "<name|#userid>", "Vote to kick a player.", function(admin, args)
  about(admin, args[1], false)
end)

command("th_voteban", 1, "<name|#userid>", "Vote to ban a player for 30 minutes.",
  function(admin, args) about(admin, args[1], true) end)

command("th_cancelvote", 0, "", "Stop the vote that runs.", function(admin)
  if not running then return reply(admin, "no_vote") end
  close(running)
  running = nil
  next_vote:set(string.format("%.0f", hl.clock() + vote_delay:number()))
  hl.log_admin(admin, "cancel vote")
  hl.show_activity(admin, "cancelled")
end)

hl.on_map_start(function() running = nil end)
