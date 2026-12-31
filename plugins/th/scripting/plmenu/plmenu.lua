-- Menus of the players: kick, ban, slap and slay, change team, and listed commands. Each
-- choice runs the command itself as the admin, so rights and immunity are checked again.

hl.plugin{ name = "Player menus", version = "1.0", author = "th" }

local cfg = hl.config{
  ban_times = { default = { "0", "5", "10", "15", "30", "45", "60" }, type = "list",
    help = "The times of the ban menu in minutes; 0: for ever." },
  slap_damage = { default = { "0", "1", "5" }, type = "list", help = "The damages to slap." },
  commands = { default = { "Kick|th_kick {player}", "Slay|th_slay {player}",
    "Slap|th_slap {player} 1", "Ban for 5 minutes|th_ban {player} 5" }, type = "list",
    help = "Entries of th_clcmdmenu: text|command, with {player} for the one chosen." },
}

local function numbers(list)
  local out = {}
  for _, text in ipairs(list) do
    local n = tonumber(text)
    if n and n % 1 == 0 and n >= 0 and n <= 5256000 and #out < 32 then out[#out + 1] = n end
  end
  return out
end

local ban_times, slap_damage = numbers(cfg.ban_times), numbers(cfg.slap_damage)

local function server_list(name, help, set)
  hl.command{ name = name, places = { "server" }, args_min = 1, usage = "<number> [number ...]",
    help = help, run = function(_, args)
      set(numbers(args))
      return true
    end }
end
server_list("th_plmenu_bantimes", "The times of the ban menu.", function(l) ban_times = l end)
server_list("th_plmenu_slapdmg", "The damages of the slap menu.", function(l) slap_damage = l end)

-- Opens the list of players; `chosen(by, "#userid", name)` gets the one picked.
local function pick(admin, title, chosen)
  hl.player_menu{ title = hl.t(admin, title), players = {}, on_select = function(by, target)
    local info = hl.player_info(target)
    if info then chosen(by, "#" .. info.userid, info.name) end
  end }:show(admin, 30)
end

local function menu_command(name, right, help, run)
  hl.command{ name = name, right = right, places = { "chat", "console" }, help = help,
    run = function(admin)
      run(admin)
      return true
    end }
end

local function choose(by, title, items)
  hl.menu{ title = title, items = items }:show(by, 30)
end

local function entry(text, right, ...)
  local words = { ... }
  return { text = text, right = right, on_select = function(by)
    hl.fake_command(by, unpack(words))
  end }
end

menu_command("th_kickmenu", "kick", "Kick from a menu.", function(admin)
  pick(admin, "kick", function(by, who) hl.fake_command(by, "th_kick", who) end)
end)

menu_command("th_banmenu", "ban", "Ban from a menu.", function(admin)
  pick(admin, "ban", function(by, who, name)
    local items = {}
    for _, minutes in ipairs(ban_times) do
      local text = minutes == 0 and hl.t(by, "forever") or hl.t(by, "minutes", minutes)
      items[#items + 1] = entry(text, "ban", "th_ban", who, minutes)
    end
    choose(by, hl.t(by, "ban_who", name), items)
  end)
end)

menu_command("th_slapmenu", "slay", "Slap or slay from a menu.", function(admin)
  pick(admin, "slap", function(by, who, name)
    local items = {}
    for _, damage in ipairs(slap_damage) do
      items[#items + 1] = entry(hl.t(by, "slap_by", damage), "slay", "th_slap", who, damage)
    end
    items[#items + 1] = entry(hl.t(by, "slay"), "slay", "th_slay", who)
    choose(by, hl.t(by, "slap_who", name), items)
  end)
end)

local TEAMS = { "t", "ct", "spectator" }

menu_command("th_teammenu", "team", "Change teams from a menu.", function(admin)
  pick(admin, "team", function(by, who, name)
    local items = {}
    for _, team in ipairs(TEAMS) do
      items[#items + 1] = { text = hl.t(by, "team_" .. team), right = "team",
        on_select = function(chooser)
          -- Immunity, and who the number is now.
          local found, why = hl.find_target(chooser, who)
          if not found then return hl.reply(chooser, why) end
          local target = found[1]
          local info = hl.player_info(target)
          if info.team == team then return end
          if info.alive then hl.slay(target, chooser) end
          hl.set_team(target, team)
          hl.log_admin(chooser, 'transfer "%s" to "%s"', info.name, team)
          hl.show_activity(chooser, "moved", info.name, team)
        end }
    end
    choose(by, hl.t(by, "team_who", name), items)
  end)
end)

menu_command("th_clcmdmenu", "menu", "Commands on a player.", function(admin)
  pick(admin, "commands", function(by, who, name)
    local items = {}
    for _, line in ipairs(cfg.commands) do
      local text, command = line:match("^([^|]+)|(.+)$")
      if text and #items < 48 then
        local words = {}
        for word in command:gmatch("%S+") do
          words[#words + 1] = word == "{player}" and who or word
        end
        if words[1] then items[#items + 1] = entry(text, "menu", unpack(words)) end
      end
    end
    choose(by, name, items)
  end)
end)
