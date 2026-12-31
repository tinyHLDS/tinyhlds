-- Lists the commands a player may use.

hl.plugin{ name = "Admin help", version = "1.0", author = "th" }

local cfg = hl.config{
  help_amount_per_page = { default = 10, min = 1, max = 50, help = "Commands on a page." },
  help_display_msg = { default = true, help = "Tell players about th_help when they join." },
  help_display_msg_time = { default = 15, min = 0, max = 300,
    help = "Seconds after joining until that is told." },
}
local per_page = hl.cvar{ name = "th_help_amount_per_page", default = cfg.help_amount_per_page,
  min = 1, max = 50, help = "Commands on a page of th_help." }
local display = hl.cvar{ name = "th_help_display_msg", default = cfg.help_display_msg and 1 or 0,
  min = 0, max = 1, help = "Tell players about th_help." }
local display_time = hl.cvar{ name = "th_help_display_msg_time",
  default = cfg.help_display_msg_time, min = 0, max = 300, help = "When that is told." }

local function allowed(player)
  local list = {}
  for _, command in ipairs(hl.commands(player == 0 and "server" or "console")) do
    local right = command.right ~= "" and command.right or nil
    if not right or hl.has_right(player, right) then list[#list + 1] = command end
  end
  table.sort(list, function(a, b) return a.name < b.name end)
  return list
end

local function line(player, i, command)
  hl.reply(player, string.format("%3d: %s %s - %s", i, command.name, command.usage or "",
    command.help or ""))
end

hl.command{ name = "th_help", usage = "[page] [count]", help = "The commands you may use.",
  run = function(player, args)
    local list = allowed(player)
    local size = math.floor(per_page:number())
    -- Only the server console may ask for longer pages.
    local asked = player == 0 and tonumber(args[2])
    if asked and asked >= 1 then size = math.floor(math.min(asked, 500)) end
    local pages = math.max(1, math.ceil(#list / size))
    local page = math.floor(math.max(1, math.min(tonumber(args[1]) or 1, pages)))
    hl.reply(player, hl.t(player, "head", page, pages))
    for i = (page - 1) * size + 1, math.min(page * size, #list) do line(player, i, list[i]) end
    if page < pages then hl.reply(player, hl.t(player, "more", page + 1)) end
    return true
  end }

hl.command{ name = "th_searchcmd", usage = "<text>", args_min = 1,
  help = "Find a command by a part of its name or help.", run = function(player, args)
    local wanted, found = args[1]:lower(), 0
    for _, command in ipairs(allowed(player)) do
      local text = (command.name .. " " .. (command.help or "")):lower()
      if text:find(wanted, 1, true) then
        found = found + 1
        line(player, found, command)
      end
    end
    hl.reply(player, hl.t(player, "found", found))
    return true
  end }

hl.on_post_client_put_in_server(function(player)
  local info = hl.player_info(player)
  if not info or info.bot or info.hltv or display:number() == 0 then return end
  local userid = info.userid
  hl.timer(display_time:number(), function()
    local now = hl.player_info(player)
    if now and now.userid == userid then hl.chat(player, hl.t(player, "hint")) end
  end)
end)
