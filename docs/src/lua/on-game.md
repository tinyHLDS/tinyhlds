<!-- Made by the test of crates/gs-script/src/reference.rs; do not edit. -->

# Game events

Clients that come and go, objects that think, touch and get used, frames and maps. How events work: [Events](../mods/events.md).

Each event has a form that runs before the step, `hl.on_NAME`, and one that runs after it, `hl.on_post_NAME`. Before the step you can change an argument with [`hl.set_arg`](events.md#set_arg), or return [`hl.BLOCK`](events.md#block) or [`hl.OVERRIDE`](events.md#override).

| Event | When |
| --- | --- |
| [`client_connect`](#on_client_connect) | Runs when a client connects. Answering false refuses the client. |
| [`inconsistent_file`](#on_inconsistent_file) | A client's file does not match the server's copy. The answer is the disconnect message. |
| [`player_customization`](#on_player_customization) | A client brings its own file to the server, such as a spray logo. |
| [`think`](#on_think) | An entity's scheduled think time arrives and the entity runs its own logic. |
| [`start_frame`](#on_start_frame) | Runs once each server frame, before physics. |
| [`player_pre_think`](#on_player_pre_think) | Runs for each player command, before the player moves. |
| [`player_post_think`](#on_player_post_think) | Runs for each player command, after the player moves. |
| [`cmd_start`](#on_cmd_start) | The server starts to run one input command of a player, before the pre-think. |
| [`cmd_end`](#on_cmd_end) | One input command of a player is finished, after the post-think. |
| [`client_kill`](#on_client_kill) | A player uses the kill command to commit suicide. |
| [`key_value`](#on_key_value) | The map gives an entity one setting, a key and its value, before the entity spawns. |
| [`spawn`](#on_spawn) | An entity spawns. Answering false removes the entity. |
| [`server_activate`](#on_server_activate) | A new map is loaded and active. |
| [`client_command`](#on_client_command) | A client sends a command to the game. The answer says whether the game handled it. |
| [`client_put_in_server`](#on_client_put_in_server) | A client has loaded in, and the game sets up its player. |
| [`release_entity_private_data`](#on_release_entity_private_data) | The game throws away its own data about an entity that is being freed. |
| [`client_disconnect`](#on_client_disconnect) | A player who had spawned leaves the server, before the slot is cleared. |
| [`server_deactivate`](#on_server_deactivate) | The current map is being left. |
| [`client_user_info_changed`](#on_client_user_info_changed) | A client's settings string changes, such as its name. The answer is the string the game keeps. |
| [`setup_visibility`](#on_setup_visibility) | The game picks the point that decides what a client can see. |
| [`touch`](#on_touch) | One entity touches another, for example a trigger or a solid object. |
| [`blocked`](#on_blocked) | A moving object, such as a door, cannot push another entity out of its way. |

## on_client_connect

Runs when a client connects. Answering false refuses the client.

```lua
hl.on_client_connect(function(ent, name) end)
hl.on_post_client_connect(function(ent, name, result) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `ent` | integer | Entity number of the entity. Players use their slot number. |
| `name` | string | Name of the player. |

**Answer** (boolean): Whether the client may join.

## on_inconsistent_file

A client's file does not match the server's copy. The answer is the disconnect message.

```lua
hl.on_inconsistent_file(function(ent, filename) end)
hl.on_post_inconsistent_file(function(ent, filename, result) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `ent` | integer | Entity number of the entity. Players use their slot number. |
| `filename` | string | Path of the file. |

**Answer** (string?): The disconnect message shown to the client.

## on_player_customization

A client brings its own file to the server, such as a spray logo.

```lua
hl.on_player_customization(function(ent, kind, frames) end)
hl.on_post_player_customization(function(ent, kind, frames) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `ent` | integer | Entity number of the entity. Players use their slot number. |
| `kind` | integer | Number of the resource type. |
| `frames` | integer | Number of pictures in the spray logo. |

## on_think

An entity's scheduled think time arrives and the entity runs its own logic.

```lua
hl.on_think(function(ent) end)
hl.on_post_think(function(ent) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `ent` | integer | Entity number of the entity. Players use their slot number. |

## on_start_frame

Runs once each server frame, before physics.

```lua
hl.on_start_frame(function() end)
hl.on_post_start_frame(function() end)
```

## on_player_pre_think

Runs for each player command, before the player moves.

```lua
hl.on_player_pre_think(function(ent) end)
hl.on_post_player_pre_think(function(ent) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `ent` | integer | Entity number of the entity. Players use their slot number. |

## on_player_post_think

Runs for each player command, after the player moves.

```lua
hl.on_player_post_think(function(ent) end)
hl.on_post_player_post_think(function(ent) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `ent` | integer | Entity number of the entity. Players use their slot number. |

## on_cmd_start

The server starts to run one input command of a player, before the pre-think.

```lua
hl.on_cmd_start(function(ent, seed) end)
hl.on_post_cmd_start(function(ent, seed) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `ent` | integer | Entity number of the entity. Players use their slot number. |
| `seed` | integer | Random seed of this command. |

## on_cmd_end

One input command of a player is finished, after the post-think.

```lua
hl.on_cmd_end(function(ent) end)
hl.on_post_cmd_end(function(ent) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `ent` | integer | Entity number of the entity. Players use their slot number. |

## on_client_kill

A player uses the kill command to commit suicide.

```lua
hl.on_client_kill(function(ent) end)
hl.on_post_client_kill(function(ent) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `ent` | integer | Entity number of the entity. Players use their slot number. |

## on_key_value

The map gives an entity one setting, a key and its value, before the entity spawns.

```lua
hl.on_key_value(function(ent, key, value) end)
hl.on_post_key_value(function(ent, key, value) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `ent` | integer | Entity number of the entity. Players use their slot number. |
| `key` | string | Name of the setting. |
| `value` | string | The value, as a text. |

## on_spawn

An entity spawns. Answering false removes the entity.

```lua
hl.on_spawn(function(ent) end)
hl.on_post_spawn(function(ent, result) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `ent` | integer | Entity number of the entity. Players use their slot number. |

**Answer** (boolean): Whether the entity stays. False removes it.

## on_server_activate

A new map is loaded and active.

```lua
hl.on_server_activate(function(max_clients) end)
hl.on_post_server_activate(function(max_clients) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `max_clients` | integer | Number of player slots. |

## on_client_command

A client sends a command to the game. The answer says whether the game handled it.

```lua
hl.on_client_command(function(ent, cmd) end)
hl.on_post_client_command(function(ent, cmd, result) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `ent` | integer | Entity number of the entity. Players use their slot number. |
| `cmd` | string | The command word. |

**Answer** (boolean): Whether the game handled the command.

## on_client_put_in_server

A client has loaded in, and the game sets up its player.

```lua
hl.on_client_put_in_server(function(ent) end)
hl.on_post_client_put_in_server(function(ent) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `ent` | integer | Entity number of the entity. Players use their slot number. |

## on_release_entity_private_data

The game throws away its own data about an entity that is being freed.

```lua
hl.on_release_entity_private_data(function(ent) end)
hl.on_post_release_entity_private_data(function(ent) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `ent` | integer | Entity number of the entity. Players use their slot number. |

## on_client_disconnect

A player who had spawned leaves the server, before the slot is cleared.

```lua
hl.on_client_disconnect(function(ent) end)
hl.on_post_client_disconnect(function(ent) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `ent` | integer | Entity number of the entity. Players use their slot number. |

## on_server_deactivate

The current map is being left.

```lua
hl.on_server_deactivate(function() end)
hl.on_post_server_deactivate(function() end)
```

## on_client_user_info_changed

A client's settings string changes, such as its name. The answer is the string the game keeps.

```lua
hl.on_client_user_info_changed(function(ent, info) end)
hl.on_post_client_user_info_changed(function(ent, info, result) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `ent` | integer | Entity number of the entity. Players use their slot number. |
| `info` | string | The settings string of the player. |

**Answer** (string?): The settings string the game keeps.

## on_setup_visibility

The game picks the point that decides what a client can see.

```lua
hl.on_setup_visibility(function(view, client) end)
hl.on_post_setup_visibility(function(view, client, result_x, result_y, result_z) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `view` | integer | Entity number that the client looks through. |
| `client` | integer | Entity number of the client. |

**Answer** (three values, each number?): The point that decides what the client can see, as three numbers.

## on_touch

One entity touches another, for example a trigger or a solid object.

```lua
hl.on_touch(function(touched, other) end)
hl.on_post_touch(function(touched, other) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `touched` | integer | Entity number of the touched entity. |
| `other` | integer | Entity number of the other entity. |

## on_blocked

A moving object, such as a door, cannot push another entity out of its way.

```lua
hl.on_blocked(function(pusher, other) end)
hl.on_post_blocked(function(pusher, other) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `pusher` | integer | Entity number of the moving object. |
| `other` | integer | Entity number of the other entity. |
