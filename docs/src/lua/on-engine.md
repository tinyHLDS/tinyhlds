<!-- Made by the test of crates/gs-script/src/reference.rs; do not edit. -->

# Engine events

Loading files, models and sounds, objects that are made and freed, console text and settings. How events work: [Events](../mods/events.md).

Each event has a form that runs before the step, `hl.on_NAME`, and one that runs after it, `hl.on_post_NAME`. Before the step you can change an argument with [`hl.set_arg`](events.md#set_arg), or return [`hl.BLOCK`](events.md#block) or [`hl.OVERRIDE`](events.md#override).

| Event | When |
| --- | --- |
| [`precache_model`](#on_precache_model) | A model is added to the list that clients load. The answer is its number. |
| [`precache_sound`](#on_precache_sound) | A sound is added to the list that clients load. The answer is its number. |
| [`precache_generic`](#on_precache_generic) | A file is added to the list that clients download. The answer is its number. |
| [`precache_event`](#on_precache_event) | An event script is added to the load list. The answer is its number, 0 if refused. |
| [`server_frame`](#on_server_frame) | One server frame, from reading packets to sending them. Blocking it stops both. |
| [`cvar_direct_set`](#on_cvar_direct_set) | A registered server variable gets a value. |
| [`con_printf`](#on_con_printf) | Text is printed to the server console. |
| [`client_printf`](#on_client_printf) | The server sends console text to one client. |
| [`sv_start_sound`](#on_sv_start_sound) | The server sends a sound to clients. |
| [`pf_remove`](#on_pf_remove) | The game removes an entity. |
| [`ed_alloc`](#on_ed_alloc) | The server creates a new entity slot. |
| [`ed_free`](#on_ed_free) | The server frees an entity and its game data. |
| [`activate_server`](#on_activate_server) | The server activates the loaded map and builds its file list. |
| [`add_resource`](#on_add_resource) | A file is added to the list of the map's resources. |
| [`load_brush_model`](#on_load_brush_model) | The server loads a map geometry model. |
| [`load_studio_model`](#on_load_studio_model) | The server loads a studio model, such as a player or weapon model. |
| [`get_entity_init`](#on_get_entity_init) | The game looks up which kind of entity a class name creates. |
| [`play_reliable_event`](#on_play_reliable_event) | An event is sent reliably to one client. |
| [`event_playback`](#on_event_playback) | An event, such as a shot effect, is played to clients. |
| [`establish_time_base`](#on_establish_time_base) | The server works out the start time of a player's new commands. |
| [`allow_physent`](#on_allow_physent) | The game asks whether a player's movement can collide with or see an entity. |
| [`set_model`](#on_set_model) | An entity gets a model. |
| [`set_size`](#on_set_size) | An entity gets the size of its collision box. |
| [`set_origin`](#on_set_origin) | An entity is moved to a position. |
| [`set_view`](#on_set_view) | A client's camera is set to look through an entity. |
| [`light_style`](#on_light_style) | A light style of the map is set. |
| [`static_decal`](#on_static_decal) | A permanent decal is added to the map. |
| [`emit_ambient_sound`](#on_emit_ambient_sound) | A sound is played from a place in the map. |
| [`is_map_valid`](#on_is_map_valid) | The server checks whether a map can be played. |
| [`alert_message`](#on_alert_message) | A line goes to the server console or the game log. |
| [`decal_index`](#on_decal_index) | The number of a decal is looked up by name. |
| [`model_index`](#on_model_index) | The number of a loaded model is looked up by name. |
| [`model_frames`](#on_model_frames) | The number of frames of a model is looked up. |
| [`find_entity_by_string`](#on_find_entity_by_string) | The server searches for the next entity with a matching field. |
| [`drop_to_floor`](#on_drop_to_floor) | An entity is put down on the floor below it. |
| [`find_entity_in_sphere`](#on_find_entity_in_sphere) | The server searches for the next entity near a point. |
| [`point_contents`](#on_point_contents) | The server looks up what is at a point, such as water or solid. |
| [`reg_user_msg`](#on_reg_user_msg) | The game registers a network message and gets its number. |
| [`set_group_mask`](#on_set_group_mask) | The server sets which entity groups traces can see. |
| [`find_client_in_pvs`](#on_find_client_in_pvs) | The server looks for a player that could see an entity. |
| [`trace_texture`](#on_trace_texture) | The server finds the texture that a line hits. |
| [`game_description`](#on_game_description) | The server asks for the game name shown in the server list. |
| [`sys_error`](#on_sys_error) | The server is about to stop with an error. |
| [`check_visibility`](#on_check_visibility) | The server asks whether an entity is in a player's view area. |
| [`pm_find_texture_type`](#on_pm_find_texture_type) | The movement code looks up the material of a texture. |

## on_precache_model

A model is added to the list that clients load. The answer is its number.

```lua
hl.on_precache_model(function(name) end)
hl.on_post_precache_model(function(name, result) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `name` | string | Path of the model file. |

**Answer** (integer): Number of the model.

## on_precache_sound

A sound is added to the list that clients load. The answer is its number.

```lua
hl.on_precache_sound(function(name) end)
hl.on_post_precache_sound(function(name, result) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `name` | string | Path of the sound file. |

**Answer** (integer): Number of the sound.

## on_precache_generic

A file is added to the list that clients download. The answer is its number.

```lua
hl.on_precache_generic(function(name) end)
hl.on_post_precache_generic(function(name, result) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `name` | string | Path of the file. |

**Answer** (integer): Number of the file.

## on_precache_event

An event script is added to the load list. The answer is its number, 0 if refused.

```lua
hl.on_precache_event(function(kind, name) end)
hl.on_post_precache_event(function(kind, name, result) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `kind` | integer | Number of the event file type, normally 1. |
| `name` | string | Path of the event file. |

**Answer** (integer): Number of the event, 0 if refused.

## on_server_frame

One server frame, from reading packets to sending them. Blocking it stops both.

```lua
hl.on_server_frame(function() end)
hl.on_post_server_frame(function() end)
```

## on_cvar_direct_set

A registered server variable gets a value.

```lua
hl.on_cvar_direct_set(function(name, value) end)
hl.on_post_cvar_direct_set(function(name, value) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `name` | string | Name of the server variable. Cannot be changed. |
| `value` | string | The value. |

## on_con_printf

Text is printed to the server console.

```lua
hl.on_con_printf(function(text) end)
hl.on_post_con_printf(function(text) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `text` | string | The text. |

## on_client_printf

The server sends console text to one client.

```lua
hl.on_client_printf(function(player, text) end)
hl.on_post_client_printf(function(player, text) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `player` | integer | Player number (slot), from 1. Cannot be changed. |
| `text` | string | The text. |

## on_sv_start_sound

The server sends a sound to clients.

```lua
hl.on_sv_start_sound(function(recipients, entity, channel, sample, volume, attenuation, flags, pitch) end)
hl.on_post_sv_start_sound(function(recipients, entity, channel, sample, volume, attenuation, flags, pitch) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `recipients` | integer | 1 leaves out the entity's own client, 0 includes it. |
| `entity` | integer | Entity number the sound comes from. |
| `channel` | integer | Sound channel, from hl.CHANNEL. A new sound ends the old one on the same channel. |
| `sample` | string | Path of the sound file. |
| `volume` | integer | Loudness, 0 to 255. |
| `attenuation` | number | How fast the sound fades with distance. Larger values fade sooner. |
| `flags` | integer | 0 to play, 32 to stop, 64 to change the volume, 128 to change the pitch. Add them for more than one. |
| `pitch` | integer | Sound pitch, 100 is normal. |

## on_pf_remove

The game removes an entity.

```lua
hl.on_pf_remove(function(entity) end)
hl.on_post_pf_remove(function(entity) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `entity` | integer | Entity number of the entity involved. Cannot be changed. |

## on_ed_alloc

The server creates a new entity slot.

```lua
hl.on_ed_alloc(function() end)
hl.on_post_ed_alloc(function(result) end)
```

**Answer** (integer?): Number of the new entity, or none when none is left.

## on_ed_free

The server frees an entity and its game data.

```lua
hl.on_ed_free(function(entity) end)
hl.on_post_ed_free(function(entity) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `entity` | integer | Entity number of the entity involved. Cannot be changed. |

## on_activate_server

The server activates the loaded map and builds its file list.

```lua
hl.on_activate_server(function(run_physics) end)
hl.on_post_activate_server(function(run_physics) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `run_physics` | boolean | Whether physics frames run to let things settle. |

## on_add_resource

A file is added to the list of the map's resources.

```lua
hl.on_add_resource(function(kind, name, size, flags, index) end)
hl.on_post_add_resource(function(kind, name, size, flags, index) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `kind` | integer | Number of the resource type. |
| `name` | string | Path of the file. |
| `size` | integer | Size in bytes. |
| `flags` | integer | 1 when a player cannot play without the file, 0 otherwise. |
| `index` | integer | Number of the file in its list. |

## on_load_brush_model

The server loads a map geometry model.

```lua
hl.on_load_brush_model(function(name) end)
hl.on_post_load_brush_model(function(name) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `name` | string | Path of the model file. Cannot be changed. |

## on_load_studio_model

The server loads a studio model, such as a player or weapon model.

```lua
hl.on_load_studio_model(function(name) end)
hl.on_post_load_studio_model(function(name) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `name` | string | Path of the model file. Cannot be changed. |

## on_get_entity_init

The game looks up which kind of entity a class name creates.

```lua
hl.on_get_entity_init(function(classname) end)
hl.on_post_get_entity_init(function(classname, result) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `classname` | string | Class name of the entity, such as weapon_ak47. Cannot be changed. |

**Answer** (string?): Class name used to create the entity, empty or none if there is none.

## on_play_reliable_event

An event is sent reliably to one client.

```lua
hl.on_play_reliable_event(function(player, entindex, eventindex, delay, ducking, origin_x, origin_y, origin_z, angles_x, angles_y, angles_z, fparam1, fparam2, iparam1, iparam2, bparam1, bparam2) end)
hl.on_post_play_reliable_event(function(player, entindex, eventindex, delay, ducking, origin_x, origin_y, origin_z, angles_x, angles_y, angles_z, fparam1, fparam2, iparam1, iparam2, bparam1, bparam2) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `player` | integer | Player number (slot), from 1. Cannot be changed. |
| `entindex` | integer | Entity number that the event comes from. |
| `eventindex` | integer | Number of the loaded event. |
| `delay` | number | Delay in seconds. |
| `ducking` | integer | Whether the event's player is ducked, 1 or 0. |
| `origin_x`, `origin_y`, `origin_z` | number | Position in map units. |
| `angles_x`, `angles_y`, `angles_z` | number | Facing direction as pitch, yaw and roll in degrees. |
| `fparam1` | number | First number value of the event. |
| `fparam2` | number | Second number value of the event. |
| `iparam1` | integer | First integer value of the event. |
| `iparam2` | integer | Second integer value of the event. |
| `bparam1` | integer | First true or false value of the event. |
| `bparam2` | integer | Second true or false value of the event. |

## on_event_playback

An event, such as a shot effect, is played to clients.

```lua
hl.on_event_playback(function(flags, invoker, index, delay, origin_x, origin_y, origin_z, angles_x, angles_y, angles_z, fparam1, fparam2, iparam1, iparam2, bparam1, bparam2) end)
hl.on_post_event_playback(function(flags, invoker, index, delay, origin_x, origin_y, origin_z, angles_x, angles_y, angles_z, fparam1, fparam2, iparam1, iparam2, bparam1, bparam2) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `flags` | integer | Bit flags that choose which players get the event. |
| `invoker` | integer? | Entity number that caused the event. |
| `index` | integer | Number of the loaded event. |
| `delay` | number | Delay in seconds. |
| `origin_x`, `origin_y`, `origin_z` | number | Position in map units. |
| `angles_x`, `angles_y`, `angles_z` | number | Facing direction as pitch, yaw and roll in degrees. |
| `fparam1` | number | First number value of the event. |
| `fparam2` | number | Second number value of the event. |
| `iparam1` | integer | First integer value of the event. |
| `iparam2` | integer | Second integer value of the event. |
| `bparam1` | integer | First true or false value of the event. |
| `bparam2` | integer | Second true or false value of the event. |

## on_establish_time_base

The server works out the start time of a player's new commands.

```lua
hl.on_establish_time_base(function(player, msecs, dropped, numbackup, numcmds) end)
hl.on_post_establish_time_base(function(player, msecs, dropped, numbackup, numcmds) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `player` | integer | Player number (slot), from 1. Cannot be changed. |
| `msecs` | string | Length of each command in milliseconds, newest first. |
| `dropped` | integer | Number of commands lost on the network. |
| `numbackup` | integer | Number of older commands sent again as backup. |
| `numcmds` | integer | Number of new commands in the packet. |

## on_allow_physent

The game asks whether a player's movement can collide with or see an entity.

```lua
hl.on_allow_physent(function(check, player) end)
hl.on_post_allow_physent(function(check, player, result) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `check` | integer | Entity number of the entity being tested. Cannot be changed. |
| `player` | integer | Player number (slot), from 1. Cannot be changed. |

**Answer** (boolean): Whether the entity counts for the player's movement.

## on_set_model

An entity gets a model.

```lua
hl.on_set_model(function(ent, model) end)
hl.on_post_set_model(function(ent, model) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `ent` | integer | Entity number of the entity. Players use their slot number. Cannot be changed. |
| `model` | string | Path or name of the model. |

## on_set_size

An entity gets the size of its collision box.

```lua
hl.on_set_size(function(ent, min_x, min_y, min_z, max_x, max_y, max_z) end)
hl.on_post_set_size(function(ent, min_x, min_y, min_z, max_x, max_y, max_z) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `ent` | integer | Entity number of the entity. Players use their slot number. Cannot be changed. |
| `min_x`, `min_y`, `min_z` | number | Lower corner of the box, relative to the entity. |
| `max_x`, `max_y`, `max_z` | number | Upper corner of the box, relative to the entity. |

## on_set_origin

An entity is moved to a position.

```lua
hl.on_set_origin(function(ent, origin_x, origin_y, origin_z) end)
hl.on_post_set_origin(function(ent, origin_x, origin_y, origin_z) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `ent` | integer | Entity number of the entity. Players use their slot number. Cannot be changed. |
| `origin_x`, `origin_y`, `origin_z` | number | Position in map units. |

## on_set_view

A client's camera is set to look through an entity.

```lua
hl.on_set_view(function(client, view) end)
hl.on_post_set_view(function(client, view) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `client` | integer | Entity number of the client. Cannot be changed. |
| `view` | integer | Entity number that the client looks through. |

## on_light_style

A light style of the map is set.

```lua
hl.on_light_style(function(style, pattern) end)
hl.on_post_light_style(function(style, pattern) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `style` | integer | Number of the light style. |
| `pattern` | string | Brightness letters from a (dark) to z (bright) that repeat. |

## on_static_decal

A permanent decal is added to the map.

```lua
hl.on_static_decal(function(origin_x, origin_y, origin_z, decal, ent, model) end)
hl.on_post_static_decal(function(origin_x, origin_y, origin_z, decal, ent, model) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `origin_x`, `origin_y`, `origin_z` | number | Position in map units. |
| `decal` | integer | Number of the decal. |
| `ent` | integer | Entity number of the entity. Players use their slot number. |
| `model` | integer | Number of the model the decal is on. |

## on_emit_ambient_sound

A sound is played from a place in the map.

```lua
hl.on_emit_ambient_sound(function(ent, pos_x, pos_y, pos_z, sample, volume, attenuation, flags, pitch) end)
hl.on_post_emit_ambient_sound(function(ent, pos_x, pos_y, pos_z, sample, volume, attenuation, flags, pitch) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `ent` | integer | Entity number of the entity. Players use their slot number. Cannot be changed. |
| `pos_x`, `pos_y`, `pos_z` | number | Position of the sound. |
| `sample` | string | Path of the sound file. |
| `volume` | number | Loudness, 0 to 1. |
| `attenuation` | number | How fast the sound fades with distance. Larger values fade sooner. |
| `flags` | integer | 0 to play, 32 to stop, 64 to change the volume, 128 to change the pitch. Add them for more than one. |
| `pitch` | integer | Sound pitch, 100 is normal. |

## on_is_map_valid

The server checks whether a map can be played.

```lua
hl.on_is_map_valid(function(name) end)
hl.on_post_is_map_valid(function(name, result) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `name` | string | Name of the map, without .bsp. |

**Answer** (boolean): Whether the map can be played.

## on_alert_message

A line goes to the server console or the game log.

```lua
hl.on_alert_message(function(level, text) end)
hl.on_post_alert_message(function(level, text) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `level` | integer | Number of the message kind. |
| `text` | string | The text. |

## on_decal_index

The number of a decal is looked up by name.

```lua
hl.on_decal_index(function(name) end)
hl.on_post_decal_index(function(name, result) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `name` | string | Name of the decal, such as {shot1. |

**Answer** (integer): Number of the decal.

## on_model_index

The number of a loaded model is looked up by name.

```lua
hl.on_model_index(function(name) end)
hl.on_post_model_index(function(name, result) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `name` | string | Path of the model file. |

**Answer** (integer): Number of the model.

## on_model_frames

The number of frames of a model is looked up.

```lua
hl.on_model_frames(function(model) end)
hl.on_post_model_frames(function(model, result) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `model` | integer | Number of the model. |

**Answer** (integer): Number of frames.

## on_find_entity_by_string

The server searches for the next entity with a matching field.

```lua
hl.on_find_entity_by_string(function(start, field, value) end)
hl.on_post_find_entity_by_string(function(start, field, value, result) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `start` | integer? | Entity number to search after, or none to start at the beginning. |
| `field` | string | Which field to search, such as classname or targetname. Cannot be changed. |
| `value` | string | The text the field must have. |

**Answer** (integer?): Entity number that was found, 0 for none.

## on_drop_to_floor

An entity is put down on the floor below it.

```lua
hl.on_drop_to_floor(function(ent) end)
hl.on_post_drop_to_floor(function(ent, result) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `ent` | integer | Entity number of the entity. Players use their slot number. Cannot be changed. |

**Answer** (integer): 1 if the entity was put on a floor, 0 if none was found, -1 if stuck.

## on_find_entity_in_sphere

The server searches for the next entity near a point.

```lua
hl.on_find_entity_in_sphere(function(start, origin_x, origin_y, origin_z, radius) end)
hl.on_post_find_entity_in_sphere(function(start, origin_x, origin_y, origin_z, radius, result) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `start` | integer? | Entity number to search after, or none to start at the beginning. |
| `origin_x`, `origin_y`, `origin_z` | number | Position in map units. |
| `radius` | number | Search distance in map units. |

**Answer** (integer?): Entity number that was found, 0 for none.

## on_point_contents

The server looks up what is at a point, such as water or solid.

```lua
hl.on_point_contents(function(point_x, point_y, point_z) end)
hl.on_post_point_contents(function(point_x, point_y, point_z, result) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `point_x`, `point_y`, `point_z` | number | The point to check. |

**Answer** (integer): Contents: -1 empty, -2 solid, -3 water, -4 slime, -5 lava, -6 sky.

## on_reg_user_msg

The game registers a network message and gets its number.

```lua
hl.on_reg_user_msg(function(name, size) end)
hl.on_post_reg_user_msg(function(name, size, result) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `name` | string | Name of the message, such as DeathMsg. |
| `size` | integer | Size of the message in bytes, -1 for a variable size. |

**Answer** (integer): Number of the message.

## on_set_group_mask

The server sets which entity groups traces can see.

```lua
hl.on_set_group_mask(function(mask, op) end)
hl.on_post_set_group_mask(function(mask, op) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `mask` | integer | Bit mask of entity groups. |
| `op` | integer | How the group mask is compared. |

## on_find_client_in_pvs

The server looks for a player that could see an entity.

```lua
hl.on_find_client_in_pvs(function(ent) end)
hl.on_post_find_client_in_pvs(function(ent, result) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `ent` | integer | Entity number of the entity. Players use their slot number. Cannot be changed. |

**Answer** (integer?): Player number that could see it, 0 for none.

## on_trace_texture

The server finds the texture that a line hits.

```lua
hl.on_trace_texture(function(ent, start_x, start_y, start_z, end_x, end_y, end_z) end)
hl.on_post_trace_texture(function(ent, start_x, start_y, start_z, end_x, end_y, end_z, result) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `ent` | integer | Entity number of the entity. Players use their slot number. Cannot be changed. |
| `start_x`, `start_y`, `start_z` | number | The start point. |
| `end_x`, `end_y`, `end_z` | number | The end point of the line. |

**Answer** (string?): Name of the texture that was hit.

## on_game_description

The server asks for the game name shown in the server list.

```lua
hl.on_game_description(function(name) end)
hl.on_post_game_description(function(name, result) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `name` | string | The name. |

**Answer** (string): The game name shown in the server list.

## on_sys_error

The server is about to stop with an error.

```lua
hl.on_sys_error(function(text) end)
hl.on_post_sys_error(function(text) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `text` | string | The text. |

## on_check_visibility

The server asks whether an entity is in a player's view area.

```lua
hl.on_check_visibility(function(player, ent) end)
hl.on_post_check_visibility(function(player, ent, result) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `player` | integer | Player number (slot), from 1. Cannot be changed. |
| `ent` | integer | Entity number of the entity. Players use their slot number. Cannot be changed. |

**Answer** (boolean): Whether the entity is in view.

## on_pm_find_texture_type

The movement code looks up the material of a texture.

```lua
hl.on_pm_find_texture_type(function(name) end)
hl.on_post_pm_find_texture_type(function(name, result) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `name` | string | Name of the texture. |

**Answer** (integer): Number of the material type.
