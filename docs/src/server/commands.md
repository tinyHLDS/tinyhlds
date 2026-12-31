# Admin commands

Type them in the console, or in the chat with `/` or `!` in front. `<player>` is a part of
a name or `#userid` (see `th_who`). Every action of an admin is written to the server log.

| Command | Right | What it does |
|---|---|---|
| `th_kick <player> [reason]` | kick | Put a player out. |
| `th_ban <player> <minutes> [reason]` | ban | Ban; 0 minutes is for ever. Without a checked SteamID it bans the address. |
| `th_banip <player> <minutes> [reason]` | ban | Ban the address. |
| `th_addban <SteamID\|address> <minutes> [reason]` | ban | Ban somebody by id or address. |
| `th_unban <SteamID\|address>` | ban | Take a ban back. Without `ban_forever`: only your own temporary bans. |
| `th_slay <player>` | slay | Kill. |
| `th_slap <player> [damage]` | slay | Slap. |
| `th_nick <player> <name>` | slay | Rename. The game gives a dead player the name at the next spawn. |
| `th_leave <tag> [tag ...]` | kick | Put out everybody whose name has none of the tags; immune players stay. |
| `th_map <map>` | map | Change the map. |
| `th_extendmap <minutes>` | map | Make the map longer. |
| `th_cvar <name> [value]` | cvar | Read or set a setting. Passwords, settings that name a file, folder or download address (such as `motdfile`, `mapcyclefile`, `logsdir`, `sv_downloadurl`) and rights settings need `rcon`; other protected ones `cvar_protected`. Protected values, passwords and file settings are never shown. |
| `th_cvar add <name>` | rcon | Mark a setting as protected. |
| `th_xvar_int <name> [value]`, `th_xvar_float` | cvar | Read or set a number plugins share. |
| `th_rcon <command>` | rcon | Run a server command. |
| `th_cfg <file.cfg>` | config | Run a config file. |
| `th_pause` | cvar | Pause or continue the game. |
| `th_who` | admin | Who is on, with rights. |
| `th_last` | ban | Who left lately, with SteamID and address. |
| `th_plugins` | admin | The plugins. |
| `th_say <text>`, `th_chat <text>` | chat | To all; to the admins. |
| `th_psay <player> <text>` | chat | A private message. |
| `th_tsay <color> <text>`, `th_csay <color> <text>` | chat | A text on the screen, left or centre. |
| `th_vote "<question>" <answer> <answer> [...]` | vote | Ask everybody, up to four answers. |
| `th_votemap <map> [map ...]` | vote | Vote on changing to one of up to four maps. |
| `th_votekick <player>`, `th_voteban <player>` | vote | Vote to kick, or ban for 30 minutes. |
| `th_cancelvote` | vote | Stop the vote. |
| `th_addadmin <name\|#userid\|SteamID\|address> <right,right> [password] [steam_id\|ip\|player_name\|tag]` | rcon | Add an admin and keep it. |
| `th_removeadmin <SteamID\|address\|name\|tag>` | rcon | Remove one that `th_addadmin` added. |
| `th_reloadadmins` | config | Read the admins again. |
| `th_sqladmins` | rcon | Read the admins of the database. |
| `th_menu` | menu | The admin menu. |
| `th_clientmenu` | | The menu for everybody. |
| `th_kickmenu`, `th_banmenu`, `th_slapmenu`, `th_teammenu` | kick, ban, slay, team | The same from a list of players. |
| `th_clcmdmenu` | menu | Listed commands on a player. |
| `th_cvarmenu` | cvar | Listed server settings. |
| `th_plugincvarmenu`, `th_changecvar <value>` | cvar | The plugins' settings; the value is typed in the message line. |
| `th_plugincmdmenu`, `th_executecmd <arguments>` | menu | The plugins' commands. |
| `th_pausecfg <list\|pause\|enable\|stop\|save\|clear\|add> [plugin]` | config | `stop` pauses now and at every start, `save` remembers what is paused, `clear` forgets, `add` makes a plugin never pausable. |
| `th_pausecfgmenu`, `th_off`, `th_on` | config | Pause from a menu; pause all; enable all. |
| `th_help [page]`, `th_searchcmd <text>` | | The commands you may use. |
| `th_langmenu` | | Choose your language. |
| `th_mapmenu`, `th_votemapmenu` | map, vote | Change the map, or start a vote on maps, from a menu. |
| `th_teleportmenu` | slay | Save a place and send players there. |
| `th_restrict <on\|off> <name\|group\|all>`, `th_restrict <list\|status\|save\|load>` | config | Restrict weapons, equipment and ammo: they cannot be bought, bought again, bought for a bot, picked up or given at a spawn. `list` shows the names and groups. |
| `th_restmenu` | config | The same from a menu. |
| `th_statscfg <on\|off> <name>`, `th_statscfg <list\|save\|load>` | config | Switch round announcements on and off. A saved choice is loaded at each map. |
| `th_statscfgmenu` | config | The same from a menu. |

In the chat, `say @text` shows text to all (`@@`, `@@@` in other places, `@r` and other
colour letters colour it) and needs `chat`; `say_team @text` reaches the admins and is for
everybody.

For the server console only:

- `th_addmenuitem <text> <command> [right] [plugin]`, `th_addclientmenuitem`: more menu entries.
- `th_plmenu_bantimes <minutes ...>`, `th_plmenu_slapdmg <damage ...>`: the menu's values.
- `th_time_display <flags> <seconds>`: call out the time left at that moment. Flags: `a` a
  text, `b` a voice, `c` without "remaining", `d` without the units, `e` every second from
  there down. `th_time_display clear` forgets all of them.
- `th_imessage "<text>" <rrrgggbbb>`: one more information text in that colour.
- `th_scrollmsg "<text>" [seconds]`: the running text and how often it runs.

For every player, in the chat:

| Words | What happens |
|---|---|
| `timeleft`, `thetime` | The time left, the time of day. |
| `nextmap`, `currentmap`, `ff` | The next map, this map, whether friendly fire is on. |
| `/hp`, `/me` | Who killed you and with how much health; your damage since the spawn. |
| `/rank`, `/rankstats`, `/top15`, `/stats` | Your place, your saved numbers, the best players, another player's numbers. |
| `/statsme`, `/score`, `/report` | This map by weapon; rounds won; tell your team your weapon, health and armor. |
| `/switch`, `/hudtest` | The summary after your death on or off; show where it appears. |
| `/msounds` | The announcer's voice on or off for you. |
| `guns`, `respawn` | Deathmatch: bring the gun menu back; come back when dead. |

## Which release runs

These commands have no `th_` and need no right. They work in the server console, over rcon and in
the console of a player:

| Command | In the server console | For a player |
|---|---|---|
| `status`, `server`, `serverstatus` | The name, release, address and map of the server, and the players | The same, without the players' addresses |
| `meta` | The release, and how to use `meta` | The release |
| `meta info` | The release, and the plugins | The release |

In `status` the release ends the version line:

```
version :  48/1.1.2.7/Stdio 10211 insecure  (10) tinyhlds v2026.12.31
```

A server you built yourself shows the number of the source, such as `tinyhlds 0.1.0`.

For the server console and rcon only: `version` shows the release with the protocol and the build
number, `meta stats` the time each plugin used.
