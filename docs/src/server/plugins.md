# The ready plugins

Everything here is a Lua plugin in `addons/th/scripting`, and every one but `deathmatch` is
active from the first start. To switch one off, set `enabled = false` under its name in
`configs/plugins.toml`.

| Plugin | What it does |
|---|---|
| admin | Who is an admin, and whether players without an entry may stay. |
| admincmd | Kick, ban, slay, slap, map, settings, rcon and the lists. |
| adminchat | Messages to all and to the admins. |
| adminhelp | Lists the commands a player may use. |
| adminslots | Keeps the last places of the server for admins. |
| adminvote | Votes on a question, a map, a kick or a ban. |
| antiflood | Holds back the chat of a player who writes too fast. |
| menufront, plmenu, mapsmenu, cmdmenu, pluginmenu, telemenu | The admin menus: players, maps, settings, plugins and teleport. |
| multilingual | Each player chooses the language of the server's texts. |
| pausecfg | Pauses plugins, and remembers which. |
| nextmap, mapchooser | The next map, and a vote for it near the end of a map. |
| mapfade | Fades the screen to black around a map change. |
| timeleft | The time left and the time of day. |
| imessage, scrollmsg | Information texts and a running text. |
| restmenu | Takes weapons, equipment and ammo out of the game. |
| miscstats, statscfg | Announcements such as headshots and streaks, and their switches. |
| statsx, statslog | Players' numbers and ranks, in the game and in the log. |
| [deathmatch](deathmatch.md) | Deathmatch, off until you switch it on. |

## Settings

Each is in `configs/plugins/<plugin>.toml`. Those with a `th_` name are server settings
too, for `server.cfg`, `configs/cvars.toml` and `th_cvar`.

| Plugin | Setting | Default | Meaning |
|---|---|---|---|
| admin | `mode` (`th_mode`) | 1 | 2 puts out players with none of `join`, `slots`, `immunity`, `kick`, `ban`, `rcon`, `config`. |
| admin | `show_activity` (`th_show_activity`) | empty | `name`, `anonymous` or `off`; empty: `th.toml`. |
| admin | `database`, `database_table` | empty, `admins` | Admins from a database of `databases.toml`; columns steam_id, ip, player_name, password, can. |
| admincmd | `tempban_maxtime` (`th_tempban_maxtime`) | 4320 | Longest ban in minutes without `ban_forever`; 0: no limit. |
| adminslots | `reservation` (`th_reservation`) | 0 | Places kept for admins. |
| adminslots | `hideslots` (`th_hideslots`) | false | Do not show them in server lists. |
| adminvote | `vote_ratio` (`th_vote_ratio`) | 0.02 | Share of the cast votes an answer needs. |
| adminvote | `votekick_ratio`, `voteban_ratio`, `votemap_ratio` (`th_...`) | 0.4 | The same for kick, ban and map. |
| adminvote | `vote_time` (`th_vote_time`) | 10 | Seconds a vote is open. |
| adminvote | `vote_answers` (`th_vote_answers`) | true | Say who voted for what. |
| adminvote | `vote_delay` (`th_vote_delay`) | 60 | Seconds between votes (`th_last_voting` holds when the next may start). |
| antiflood | `flood_time` (`th_flood_time`) | 0.75 | Seconds between chat lines; 0: off. |
| adminhelp | `help_amount_per_page` (`th_help_amount_per_page`) | 10 | Commands on a page. |
| adminhelp | `help_display_msg`, `help_display_msg_time` (`th_...`) | true, 15 | Tell joining players about `th_help`, after so many seconds. |
| multilingual | `language_display_msg` (`th_language_display_msg`) | true | Tell joining players about `th_langmenu`, when there is more than one language. |
| plmenu | `ban_times`, `slap_damage`, `commands` | see file | The entries of the menus. |
| cmdmenu | `settings` | see file | The entries of `th_cvarmenu`. |
| mapchooser | `maps` | empty | Maps to vote on; empty: the map cycle. |
| mapchooser | `choices`, `vote_time`, `start_before` | 5, 15, 130 | Maps in the vote; seconds it is open; seconds before the end of the map it starts. |
| mapchooser | `extendmap_max` (`th_extendmap_max`), `extendmap_step` (`th_extendmap_step`) | 90, 15 | How far and by how much the vote can make the map longer, in minutes. An extension lasts for its map. |
| mapsmenu | `maps` | empty | Maps in the menus; empty: the map cycle. |
| mapfade | `fade_out`, `fade_in` | 1, 1 | Seconds the screen takes to go black before the map changes, and to come back when a player enters the next map and first spawns there (0: no fade). |
| nextmap | (`th_nextmap`) | the cycle | The map that comes next; a vote or an admin sets it. |
| timeleft | `time_voice` (`th_time_voice`) | true | Speak the answers of `timeleft` and `thetime`. |
| timeleft | `display` | 10, 5 and 1 minute, last 10 seconds | When the time left is called out, as for `th_time_display`. `th_timeleft` holds it as minutes and seconds. |
| imessage | `frequency` (`th_freq_imessage`), `messages` | 180, one welcome | Seconds between texts (0: none); each `"r g b\|text"`, with `%hostname%`. |
| scrollmsg | `message`, `frequency` | a welcome, 600 | The running text and the seconds between two runs (0: none). |
| restmenu | `weapons`, `equipment` | empty | Restricted when nothing is saved (`th_restrweapons`, `th_restrequipammo`). |
| restmenu | (`th_restrmapsettings`) | 0 | 1: save and load restrictions for each map by itself. |
| miscstats | `multikill`, `multikillsound`, `killstreak`, `killstreaksound`, `headshot`, `headshotsound`, `knifekill`, `grenadekill`, `grenadesuicide`, `teamkill`, `firstblood`, `bomb`, `bombcountdown`, `roundcounter`, `lastman` (`th_stats_<name>`) | true; `multikillsound` and `killstreaksound` false | Each announcement of a round. |
| statsx | `mode` (`th_statsx_mode`) | `hud` | The summary after a death: `hud`, `chat` or `off`. |
| statsx | `rank_bots` | false | Rank bots too. |
| statsx | `rank_by` | `steamid` | `steamid`, `name` or `ip`. A player whose id is still pending has no rank (without `steam.toml` the server does not check Steam tickets), so a LAN server may want `name`. |
| deathmatch | `enabled` | false | Play deathmatch. Its other settings are in `configs/plugins/deathmatch/settings.toml`; see [Deathmatch](deathmatch.md). |

## Notes

statslog has no settings: it writes each player's numbers by weapon to the server log when
the player leaves and at the end of a map.

Texts are in each plugin's `lang/en.toml`; add `lang/<code>.toml` beside it for another
language.

A plugin of yours that changes the map gets the fade to black too, when it says so first:


```lua
hl.event("map:changing"):fire(2) -- the map changes in two seconds
hl.timer(2, function() hl.change_level("de_dust2") end)
```

A `changelevel` typed on the server console leaves at once: it only fades in on the next map.
