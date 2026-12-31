<!-- Made by the test of crates/gs-script/src/reference.rs; do not edit. -->

# Round and bomb events

Rounds start and end, teams are balanced, maps change, the bomb is planted and defused. How events work: [Events](../mods/events.md).

Each event has a form that runs before the step, `hl.on_NAME`, and one that runs after it, `hl.on_post_NAME`. Before the step you can change an argument with [`hl.set_arg`](events.md#set_arg), or return [`hl.BLOCK`](events.md#block) or [`hl.OVERRIDE`](events.md#override).

| Event | When |
| --- | --- |
| [`round_end`](#on_round_end) | A round is about to end. Answering false means the round did not end. |
| [`check_win_conditions`](#on_check_win_conditions) | The game checks whether a team has won the round. |
| [`restart_round`](#on_restart_round) | The game starts the next round. |
| [`clean_up_map`](#on_clean_up_map) | The game resets the map objects for a new round. |
| [`check_map_conditions`](#on_check_map_conditions) | The game searches the map for its goals, such as bomb sites and hostages. |
| [`on_round_freeze_end`](#on_on_round_freeze_end) | The freeze time ends and players can move. |
| [`rules_think`](#on_rules_think) | Runs every frame for the game rules. |
| [`balance_teams`](#on_balance_teams) | The game moves players to even out the teams. |
| [`team_full`](#on_team_full) | The game asks whether a team has no spawn point left. |
| [`team_stacked`](#on_team_stacked) | The game asks whether a team change makes the teams unfair. |
| [`go_to_intermission`](#on_go_to_intermission) | The match is over and the scoreboard pause begins. |
| [`change_level`](#on_change_level) | The game changes to the next map. |
| [`install_game_rules`](#on_install_game_rules) | The game creates its rules object for the map. |
| [`rules_server_deactivate`](#on_rules_server_deactivate) | The game rules are told that the map is being left. |
| [`rules_player_spawn`](#on_rules_player_spawn) | The game rules handle a player who spawns. |
| [`fplayer_can_respawn`](#on_fplayer_can_respawn) | The game asks whether a player may spawn now. |
| [`get_player_spawn_spot`](#on_get_player_spawn_spot) | The game picks a spawn point and places the player there. |
| [`rules_client_user_info_changed`](#on_rules_client_user_info_changed) | The game rules handle a change of a player's settings. |
| [`plant_bomb`](#on_plant_bomb) | The planted bomb is created in the world. |
| [`defuse_bomb_start`](#on_defuse_bomb_start) | A player starts to defuse the bomb. |
| [`defuse_bomb_end`](#on_defuse_bomb_end) | A player stops defusing the bomb, either done or interrupted. |
| [`explode_bomb`](#on_explode_bomb) | The planted bomb explodes. |

## on_round_end

A round is about to end. Answering false means the round did not end.

```lua
hl.on_round_end(function(win_status, event, delay) end)
hl.on_post_round_end(function(win_status, event, delay, result) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `win_status` | integer | Winner: 1 CT, 2 Terrorists, 3 draw. Cannot be changed. |
| `event` | integer | Number of the reason the round ends. |
| `delay` | number | Seconds before the next round starts. |

**Answer** (boolean): Whether the round ended.

## on_check_win_conditions

The game checks whether a team has won the round.

```lua
hl.on_check_win_conditions(function() end)
hl.on_post_check_win_conditions(function() end)
```

## on_restart_round

The game starts the next round.

```lua
hl.on_restart_round(function() end)
hl.on_post_restart_round(function() end)
```

## on_clean_up_map

The game resets the map objects for a new round.

```lua
hl.on_clean_up_map(function() end)
hl.on_post_clean_up_map(function() end)
```

## on_check_map_conditions

The game searches the map for its goals, such as bomb sites and hostages.

```lua
hl.on_check_map_conditions(function() end)
hl.on_post_check_map_conditions(function() end)
```

## on_on_round_freeze_end

The freeze time ends and players can move.

```lua
hl.on_on_round_freeze_end(function() end)
hl.on_post_on_round_freeze_end(function() end)
```

## on_rules_think

Runs every frame for the game rules.

```lua
hl.on_rules_think(function() end)
hl.on_post_rules_think(function() end)
```

## on_balance_teams

The game moves players to even out the teams.

```lua
hl.on_balance_teams(function() end)
hl.on_post_balance_teams(function() end)
```

## on_team_full

The game asks whether a team has no spawn point left.

```lua
hl.on_team_full(function(team) end)
hl.on_post_team_full(function(team, result) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `team` | integer | Number of the team, 1 Terrorist, 2 CT. |

**Answer** (boolean): Whether the team is full.

## on_team_stacked

The game asks whether a team change makes the teams unfair.

```lua
hl.on_team_stacked(function(new_team, cur_team) end)
hl.on_post_team_stacked(function(new_team, cur_team, result) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `new_team` | integer | Number of the team the player wants, 1 Terrorist, 2 CT. |
| `cur_team` | integer | Number of the player's current team, 1 Terrorist, 2 CT. |

**Answer** (boolean): Whether the change unbalances the teams.

## on_go_to_intermission

The match is over and the scoreboard pause begins.

```lua
hl.on_go_to_intermission(function() end)
hl.on_post_go_to_intermission(function() end)
```

## on_change_level

The game changes to the next map.

```lua
hl.on_change_level(function() end)
hl.on_post_change_level(function() end)
```

## on_install_game_rules

The game creates its rules object for the map.

```lua
hl.on_install_game_rules(function() end)
hl.on_post_install_game_rules(function() end)
```

## on_rules_server_deactivate

The game rules are told that the map is being left.

```lua
hl.on_rules_server_deactivate(function() end)
hl.on_post_rules_server_deactivate(function() end)
```

## on_rules_player_spawn

The game rules handle a player who spawns.

```lua
hl.on_rules_player_spawn(function(player) end)
hl.on_post_rules_player_spawn(function(player) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `player` | integer | Player number (slot), from 1. Cannot be changed. |

## on_fplayer_can_respawn

The game asks whether a player may spawn now.

```lua
hl.on_fplayer_can_respawn(function(player) end)
hl.on_post_fplayer_can_respawn(function(player, result) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `player` | integer | Player number (slot), from 1. Cannot be changed. |

**Answer** (boolean): Whether the player may spawn.

## on_get_player_spawn_spot

The game picks a spawn point and places the player there.

```lua
hl.on_get_player_spawn_spot(function(player) end)
hl.on_post_get_player_spawn_spot(function(player, result) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `player` | integer | Player number (slot), from 1. Cannot be changed. |

**Answer** (integer?): Entity number of the spawn point.

## on_rules_client_user_info_changed

The game rules handle a change of a player's settings.

```lua
hl.on_rules_client_user_info_changed(function(player, info) end)
hl.on_post_rules_client_user_info_changed(function(player, info) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `player` | integer | Player number (slot), from 1. Cannot be changed. |
| `info` | string | The settings string of the player. |

## on_plant_bomb

The planted bomb is created in the world.

```lua
hl.on_plant_bomb(function(owner, start_x, start_y, start_z, angles_x, angles_y, angles_z) end)
hl.on_post_plant_bomb(function(owner, start_x, start_y, start_z, angles_x, angles_y, angles_z, result) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `owner` | integer | Entity number of the owner. Cannot be changed. |
| `start_x`, `start_y`, `start_z` | number | The start point. |
| `angles_x`, `angles_y`, `angles_z` | number | Facing direction as pitch, yaw and roll in degrees. |

**Answer** (integer?): Entity number of the planted bomb.

## on_defuse_bomb_start

A player starts to defuse the bomb.

```lua
hl.on_defuse_bomb_start(function(bomb, player) end)
hl.on_post_defuse_bomb_start(function(bomb, player) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `bomb` | integer | Entity number of the planted bomb. Cannot be changed. |
| `player` | integer | Player number (slot), from 1. Cannot be changed. |

## on_defuse_bomb_end

A player stops defusing the bomb, either done or interrupted.

```lua
hl.on_defuse_bomb_end(function(bomb, player, defused) end)
hl.on_post_defuse_bomb_end(function(bomb, player, defused) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `bomb` | integer | Entity number of the planted bomb. Cannot be changed. |
| `player` | integer | Player number (slot), from 1. Cannot be changed. |
| `defused` | boolean | Whether the bomb was defused. |

## on_explode_bomb

The planted bomb explodes.

```lua
hl.on_explode_bomb(function(grenade, fraction, end_pos_x, end_pos_y, end_pos_z, plane_normal_x, plane_normal_y, plane_normal_z, bits) end)
hl.on_post_explode_bomb(function(grenade, fraction, end_pos_x, end_pos_y, end_pos_z, plane_normal_x, plane_normal_y, plane_normal_z, bits) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `grenade` | integer | Entity number of the grenade or bomb. Cannot be changed. |
| `fraction` | number | How far along its path the trace got, 0 to 1. |
| `end_pos_x`, `end_pos_y`, `end_pos_z` | number | The end point of the trace at the explosion. |
| `plane_normal_x`, `plane_normal_y`, `plane_normal_z` | number | Direction that the hit surface faces. |
| `bits` | integer | Damage type as bit flags, such as 2 for bullet and 32 for fall. |
