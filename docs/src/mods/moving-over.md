# Bringing your scripts over

For script writers who know the older plugin system for these games. There is no
compatibility layer: a plugin is rewritten in Lua. This page is ordered by what you want to
do. The other pages of this part explain each step with examples, and the
[API reference](../lua/index.md) lists every call and event.

## What is different

- Lua instead of a compiled language: no compile step, no headers, no tags. `th reload
  <name>` loads a changed file into the running server.
- A plugin is a folder, `addons/th/scripting/<name>/<name>.lua`. There is one `hl` table and
  nothing to include.
- A player is a number from 1 to `hl.max_clients()`; 0 is the server console.
- Lists and tables count from 1. `0` is true in Lua: compare flags with `~= 0`.
- Events are functions you set while the file loads, `hl.on_NAME` before the game does a
  step and `hl.on_post_NAME` after it. To stop a step, return `hl.BLOCK` (with the step's
  answer, where it has one).
- What you ask the game to do from inside an event is done after your function returns.
- A plugin that is too slow in several frames in a row is paused. Use timers and events, not
  work in every frame. Time in which the system gave the processor to another program does not
  count as yours. Time in a function or listener of another plugin counts for that plugin.

## How do I ...

| Task | Use |
|---|---|
| say what my plugin is | `hl.plugin{ name=, version=, author= }` |
| run code at a map's start or end | `hl.on_map_start`, `hl.on_configs_loaded`, `hl.on_map_end` |
| load models and sounds | `hl.on_precache` with `hl.precache_model`, `hl.precache_sound` |
| add a command for console, chat or server | `hl.command{ name=, right=, places=, args_min=, run= }` |
| catch a command the game or client has | `hl.on_command(name, fn)` |
| check rights and pick targets | `right=` of the command, `hl.has_right`, `hl.find_target` |
| log what an admin did and tell players | `hl.log_admin`, `hl.show_activity` |
| make a server setting | `hl.cvar{ name=, default=, min=, max= }` |
| read or change any setting, and hear of changes | `hl.get_cvar`, `hl.set_cvar`, `hl.add_cvar_listener` |
| give my plugin a settings file | `hl.config{ ... }`; for more, `hl.read_toml(name)` |
| react to joining and leaving | `hl.on_client_put_in_server`, `hl.on_client_disconnect` |
| react to a spawn, damage or a death | `hl.on_post_player_spawn`, `hl.on_take_damage`, `hl.on_post_killed` |
| react to rounds and the bomb | `hl.on_post_restart_round`, `hl.on_round_end`, `hl.on_plant_bomb`, `hl.on_defuse_bomb_end` |
| read or write data of a player or an object | `hl.get`, `hl.set`, by name, no offsets |
| list players or find objects | `hl.players{ alive=, bot= }`, `hl.find{ class= }` |
| create, move or remove objects | `hl.create`, `hl.set_origin`, `hl.remove_entity` |
| trace a line or see what a player looks at | `hl.trace`, `hl.aim` |
| give weapons, ammo, money or armor | `hl.give_item`, `hl.set_ammo`, `hl.set_money`, `hl.set_armor` |
| forbid a weapon | `hl.on_has_restrict_item`, or the library `th_restrict` of the ready plugins |
| do something later or again and again | `hl.timer(seconds, fn, again)`, `hl.cancel_timer` |
| do steps with pauses between them | `hl.run`, `hl.wait`, `hl.await` |
| play a sound | `hl.sound` |
| draw beams, lights, smoke, explosions | `hl.fx` |
| fade or shake a player's screen | `hl.screen` |
| make and steer a bot | `hl.create_bot`, `hl.move_bot`, `hl.path` |
| print to chat, the screen or a window | `hl.chat`, `hl.center_print`, `hl.hud`, `hl.motd` |
| show a page with buttons | [`hl.web`](web.md) |
| show panels, marks or a screen to choose from | [`hl.ui`](ui.md) |
| translate texts | `lang/<code>.toml` and `hl.t`, `hl.say_t`, `hl.center_t` |
| show a menu | `hl.menu{ title=, items= }:show(player, seconds)`, `hl.player_menu` |
| send or change a game message | `hl.send_message`, `hl.on_message`, `hl.block_message` |
| read the game log | `hl.on_log` |
| keep values across map changes and restarts | `hl.store(name)` |
| use a database | `hl.database(name)`; queries answer later, the server never waits |
| keep statistics | `hl.stats` |
| share functions or events between plugins | `hl.provide`, `hl.use`, `hl.event`, `hl.on_event`; load order with `wants` in `plugin.toml` |
| fetch something from the network | `hl.http`, `hl.socket` |
| name a button, damage kind, hit place | `hl.BUTTON`, `hl.DMG`, `hl.HIT` and [more](../lua/constants.md) |

Text from players (names, chat) is never safe to put into a server command line. Pass the
parts to `hl.server_command(name, ...)`, which quotes them, or use the call that does the
job directly.

What an include file was for, a base plugin that others build on, is a library: see the
`zombie` and `antidote` plugins in [A plugin others add to](library-example.md).

A script reads and writes no files outside `addons/th`.
