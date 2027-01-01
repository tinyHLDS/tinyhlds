# Players, texts, menus and languages

`hl.players(filter)` lists the players (`alive`, `team`, `bot`, `name`, a `part`
of a name and more), and `hl.player_info(player)` tells the name, SteamID, address,
ping and state of one. Code that lists players very often can keep one list and
give it as the second argument: `hl.players({ alive = true }, list)` writes it
over and makes no new one.

A menu has as many entries as it needs and splits into pages. Only the page that is shown is built: the `text` of an item may be a
`function(player, item)`, asked when its page comes up. `hl.player_menu` lists players, and a choice never reaches someone who took
the listed player's place. `hl.every` runs named timers, `hl.hud` shows a HUD
text in a named slot, so that two plugins do not overwrite each other, and
`hl.slap`, `hl.slay`, `hl.kick` and `hl.ban` punish and write the log.

<!-- players example -->
~~~lua
hl.command{ name = "heal_menu", right = "slay", places = { "chat", "console" },
  run = function(admin)
    hl.player_menu{ title = hl.t(admin, "pick"), players = { team = "ct" },
      on_select = function(by, target)
        hl.set(target, "health", 100)
        hl.show_activity(by, "healed", hl.player_info(target).name)
      end }:show(admin, 20)
    return true
  end }

hl.every{ name = "clock", delay = 1, run = function()
  local left = hl.time_left()
  if left then
    hl.hud(0, hl.time_length(left), { slot = "clock", x = -1, y = 0.05, hold = 1.1 })
  end
end }

hl.command{ name = "who_is_here", places = { "console", "chat", "server" },
  run = function(player)
    hl.reply(player, hl.t(player, "count", #hl.players{ connecting = true }))
  end }
~~~

The texts are in `lang/<code>.toml` in the plugin's folder, and texts for all
plugins and the server in `addons/th/lang/`. Each player reads the language of
`setinfo lang`, else `language` of `configs/th.toml`, else English. `{1}` is the
first value given to `hl.t` or `hl.say_t`. Player 0 in `hl.say_t` is everybody, and
each reads their own language.

<!-- players phrases -->
```toml
pick = "Heal whom?"
count = "Players here: {1}"
healed = "healed {1}"
```

`show_activity` in `th.toml` says how `hl.show_activity` names the admin:
`"name"` (the default), `"anonymous"` or `"off"`. The setting `th_show_activity`, when a
plugin has made it, says the same and wins.

`hl.cvar_secrecy(name)` says whether a setting is `"secret"` (a password, a key, or one that
names a file, folder or download place), `"rights"` or neither.

<!-- addon-example: secrecy | expect: secret secret rights nil -->
```lua
hl.on_map_start(function()
  hl.log(("%s %s %s %s"):format(hl.cvar_secrecy("motdfile"), hl.cvar_secrecy("sv_password"),
    hl.cvar_secrecy("th_mode"), tostring(hl.cvar_secrecy("mp_timelimit"))))
end)
```

`hl.log_admin(admin, what, ...)` writes what an admin did to the server log. Control
characters and quotes are taken from the values first, so a player's name cannot end the
line or write a second one.

<!-- addon-example: admin_log | expect: noted -->
```lua
hl.on_map_start(function()
  hl.log_admin(0, 'look at "%s"', 'a name "with" quotes')
  hl.log("noted")
end)
```
