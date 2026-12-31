-- Lets each player choose the language of the server's texts.

hl.plugin{ name = "Languages", version = "1.0", author = "th" }

local cfg = hl.config{
  language_display_msg = { default = true, help = "Tell players about th_langmenu." },
}
local display = hl.cvar{ name = "th_language_display_msg",
  default = cfg.language_display_msg and 1 or 0, min = 0, max = 1,
  help = "Tell players about th_langmenu." }

local MESSAGE_SECONDS = 10

hl.command{ name = "th_langmenu", places = { "chat", "console" }, help = "Choose a language.",
  run = function(player)
    local items = {}
    for _, code in ipairs(hl.languages()) do
      items[#items + 1] = { text = code, on_select = function(by)
        hl.set_user_info(by, "lang", code)
        hl.client_command(by, "setinfo", "lang", code)
        hl.chat(by, hl.t(by, "chosen", code))
      end }
    end
    hl.menu{ title = hl.t(player, "title"), items = items }:show(player, 30)
    return true
  end }

hl.on_post_client_put_in_server(function(player)
  local info = hl.player_info(player)
  if not info or info.bot or info.hltv then return end
  local userid = info.userid
  hl.timer(MESSAGE_SECONDS, function()
    local now = hl.player_info(player)
    if display:number() ~= 0 and now and now.userid == userid and #hl.languages() > 1 then
      hl.chat(player, hl.t(player, "hint"))
    end
  end)
end)
