<!-- Made by the test of crates/gs-script/src/reference.rs; do not edit. -->

# Player events

Players spawn, join a team, get points and money, watch others, and talk. How events work: [Events](../mods/events.md).

Each event has a form that runs before the step, `hl.on_NAME`, and one that runs after it, `hl.on_post_NAME`. Before the step you can change an argument with [`hl.set_arg`](events.md#set_arg), or return [`hl.BLOCK`](events.md#block) or [`hl.OVERRIDE`](events.md#override).

| Event | When |
| --- | --- |
| [`player_spawn`](#on_player_spawn) | A player spawns into the world. |
| [`round_respawn`](#on_round_respawn) | A player is respawned for a new round. |
| [`use_entity`](#on_use_entity) | An entity is used, for example a button or a door. |
| [`get_into_game`](#on_get_into_game) | A joining player enters the game. |
| [`joining_think`](#on_joining_think) | Runs every frame for a player who is still joining. |
| [`choose_team`](#on_choose_team) | A player picks a team. The answer says whether the choice was accepted. |
| [`choose_appearance`](#on_choose_appearance) | A player picks a model in the appearance menu. |
| [`switch_team`](#on_switch_team) | A player is moved to the other team. |
| [`can_switch_team`](#on_can_switch_team) | The game asks whether a player may change to a team. |
| [`drop_idle_player`](#on_drop_idle_player) | An idle player is kicked. |
| [`spawn_equip`](#on_spawn_equip) | The game equips a player at spawn. |
| [`give_default_items`](#on_give_default_items) | A player receives the starting equipment. |
| [`select_spawn_point`](#on_select_spawn_point) | The game chooses a spawn point for a player. |
| [`set_spawn_protection`](#on_set_spawn_protection) | A player gets spawn protection. |
| [`remove_spawn_protection`](#on_remove_spawn_protection) | A player's spawn protection ends. |
| [`make_vip`](#on_make_vip) | A player becomes the VIP. |
| [`make_bomber`](#on_make_bomber) | A player is given the bomb. Answering false means the player cannot carry it. |
| [`add_points`](#on_add_points) | Frags are added to one player's score. |
| [`add_points_to_team`](#on_add_points_to_team) | Frags are added to the score of every player on a team. |
| [`add_account`](#on_add_account) | A player's money changes. |
| [`take_health`](#on_take_health) | A player is healed. Answering false means nothing was healed. |
| [`reset_max_speed`](#on_reset_max_speed) | The game sets a player's maximum speed again. |
| [`set_animation`](#on_set_animation) | The game sets the animation of a player model. |
| [`set_user_info_model`](#on_set_user_info_model) | The game changes the model name stored in a player's settings. |
| [`set_user_info_name`](#on_set_user_info_name) | A player's new name is checked and set. Answering false refuses the name. |
| [`precache`](#on_precache) | The game loads the models and sounds that players need. |
| [`update_client_data`](#on_update_client_data) | Each frame, the game sends a player the changes to the screen information. |
| [`impulse_commands`](#on_impulse_commands) | The game handles a player's use key and impulse command. |
| [`player_jump`](#on_player_jump) | Runs when the game handles a player's jumping. |
| [`player_duck`](#on_player_duck) | Runs when the game handles a player's ducking. |
| [`player_radio`](#on_player_radio) | A player sends a radio message to a listener. |
| [`disappear`](#on_disappear) | Runs when the game makes a dead player's body disappear. |
| [`player_death_think`](#on_player_death_think) | Runs repeatedly for a dead player, until the death steps are over. |
| [`start_observer`](#on_start_observer) | A player starts to spectate. |
| [`start_death_cam`](#on_start_death_cam) | A dead player's view changes to the death camera. |
| [`observer_is_valid_target`](#on_observer_is_valid_target) | The game asks whether a spectator may watch the player in a slot. |
| [`observer_set_mode`](#on_observer_set_mode) | A spectator's camera mode changes. |
| [`observer_find_next_player`](#on_observer_find_next_player) | A spectator switches to another player to watch. |
| [`observer_think`](#on_observer_think) | Runs repeatedly while a player spectates, to handle keys and the camera. |
| [`get_force_camera`](#on_get_force_camera) | The game asks which camera mode a dead player is limited to. |
| [`update_status_bar`](#on_update_status_bar) | The game updates the status text about the target a player looks at. |
| [`show_menu`](#on_show_menu) | A text menu is shown to a player. |
| [`show_vgui_menu`](#on_show_vgui_menu) | A graphical game menu is shown to a player. |
| [`hint_message_ex`](#on_hint_message_ex) | A hint is shown to a player. The answer says whether the player may get it. |
| [`send_say_message`](#on_send_say_message) | A chat line is sent to its readers, the console and the log. |
| [`internal_command`](#on_internal_command) | A player sends a command that the game rules handle. |
| [`can_player_hear_player`](#on_can_player_hear_player) | The game asks whether one player hears another's voice. |
| [`bot_manager_on_event`](#on_bot_manager_on_event) | The bots are told about something that happened in the game. |

## on_player_spawn

A player spawns into the world.

```lua
hl.on_player_spawn(function(player) end)
hl.on_post_player_spawn(function(player) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `player` | integer | Player number (slot), from 1. Cannot be changed. |

## on_round_respawn

A player is respawned for a new round.

```lua
hl.on_round_respawn(function(player) end)
hl.on_post_round_respawn(function(player) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `player` | integer | Player number (slot), from 1. Cannot be changed. |

## on_use_entity

An entity is used, for example a button or a door.

```lua
hl.on_use_entity(function(ent, activator, caller, use_type, value) end)
hl.on_post_use_entity(function(ent, activator, caller, use_type, value) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `ent` | integer | Entity number of the entity. Players use their slot number. Cannot be changed. |
| `activator` | integer? | Entity number of the one that started the use. |
| `caller` | integer? | Entity number of the entity that called the use. |
| `use_type` | integer | Kind of use: 0 off, 1 on, 2 set, 3 toggle. |
| `value` | number | Number that goes with the use, for the set kind. |

## on_get_into_game

A joining player enters the game.

```lua
hl.on_get_into_game(function(player) end)
hl.on_post_get_into_game(function(player) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `player` | integer | Player number (slot), from 1. Cannot be changed. |

## on_joining_think

Runs every frame for a player who is still joining.

```lua
hl.on_joining_think(function(player) end)
hl.on_post_joining_think(function(player) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `player` | integer | Player number (slot), from 1. Cannot be changed. |

## on_choose_team

A player picks a team. The answer says whether the choice was accepted.

```lua
hl.on_choose_team(function(player, slot) end)
hl.on_post_choose_team(function(player, slot, result) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `player` | integer | Player number (slot), from 1. Cannot be changed. |
| `slot` | integer | Number picked in the menu. |

**Answer** (boolean): Whether the choice was accepted.

## on_choose_appearance

A player picks a model in the appearance menu.

```lua
hl.on_choose_appearance(function(player, slot) end)
hl.on_post_choose_appearance(function(player, slot) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `player` | integer | Player number (slot), from 1. Cannot be changed. |
| `slot` | integer | Number picked in the menu. |

## on_switch_team

A player is moved to the other team.

```lua
hl.on_switch_team(function(player) end)
hl.on_post_switch_team(function(player) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `player` | integer | Player number (slot), from 1. Cannot be changed. |

## on_can_switch_team

The game asks whether a player may change to a team.

```lua
hl.on_can_switch_team(function(player, team) end)
hl.on_post_can_switch_team(function(player, team, result) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `player` | integer | Player number (slot), from 1. Cannot be changed. |
| `team` | integer | Number of the team, 1 Terrorist, 2 CT. |

**Answer** (boolean): Whether the player may switch.

## on_drop_idle_player

An idle player is kicked.

```lua
hl.on_drop_idle_player(function(player, reason) end)
hl.on_post_drop_idle_player(function(player, reason) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `player` | integer | Player number (slot), from 1. Cannot be changed. |
| `reason` | string | Text that says why. |

## on_spawn_equip

The game equips a player at spawn.

```lua
hl.on_spawn_equip(function(player) end)
hl.on_post_spawn_equip(function(player) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `player` | integer | Player number (slot), from 1. Cannot be changed. |

## on_give_default_items

A player receives the starting equipment.

```lua
hl.on_give_default_items(function(player) end)
hl.on_post_give_default_items(function(player) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `player` | integer | Player number (slot), from 1. Cannot be changed. |

## on_select_spawn_point

The game chooses a spawn point for a player.

```lua
hl.on_select_spawn_point(function(player) end)
hl.on_post_select_spawn_point(function(player, result) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `player` | integer | Player number (slot), from 1. Cannot be changed. |

**Answer** (integer): Entity number of the spawn point, 0 for none.

## on_set_spawn_protection

A player gets spawn protection.

```lua
hl.on_set_spawn_protection(function(player, seconds) end)
hl.on_post_set_spawn_protection(function(player, seconds) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `player` | integer | Player number (slot), from 1. Cannot be changed. |
| `seconds` | number | Time in seconds. |

## on_remove_spawn_protection

A player's spawn protection ends.

```lua
hl.on_remove_spawn_protection(function(player) end)
hl.on_post_remove_spawn_protection(function(player) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `player` | integer | Player number (slot), from 1. Cannot be changed. |

## on_make_vip

A player becomes the VIP.

```lua
hl.on_make_vip(function(player) end)
hl.on_post_make_vip(function(player) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `player` | integer | Player number (slot), from 1. Cannot be changed. |

## on_make_bomber

A player is given the bomb. Answering false means the player cannot carry it.

```lua
hl.on_make_bomber(function(player) end)
hl.on_post_make_bomber(function(player, result) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `player` | integer | Player number (slot), from 1. Cannot be changed. |

**Answer** (boolean): Whether the player got the bomb.

## on_add_points

Frags are added to one player's score.

```lua
hl.on_add_points(function(player, score, allow_negative) end)
hl.on_post_add_points(function(player, score, allow_negative) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `player` | integer | Player number (slot), from 1. Cannot be changed. |
| `score` | integer | Frags to add. |
| `allow_negative` | boolean | Whether the score may go below zero. |

## on_add_points_to_team

Frags are added to the score of every player on a team.

```lua
hl.on_add_points_to_team(function(player, score, allow_negative) end)
hl.on_post_add_points_to_team(function(player, score, allow_negative) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `player` | integer | Player number (slot), from 1. Cannot be changed. |
| `score` | integer | Frags to add. |
| `allow_negative` | boolean | Whether the score may go below zero. |

## on_add_account

A player's money changes.

```lua
hl.on_add_account(function(player, amount, reward, track) end)
hl.on_post_add_account(function(player, amount, reward, track) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `player` | integer | Player number (slot), from 1. Cannot be changed. |
| `amount` | integer | Amount of money. |
| `reward` | integer | Number of the reason for the money change. |
| `track` | boolean | Whether the client's money display shows the change. |

## on_take_health

A player is healed. Answering false means nothing was healed.

```lua
hl.on_take_health(function(player, health, bits) end)
hl.on_post_take_health(function(player, health, bits, result) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `player` | integer | Player number (slot), from 1. Cannot be changed. |
| `health` | number | Amount of health points. |
| `bits` | integer | Kind of damage: bits of hl.DMG. |

**Answer** (boolean): Whether any health was restored.

## on_reset_max_speed

The game sets a player's maximum speed again.

```lua
hl.on_reset_max_speed(function(player) end)
hl.on_post_reset_max_speed(function(player) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `player` | integer | Player number (slot), from 1. Cannot be changed. |

## on_set_animation

The game sets the animation of a player model.

```lua
hl.on_set_animation(function(player, anim) end)
hl.on_post_set_animation(function(player, anim) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `player` | integer | Player number (slot), from 1. Cannot be changed. |
| `anim` | integer | Number of the player animation, such as walk, jump or reload. |

## on_set_user_info_model

The game changes the model name stored in a player's settings.

```lua
hl.on_set_user_info_model(function(player, model) end)
hl.on_post_set_user_info_model(function(player, model) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `player` | integer | Player number (slot), from 1. Cannot be changed. |
| `model` | string | Name of the player model, empty for none. |

## on_set_user_info_name

A player's new name is checked and set. Answering false refuses the name.

```lua
hl.on_set_user_info_name(function(player, name) end)
hl.on_post_set_user_info_name(function(player, name, result) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `player` | integer | Player number (slot), from 1. Cannot be changed. |
| `name` | string | The new name of the player. |

**Answer** (boolean): Whether the name is accepted.

## on_precache

The game loads the models and sounds that players need.

```lua
hl.on_precache(function(player) end)
hl.on_post_precache(function(player) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `player` | integer | Player number (slot), from 1. Cannot be changed. |

## on_update_client_data

Each frame, the game sends a player the changes to the screen information.

```lua
hl.on_update_client_data(function(player) end)
hl.on_post_update_client_data(function(player) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `player` | integer | Player number (slot), from 1. Cannot be changed. |

## on_impulse_commands

The game handles a player's use key and impulse command.

```lua
hl.on_impulse_commands(function(player) end)
hl.on_post_impulse_commands(function(player) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `player` | integer | Player number (slot), from 1. Cannot be changed. |

## on_player_jump

Runs when the game handles a player's jumping.

```lua
hl.on_player_jump(function(player) end)
hl.on_post_player_jump(function(player) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `player` | integer | Player number (slot), from 1. Cannot be changed. |

## on_player_duck

Runs when the game handles a player's ducking.

```lua
hl.on_player_duck(function(player) end)
hl.on_post_player_duck(function(player) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `player` | integer | Player number (slot), from 1. Cannot be changed. |

## on_player_radio

A player sends a radio message to a listener.

```lua
hl.on_player_radio(function(player, msg_id, msg_verbose, pitch, show_icon) end)
hl.on_post_player_radio(function(player, msg_id, msg_verbose, pitch, show_icon) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `player` | integer | Player number (slot), from 1. Cannot be changed. |
| `msg_id` | string | Name of the radio sound. |
| `msg_verbose` | string? | Radio text to show. |
| `pitch` | integer | Sound pitch, 100 is normal. |
| `show_icon` | boolean | Whether the radio icon is shown over the sender. |

## on_disappear

Runs when the game makes a dead player's body disappear.

```lua
hl.on_disappear(function(player) end)
hl.on_post_disappear(function(player) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `player` | integer | Player number (slot), from 1. Cannot be changed. |

## on_player_death_think

Runs repeatedly for a dead player, until the death steps are over.

```lua
hl.on_player_death_think(function(player) end)
hl.on_post_player_death_think(function(player) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `player` | integer | Player number (slot), from 1. Cannot be changed. |

## on_start_observer

A player starts to spectate.

```lua
hl.on_start_observer(function(player, position_x, position_y, position_z, angles_x, angles_y, angles_z) end)
hl.on_post_start_observer(function(player, position_x, position_y, position_z, angles_x, angles_y, angles_z) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `player` | integer | Player number (slot), from 1. Cannot be changed. |
| `position_x`, `position_y`, `position_z` | number | Position of the spectator camera. |
| `angles_x`, `angles_y`, `angles_z` | number | Facing direction as pitch, yaw and roll in degrees. |

## on_start_death_cam

A dead player's view changes to the death camera.

```lua
hl.on_start_death_cam(function(player) end)
hl.on_post_start_death_cam(function(player) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `player` | integer | Player number (slot), from 1. Cannot be changed. |

## on_observer_is_valid_target

The game asks whether a spectator may watch the player in a slot.

```lua
hl.on_observer_is_valid_target(function(player, index, same_team) end)
hl.on_post_observer_is_valid_target(function(player, index, same_team, result) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `player` | integer | Player number (slot), from 1. Cannot be changed. |
| `index` | integer | Player number of the wanted target. |
| `same_team` | boolean | Whether only teammates are allowed. |

**Answer** (integer?): The player that may be watched, or none.

## on_observer_set_mode

A spectator's camera mode changes.

```lua
hl.on_observer_set_mode(function(player, mode) end)
hl.on_post_observer_set_mode(function(player, mode) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `player` | integer | Player number (slot), from 1. Cannot be changed. |
| `mode` | integer | Camera mode: 1 locked chase, 2 free chase, 3 free, 4 eyes, 5 map free, 6 map chase. |

## on_observer_find_next_player

A spectator switches to another player to watch.

```lua
hl.on_observer_find_next_player(function(player, reverse, by_name, name) end)
hl.on_post_observer_find_next_player(function(player, reverse, by_name, name) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `player` | integer | Player number (slot), from 1. Cannot be changed. |
| `reverse` | boolean | Whether to search backward. |
| `by_name` | boolean | Whether to look for the player with the given name. |
| `name` | string | Name of the player to watch, empty for the next one. |

## on_observer_think

Runs repeatedly while a player spectates, to handle keys and the camera.

```lua
hl.on_observer_think(function(player) end)
hl.on_post_observer_think(function(player) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `player` | integer | Player number (slot), from 1. Cannot be changed. |

## on_get_force_camera

The game asks which camera mode a dead player is limited to.

```lua
hl.on_get_force_camera(function(player) end)
hl.on_post_get_force_camera(function(player, result) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `player` | integer | Player number (slot), from 1. Cannot be changed. |

**Answer** (integer): Camera mode number the player is limited to.

## on_update_status_bar

The game updates the status text about the target a player looks at.

```lua
hl.on_update_status_bar(function(player) end)
hl.on_post_update_status_bar(function(player) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `player` | integer | Player number (slot), from 1. Cannot be changed. |

## on_show_menu

A text menu is shown to a player.

```lua
hl.on_show_menu(function(player, bits, time, need_more, text) end)
hl.on_post_show_menu(function(player, bits, time, need_more, text) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `player` | integer | Player number (slot), from 1. Cannot be changed. |
| `bits` | integer | One bit for each number key the player can press: 1 for key 1, 2 for key 2, 4 for key 3. |
| `time` | integer | Seconds the menu stays, -1 for no limit. |
| `need_more` | integer | Whether the menu text continues in another part. |
| `text` | string | The lines of the menu. \n starts a new line; \r, \y, \w and \d color what follows. |

## on_show_vgui_menu

A graphical game menu is shown to a player.

```lua
hl.on_show_vgui_menu(function(player, menu, bits, old_menu) end)
hl.on_post_show_vgui_menu(function(player, menu, bits, old_menu) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `player` | integer | Player number (slot), from 1. Cannot be changed. |
| `menu` | integer | Number of the menu. |
| `bits` | integer | One bit for each number key the player can press: 1 for key 1, 2 for key 2, 4 for key 3. |
| `old_menu` | string | Text menu to use if the client does not show graphical menus. |

## on_hint_message_ex

A hint is shown to a player. The answer says whether the player may get it.

```lua
hl.on_hint_message_ex(function(player, text, duration, display_if_dead, is_override) end)
hl.on_post_hint_message_ex(function(player, text, duration, display_if_dead, is_override, result) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `player` | integer | Player number (slot), from 1. Cannot be changed. |
| `text` | string | The text. |
| `duration` | number | Time in seconds. |
| `display_if_dead` | boolean | Whether a dead player also sees the hint. |
| `is_override` | boolean | Whether the hint is shown even if the player turned hints off or saw it. |

**Answer** (boolean): Whether the player may get the hint.

## on_send_say_message

A chat line is sent to its readers, the console and the log.

```lua
hl.on_send_say_message(function(player, cmd, teamonly, text, format, console_format, sender_dead, place, console_uses_place) end)
hl.on_post_send_say_message(function(player, cmd, teamonly, text, format, console_format, sender_dead, place, console_uses_place) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `player` | integer | Player number (slot), from 1. Cannot be changed. |
| `cmd` | string | The command word. |
| `teamonly` | boolean | Whether it is team chat. |
| `text` | string | The text. |
| `format` | string | Format string of the chat line. |
| `console_format` | string | Format string of the console line. |
| `sender_dead` | boolean | Whether the sender is dead. |
| `place` | string? | Name of the place on the map. |
| `console_uses_place` | boolean | Whether the console line includes the place name. |

## on_internal_command

A player sends a command that the game rules handle.

```lua
hl.on_internal_command(function(player, command, arg) end)
hl.on_post_internal_command(function(player, command, arg) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `player` | integer | Player number (slot), from 1. Cannot be changed. |
| `command` | string | The command name. |
| `arg` | string | The first word after the command. |

## on_can_player_hear_player

The game asks whether one player hears another's voice.

```lua
hl.on_can_player_hear_player(function(listener, sender) end)
hl.on_post_can_player_hear_player(function(listener, sender, result) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `listener` | integer | Player number of the listener. Cannot be changed. |
| `sender` | integer | Player number of the speaker. |

**Answer** (boolean): Whether the listener hears the sender.

## on_bot_manager_on_event

The bots are told about something that happened in the game.

```lua
hl.on_bot_manager_on_event(function(event, entity, other) end)
hl.on_post_bot_manager_on_event(function(event, entity, other) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `event` | integer | Number of the game event. Cannot be changed. |
| `entity` | integer? | Entity number of the entity involved. Cannot be changed. |
| `other` | integer? | Entity number of the other entity. Cannot be changed. |
