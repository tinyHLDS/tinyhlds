# Commands, rights and settings

A plugin in `addons/th` makes a command with `hl.command` and a setting with
`hl.cvar`. Who may do what is in `configs/admins.toml`.

<!-- plugin example -->
~~~lua
local hp = hl.cvar{ name = "zm_hp", default = 1800, min = 100, max = 5000,
                    help = "health of a zombie" }

hl.command{ name = "zm_heal", right = "slay", args_min = 1, usage = "<name>",
  places = { "console", "chat", "server" },
  run = function(admin, args)
    local players, why = hl.find_target(admin, args[1], { alive = true })
    if not players then
      hl.reply(admin, why)
      return true
    end
    for _, player in ipairs(players) do hl.set(player, "health", hp:number()) end
    hl.reply(admin, "healed " .. #players)
    return true
  end }
~~~

`places` says where the command works: the player's console, the chat (`/zm_heal`,
`!zm_heal`, and the bare word with `plain = true`) and the server console, where
the player is 0. `run` returns true to hide a chat line. `hl.find_target` takes a
part of a name, `#userid`, a SteamID, and with `multiple = true` also `@all`,
`@t`, `@ct`, `@spec`, `@alive`, `@dead` and `@me`; immune players are left out.

Rights are words: `kick`, `ban`, `slay`, `map`, `cvar`, `cvar_protected`, `rcon`,
`chat`, `vote`, `menu`, `slots`, `immunity`, `config`, and any word of a plugin.
`all` is every right but `ignore_immunity`.

```toml
everyone = ["vote"]                  # rights of all players

[groups.moderator]
can = ["kick", "chat", "immunity"]

[[admin]]
steam_id = "STEAM_0:1:12345"         # or ip = "192.168.0.0/24"
group = "moderator"

[[admin]]
player_name = "Example"              # or tag = "[x]"
password = "sha256:<64 hex digits>"
can = ["map"]
```

A name or a tag needs a password, which the player sets with `setinfo _pw <password>`
(the key is `password_key` in `th.toml`). The password is written as it is, or as
`sha256:` and the SHA-256 of its bytes in hex, which `printf %s 'secret' | sha256sum`
prints.

A `steam_id` entry counts only for a SteamID that has been checked, which takes
[the connection to Steam](../server/steam.md). Without it use `ip`, or `player_name`
with a password. `configs/commands.toml` changes the right of a command
(`zm_heal = "cvar"`), and `th reload configs` applies both files at once.

`th help [page]` lists the commands a player may use, `th who`, `th admins` and
`th cvars <plugin>` show the rest. A cvar holds its `min` and `max` for every
writer, and `hl.query_cvar(player, name, fn)` asks a player's game for a setting.
`hl.server_command`, `hl.client_command` and `hl.fake_command` take each argument on
its own, so that a player's text cannot start a second command.

## The map cycle

`hl.map_cycle()` gives the maps of the file named by `mapcyclefile`, in their order, each
with `map`, `min` and `max`: the number of players it is meant for, 0 for no limit. The
file is read at each map's start.

<!-- example: cycle | expect: the cycle starts with -->
```lua
hl.timer(1, function()
  local cycle = hl.map_cycle()
  if cycle[1] then
    hl.log("the cycle starts with " .. cycle[1].map .. " of " .. #cycle .. " maps")
  end
end)
```
