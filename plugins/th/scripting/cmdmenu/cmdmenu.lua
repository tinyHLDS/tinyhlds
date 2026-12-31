-- A menu of server settings, listed in this plugin's settings.

hl.plugin{ name = "Command menus", version = "1.0", author = "th" }

local cfg = hl.config{
  settings = { type = "list", default = { "Friendly fire on|th_cvar mp_friendlyfire 1",
    "Friendly fire off|th_cvar mp_friendlyfire 0", "Time limit 20|th_cvar mp_timelimit 20",
    "Time limit 30|th_cvar mp_timelimit 30", "Pause or continue|th_pause" },
    help = "Entries of th_cvarmenu: text|command." },
}

hl.command{ name = "th_cvarmenu", right = "cvar", places = { "chat", "console" },
  help = "Server settings from a menu.", run = function(admin)
    local items = {}
    for _, line in ipairs(cfg.settings) do
      local text, command = line:match("^([^|]+)|(.+)$")
      if text and #items < 48 then
        local words = {}
        for word in command:gmatch("%S+") do words[#words + 1] = word end
        if words[1] then
          -- The command checks its own right again.
          items[#items + 1] = { text = text, right = "cvar",
            on_select = function(by) hl.fake_command(by, unpack(words)) end }
        end
      end
    end
    hl.menu{ title = hl.t(admin, "title"), items = items }:show(admin, 30)
    return true
  end }
