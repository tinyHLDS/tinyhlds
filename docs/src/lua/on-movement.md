<!-- Made by the test of crates/gs-script/src/reference.rs; do not edit. -->

# Movement events

The steps of a player's movement. How events work: [Events](../mods/events.md).

Each event has a form that runs before the step, `hl.on_NAME`, and one that runs after it, `hl.on_post_NAME`. Before the step you can change an argument with [`hl.set_arg`](events.md#set_arg), or return [`hl.BLOCK`](events.md#block) or [`hl.OVERRIDE`](events.md#override).

| Event | When |
| --- | --- |
| [`pm_move`](#on_pm_move) | The movement code runs one command of a player. |
| [`pm_air_move`](#on_pm_air_move) | The movement code moves a player who is in the air. |
| [`pm_update_step_sound`](#on_pm_update_step_sound) | The movement code checks whether a footstep sound is due. |
| [`pm_ladder_move`](#on_pm_ladder_move) | The movement code moves a player on a ladder. |
| [`pm_water_jump`](#on_pm_water_jump) | A player is carried through a jump out of water. |
| [`pm_check_water_jump`](#on_pm_check_water_jump) | The movement code checks whether a swimming player can jump out of water. |
| [`pm_jump`](#on_pm_jump) | The movement code handles the jump key. |
| [`pm_duck`](#on_pm_duck) | The movement code handles ducking. |
| [`pm_un_duck`](#on_pm_un_duck) | A ducked player tries to stand up. |
| [`pm_play_step_sound`](#on_pm_play_step_sound) | A footstep sound is played for a player. |
| [`pm_air_accelerate`](#on_pm_air_accelerate) | A player in the air speeds up toward the wanted direction. |

## on_pm_move

The movement code runs one command of a player.

```lua
hl.on_pm_move(function(player, server) end)
hl.on_post_pm_move(function(player, server) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `player` | integer | Player number (slot), from 1. Cannot be changed. |
| `server` | integer | 1 when the movement runs on the server. Cannot be changed. |

## on_pm_air_move

The movement code moves a player who is in the air.

```lua
hl.on_pm_air_move(function(player) end)
hl.on_post_pm_air_move(function(player) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `player` | integer | Player number (slot), from 1. Cannot be changed. |

## on_pm_update_step_sound

The movement code checks whether a footstep sound is due.

```lua
hl.on_pm_update_step_sound(function(player) end)
hl.on_post_pm_update_step_sound(function(player) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `player` | integer | Player number (slot), from 1. Cannot be changed. |

## on_pm_ladder_move

The movement code moves a player on a ladder.

```lua
hl.on_pm_ladder_move(function(player, ladder) end)
hl.on_post_pm_ladder_move(function(player, ladder) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `player` | integer | Player number (slot), from 1. Cannot be changed. |
| `ladder` | integer | Entity number of the ladder. Cannot be changed. |

## on_pm_water_jump

A player is carried through a jump out of water.

```lua
hl.on_pm_water_jump(function(player) end)
hl.on_post_pm_water_jump(function(player) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `player` | integer | Player number (slot), from 1. Cannot be changed. |

## on_pm_check_water_jump

The movement code checks whether a swimming player can jump out of water.

```lua
hl.on_pm_check_water_jump(function(player) end)
hl.on_post_pm_check_water_jump(function(player) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `player` | integer | Player number (slot), from 1. Cannot be changed. |

## on_pm_jump

The movement code handles the jump key.

```lua
hl.on_pm_jump(function(player) end)
hl.on_post_pm_jump(function(player) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `player` | integer | Player number (slot), from 1. Cannot be changed. |

## on_pm_duck

The movement code handles ducking.

```lua
hl.on_pm_duck(function(player) end)
hl.on_post_pm_duck(function(player) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `player` | integer | Player number (slot), from 1. Cannot be changed. |

## on_pm_un_duck

A ducked player tries to stand up.

```lua
hl.on_pm_un_duck(function(player) end)
hl.on_post_pm_un_duck(function(player) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `player` | integer | Player number (slot), from 1. Cannot be changed. |

## on_pm_play_step_sound

A footstep sound is played for a player.

```lua
hl.on_pm_play_step_sound(function(player, step, fvol) end)
hl.on_post_pm_play_step_sound(function(player, step, fvol) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `player` | integer | Player number (slot), from 1. Cannot be changed. |
| `step` | integer | Number of the step sound kind. |
| `fvol` | number | Volume of the step, 0 to 1. |

## on_pm_air_accelerate

A player in the air speeds up toward the wanted direction.

```lua
hl.on_pm_air_accelerate(function(player, wishdir_x, wishdir_y, wishdir_z, wishspeed, accel) end)
hl.on_post_pm_air_accelerate(function(player, wishdir_x, wishdir_y, wishdir_z, wishspeed, accel) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `player` | integer | Player number (slot), from 1. Cannot be changed. |
| `wishdir_x`, `wishdir_y`, `wishdir_z` | number | Direction the player wants to move. |
| `wishspeed` | number | Speed the player wants to reach. |
| `accel` | number | How fast the player speeds up in the air. |
