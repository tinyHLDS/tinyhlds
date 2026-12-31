<!-- Made by the test of crates/gs-script/src/reference.rs; do not edit. -->

# Object events

Questions that the game asks about any object, such as whether it is alive or a player. How events work: [Events](../mods/events.md).

Each event has a form that runs before the step, `hl.on_NAME`, and one that runs after it, `hl.on_post_NAME`. Before the step you can change an argument with [`hl.set_arg`](events.md#set_arg), or return [`hl.BLOCK`](events.md#block) or [`hl.OVERRIDE`](events.md#override).

| Event | When |
| --- | --- |
| [`reset_sequence_info`](#on_reset_sequence_info) | An entity's animation data is reset for a new animation. |
| [`entity_restart`](#on_entity_restart) | A map entity is reset for a new round. |
| [`object_caps`](#on_object_caps) | The game asks how a player may use an entity. |
| [`next_target`](#on_next_target) | The game asks where a train or path goes next. |
| [`toggle_delay`](#on_toggle_delay) | The game asks how long a train or camera waits. |
| [`on_controls`](#on_on_controls) | The game asks whether a player stands where an object is controlled from. |
| [`body_target`](#on_body_target) | The game asks which point of an entity a blast or a tank aims at. |
| [`is_in_world`](#on_is_in_world) | The game asks whether an entity is still inside the map. |
| [`activate`](#on_activate) | A spawned map entity gets a second setup pass. |
| [`set_object_collision_box`](#on_set_object_collision_box) | The game sets the box that an entity collides with. |
| [`is_triggered`](#on_is_triggered) | The game asks whether a master or spawn point lets an activator through. |
| [`is_moving`](#on_is_moving) | The game asks whether a hostage is moving. |
| [`bsp_model_question`](#on_bsp_model_question) | The game asks whether an entity is made from map geometry. |
| [`has_target`](#on_has_target) | The game asks whether an entity counts a named target as one of its inputs. |
| [`is_net_client`](#on_is_net_client) | The game asks whether an entity is a client that messages can be sent to. |
| [`team_id`](#on_team_id) | The game asks for the team name of an entity. |
| [`ear_position`](#on_ear_position) | The game asks where an entity hears a flash. |
| [`should_fade_on_death`](#on_should_fade_on_death) | The game asks whether a gibbed body is removed. |
| [`fvec_visible`](#on_fvec_visible) | The game asks whether an entity can see a point. |
| [`classify`](#on_classify) | The game asks what kind of creature an entity is. |
| [`gun_position`](#on_gun_position) | The game asks where the shots of an entity start. |
| [`is_alive`](#on_is_alive) | The game asks whether an entity is alive, for damage and knife checks. |
| [`is_player`](#on_is_player) | The game asks whether an entity is a player. |
| [`is_bot`](#on_is_bot) | The game asks whether an entity is a bot. |
| [`center`](#on_center) | The game asks for the center point of an entity. |
| [`eye_position`](#on_eye_position) | The game asks where the eyes of an entity are. |

## on_reset_sequence_info

An entity's animation data is reset for a new animation.

```lua
hl.on_reset_sequence_info(function(entity) end)
hl.on_post_reset_sequence_info(function(entity) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `entity` | integer | Entity number of the entity involved. Cannot be changed. |

## on_entity_restart

A map entity is reset for a new round.

```lua
hl.on_entity_restart(function(ent) end)
hl.on_post_entity_restart(function(ent) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `ent` | integer | Entity number of the entity. Players use their slot number. Cannot be changed. |

## on_object_caps

The game asks how a player may use an entity.

```lua
hl.on_object_caps(function(ent) end)
hl.on_post_object_caps(function(ent, result) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `ent` | integer | Entity number of the entity. Players use their slot number. Cannot be changed. |

**Answer** (integer): Bit flags of how the entity can be used.

## on_next_target

The game asks where a train or path goes next.

```lua
hl.on_next_target(function(ent) end)
hl.on_post_next_target(function(ent, result) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `ent` | integer | Entity number of the entity. Players use their slot number. Cannot be changed. |

**Answer** (integer): Entity number of the next stop, 0 for none.

## on_toggle_delay

The game asks how long a train or camera waits.

```lua
hl.on_toggle_delay(function(ent) end)
hl.on_post_toggle_delay(function(ent, result) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `ent` | integer | Entity number of the entity. Players use their slot number. Cannot be changed. |

**Answer** (number): Waiting time in seconds.

## on_on_controls

The game asks whether a player stands where an object is controlled from.

```lua
hl.on_on_controls(function(ent, player) end)
hl.on_post_on_controls(function(ent, player, result) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `ent` | integer | Entity number of the entity. Players use their slot number. Cannot be changed. |
| `player` | integer | Player number (slot), from 1. Cannot be changed. |

**Answer** (boolean): Whether the player stands at the controls.

## on_body_target

The game asks which point of an entity a blast or a tank aims at.

```lua
hl.on_body_target(function(ent, target_x, target_y, target_z) end)
hl.on_post_body_target(function(ent, target_x, target_y, target_z, result_x, result_y, result_z) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `ent` | integer | Entity number of the entity. Players use their slot number. Cannot be changed. |
| `target_x`, `target_y`, `target_z` | number | A value of the game's own aim request. |

**Answer** (three values, each number): The point to aim at, as three numbers.

## on_is_in_world

The game asks whether an entity is still inside the map.

```lua
hl.on_is_in_world(function(ent) end)
hl.on_post_is_in_world(function(ent, result) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `ent` | integer | Entity number of the entity. Players use their slot number. Cannot be changed. |

**Answer** (boolean): Whether the entity is inside the map. False removes a grenade or bomb.

## on_activate

A spawned map entity gets a second setup pass.

```lua
hl.on_activate(function(ent) end)
hl.on_post_activate(function(ent) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `ent` | integer | Entity number of the entity. Players use their slot number. Cannot be changed. |

## on_set_object_collision_box

The game sets the box that an entity collides with.

```lua
hl.on_set_object_collision_box(function(ent) end)
hl.on_post_set_object_collision_box(function(ent) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `ent` | integer | Entity number of the entity. Players use their slot number. Cannot be changed. |

## on_is_triggered

The game asks whether a master or spawn point lets an activator through.

```lua
hl.on_is_triggered(function(ent, activator) end)
hl.on_post_is_triggered(function(ent, activator, result) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `ent` | integer | Entity number of the entity. Players use their slot number. Cannot be changed. |
| `activator` | integer | Entity number of the one that started the use. Cannot be changed. |

**Answer** (boolean): Whether the activator is let through.

## on_is_moving

The game asks whether a hostage is moving.

```lua
hl.on_is_moving(function(ent) end)
hl.on_post_is_moving(function(ent, result) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `ent` | integer | Entity number of the entity. Players use their slot number. Cannot be changed. |

**Answer** (boolean): Whether it is moving.

## on_bsp_model_question

The game asks whether an entity is made from map geometry.

```lua
hl.on_bsp_model_question(function(ent) end)
hl.on_post_bsp_model_question(function(ent, result) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `ent` | integer | Entity number of the entity. Players use their slot number. Cannot be changed. |

**Answer** (boolean): Whether it is map geometry.

## on_has_target

The game asks whether an entity counts a named target as one of its inputs.

```lua
hl.on_has_target(function(ent, target) end)
hl.on_post_has_target(function(ent, target, result) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `ent` | integer | Entity number of the entity. Players use their slot number. Cannot be changed. |
| `target` | string | Name of the target. Cannot be changed. |

**Answer** (boolean): Whether the target counts as an input.

## on_is_net_client

The game asks whether an entity is a client that messages can be sent to.

```lua
hl.on_is_net_client(function(ent) end)
hl.on_post_is_net_client(function(ent, result) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `ent` | integer | Entity number of the entity. Players use their slot number. Cannot be changed. |

**Answer** (boolean): Whether it is a client that gets messages.

## on_team_id

The game asks for the team name of an entity.

```lua
hl.on_team_id(function(ent) end)
hl.on_post_team_id(function(ent, result) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `ent` | integer | Entity number of the entity. Players use their slot number. Cannot be changed. |

**Answer** (string): Team name, or an empty string.

## on_ear_position

The game asks where an entity hears a flash.

```lua
hl.on_ear_position(function(ent) end)
hl.on_post_ear_position(function(ent, result_x, result_y, result_z) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `ent` | integer | Entity number of the entity. Players use their slot number. Cannot be changed. |

**Answer** (three values, each number): Position of the ears, as three numbers.

## on_should_fade_on_death

The game asks whether a gibbed body is removed.

```lua
hl.on_should_fade_on_death(function(ent) end)
hl.on_post_should_fade_on_death(function(ent, result) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `ent` | integer | Entity number of the entity. Players use their slot number. Cannot be changed. |

**Answer** (boolean): Whether the gibbed body is removed.

## on_fvec_visible

The game asks whether an entity can see a point.

```lua
hl.on_fvec_visible(function(ent, place_x, place_y, place_z) end)
hl.on_post_fvec_visible(function(ent, place_x, place_y, place_z, result) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `ent` | integer | Entity number of the entity. Players use their slot number. Cannot be changed. |
| `place_x`, `place_y`, `place_z` | number | The point to look at. Cannot be changed. |

**Answer** (boolean): Whether the entity sees the point.

## on_classify

The game asks what kind of creature an entity is.

```lua
hl.on_classify(function(ent) end)
hl.on_post_classify(function(ent, result) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `ent` | integer | Entity number of the entity. Players use their slot number. Cannot be changed. |

**Answer** (integer): Creature class: 0 none, 2 player, 3 hostage, 14 vehicle.

## on_gun_position

The game asks where the shots of an entity start.

```lua
hl.on_gun_position(function(ent) end)
hl.on_post_gun_position(function(ent, result_x, result_y, result_z) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `ent` | integer | Entity number of the entity. Players use their slot number. Cannot be changed. |

**Answer** (three values, each number): Position the shots start from, as three numbers.

## on_is_alive

The game asks whether an entity is alive, for damage and knife checks.

```lua
hl.on_is_alive(function(ent) end)
hl.on_post_is_alive(function(ent, result) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `ent` | integer | Entity number of the entity. Players use their slot number. Cannot be changed. |

**Answer** (boolean): Whether the entity is alive.

## on_is_player

The game asks whether an entity is a player.

```lua
hl.on_is_player(function(ent) end)
hl.on_post_is_player(function(ent, result) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `ent` | integer | Entity number of the entity. Players use their slot number. Cannot be changed. |

**Answer** (boolean): Whether the entity is a player.

## on_is_bot

The game asks whether an entity is a bot.

```lua
hl.on_is_bot(function(ent) end)
hl.on_post_is_bot(function(ent, result) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `ent` | integer | Entity number of the entity. Players use their slot number. Cannot be changed. |

**Answer** (boolean): Whether the entity is a bot.

## on_center

The game asks for the center point of an entity.

```lua
hl.on_center(function(ent) end)
hl.on_post_center(function(ent, result_x, result_y, result_z) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `ent` | integer | Entity number of the entity. Players use their slot number. Cannot be changed. |

**Answer** (three values, each number): The center point, as three numbers.

## on_eye_position

The game asks where the eyes of an entity are.

```lua
hl.on_eye_position(function(ent) end)
hl.on_post_eye_position(function(ent, result_x, result_y, result_z) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `ent` | integer | Entity number of the entity. Players use their slot number. Cannot be changed. |

**Answer** (three values, each number): The eye position, as three numbers.
