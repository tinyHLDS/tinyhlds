<!-- Made by the test of crates/gs-script/src/reference.rs; do not edit. -->

# Connection events

A client connects, is checked, gets the files and settings, and speaks. How events work: [Events](../mods/events.md).

Each event has a form that runs before the step, `hl.on_NAME`, and one that runs after it, `hl.on_post_NAME`. Before the step you can change an argument with [`hl.set_arg`](events.md#set_arg), or return [`hl.BLOCK`](events.md#block) or [`hl.OVERRIDE`](events.md#override).

| Event | When |
| --- | --- |
| [`connect_client`](#on_connect_client) | The server handles a connect request from a client. |
| [`check_protocol`](#on_check_protocol) | The server checks a connecting client's protocol version. Answering false refuses the client. |
| [`check_key_info`](#on_check_key_info) | The server checks a connecting client's key data. Answering false refuses the client. |
| [`check_ip_restrictions`](#on_check_ip_restrictions) | The server checks whether a connecting address is allowed. Answering false refuses the client. |
| [`check_user_info`](#on_check_user_info) | The server checks a connecting client's settings string. Answering false refuses the client. |
| [`finish_certificate_check`](#on_finish_certificate_check) | The server finishes the identity check of a connecting client. Answering false refuses it. |
| [`client_connected`](#on_client_connected) | A client has been accepted by the server. |
| [`drop_client`](#on_drop_client) | The server removes a client. Blocking it keeps the client, except at map shutdown. |
| [`create_fake_client`](#on_create_fake_client) | A bot client is created. The answer is its number, or none. |
| [`notify_bot_connect`](#on_notify_bot_connect) | A spectator proxy (HLTV) takes its slot. The answer is not used. |
| [`spawn_command`](#on_spawn_command) | A client asks to spawn while it loads in. |
| [`handle_net_command`](#on_handle_net_command) | The server reads one command of a client's packet. Blocking it drops the rest. |
| [`validate_command`](#on_validate_command) | The server asks whether a console command may run. |
| [`execute_server_string_cmd`](#on_execute_server_string_cmd) | A command line is run. |
| [`preprocess_packet`](#on_preprocess_packet) | A network packet arrives. Answering false drops it. |
| [`send_serverinfo`](#on_send_serverinfo) | The server sends a client the information about itself and the map. |
| [`send_resources`](#on_send_resources) | The server sends a client the list of files to load. |
| [`write_full_client_update`](#on_write_full_client_update) | A player's information is sent to one client or to everyone. |
| [`should_send_consistency_list`](#on_should_send_consistency_list) | The server decides whether to ask a client about its checked files. |
| [`check_consistency_response`](#on_check_consistency_response) | A client reports a checked file. Answering true means it differs. |
| [`transfer_consistency_info`](#on_transfer_consistency_info) | The server marks the files that clients must check. The answer is their number. |
| [`file_response`](#on_file_response) | A client's file hash is received, for the file checks of filecheck.toml. |
| [`file_check_command`](#on_file_check_command) | A file check matched, and its command is queued. |
| [`file_checks_done`](#on_file_checks_done) | All file checks of a player are finished. |
| [`set_client_key_value`](#on_set_client_key_value) | A value in a client's settings is set. |
| [`set_physics_key_value`](#on_set_physics_key_value) | A value in a client's movement settings is set. |
| [`physics_info_string`](#on_physics_info_string) | The server reads all movement settings of a client. |
| [`info_key_value`](#on_info_key_value) | A value is read from a client's settings. |
| [`set_serverinfo`](#on_set_serverinfo) | A value in the server's public information is set. |
| [`set_client_maxspeed`](#on_set_client_maxspeed) | A player's maximum speed is set. |
| [`player_auth_id`](#on_player_auth_id) | The server asks for the ID string of a player, such as a Steam ID. |
| [`can_skip_player`](#on_can_skip_player) | The server asks whether a player predicts its own weapon. |
| [`write_voice_codec`](#on_write_voice_codec) | The voice setup is written for a spawning client. |
| [`set_client_listening`](#on_set_client_listening) | The game sets whether one player hears another's voice. |
| [`voice_listening`](#on_voice_listening) | The server asks whether a receiver gets a sender's voice right now. |
| [`allow_lag_compensation`](#on_allow_lag_compensation) | The server asks whether others are rewound for this player's command. |

## on_connect_client

The server handles a connect request from a client.

```lua
hl.on_connect_client(function() end)
hl.on_post_connect_client(function() end)
```

## on_check_protocol

The server checks a connecting client's protocol version. Answering false refuses the client.

```lua
hl.on_check_protocol(function(from, protocol) end)
hl.on_post_check_protocol(function(from, protocol, result) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `from` | string | Network address the client connects from. Cannot be changed. |
| `protocol` | integer | Protocol version number of the client. Cannot be changed. |

**Answer** (boolean): Whether the version is accepted.

## on_check_key_info

The server checks a connecting client's key data. Answering false refuses the client.

```lua
hl.on_check_key_info(function(from, protinfo) end)
hl.on_post_check_key_info(function(from, protinfo, result) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `from` | string | Network address the client connects from. Cannot be changed. |
| `protinfo` | string | The protocol data string of the client. Cannot be changed. |

**Answer** (boolean): Whether the data is accepted.

## on_check_ip_restrictions

The server checks whether a connecting address is allowed. Answering false refuses the client.

```lua
hl.on_check_ip_restrictions(function(from, auth) end)
hl.on_post_check_ip_restrictions(function(from, auth, result) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `from` | string | Network address the client connects from. Cannot be changed. |
| `auth` | integer | Number of the identity check type. Cannot be changed. |

**Answer** (boolean): Whether the address is allowed.

## on_check_user_info

The server checks a connecting client's settings string. Answering false refuses the client.

```lua
hl.on_check_user_info(function(from, userinfo, reconnect, reconnect_player, name) end)
hl.on_post_check_user_info(function(from, userinfo, reconnect, reconnect_player, name, result) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `from` | string | Network address the client connects from. Cannot be changed. |
| `userinfo` | string | The settings string of the client. Cannot be changed. |
| `reconnect` | boolean | Whether the client is reconnecting. Cannot be changed. |
| `reconnect_player` | integer? | Player number of the earlier connection, if any. Cannot be changed. |
| `name` | string | Name of the player. Cannot be changed. |

**Answer** (boolean): Whether the settings are accepted.

## on_finish_certificate_check

The server finishes the identity check of a connecting client. Answering false refuses it.

```lua
hl.on_finish_certificate_check(function(from, auth, certificate, userinfo) end)
hl.on_post_finish_certificate_check(function(from, auth, certificate, userinfo, result) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `from` | string | Network address the client connects from. Cannot be changed. |
| `auth` | integer | Number of the identity check type. Cannot be changed. |
| `certificate` | string | The identity certificate the client sent. Cannot be changed. |
| `userinfo` | string | The settings string of the client. Cannot be changed. |

**Answer** (boolean): Whether the client is accepted.

## on_client_connected

A client has been accepted by the server.

```lua
hl.on_client_connected(function(player) end)
hl.on_post_client_connected(function(player) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `player` | integer | Player number (slot), from 1. Cannot be changed. |

## on_drop_client

The server removes a client. Blocking it keeps the client, except at map shutdown.

```lua
hl.on_drop_client(function(player, crash, reason) end)
hl.on_post_drop_client(function(player, crash, reason) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `player` | integer | Player number (slot), from 1. Cannot be changed. |
| `crash` | boolean | Whether the client is dropped because of a connection fault. Cannot be changed. |
| `reason` | string | Text that says why. |

## on_create_fake_client

A bot client is created. The answer is its number, or none.

```lua
hl.on_create_fake_client(function(name) end)
hl.on_post_create_fake_client(function(name, result) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `name` | string | Name of the player. |

**Answer** (integer?): Entity number of the new bot, or none when no slot is free.

## on_notify_bot_connect

A spectator proxy (HLTV) takes its slot. The answer is not used.

```lua
hl.on_notify_bot_connect(function(player) end)
hl.on_post_notify_bot_connect(function(player, result) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `player` | integer | Player number (slot), from 1. Cannot be changed. |

**Answer** (boolean): The game answers false, and the answer is not used.

## on_spawn_command

A client asks to spawn while it loads in.

```lua
hl.on_spawn_command(function(player) end)
hl.on_post_spawn_command(function(player) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `player` | integer | Player number (slot), from 1. Cannot be changed. |

## on_handle_net_command

The server reads one command of a client's packet. Blocking it drops the rest.

```lua
hl.on_handle_net_command(function(player, opcode) end)
hl.on_post_handle_net_command(function(player, opcode) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `player` | integer | Player number (slot), from 1. Cannot be changed. |
| `opcode` | integer | Number of the client command. Cannot be changed. |

## on_validate_command

The server asks whether a console command may run.

```lua
hl.on_validate_command(function(command, source, client) end)
hl.on_post_validate_command(function(command, source, client, result) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `command` | string | The command line or command name. Cannot be changed. |
| `source` | integer | Where the command comes from, 0 client, 1 server. Cannot be changed. |
| `client` | integer | Player number of the client, or 0 for the server. Cannot be changed. |

**Answer** (boolean): Whether the command may run.

## on_execute_server_string_cmd

A command line is run.

```lua
hl.on_execute_server_string_cmd(function(command, source, client) end)
hl.on_post_execute_server_string_cmd(function(command, source, client) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `command` | string | The command line or command name. Cannot be changed. |
| `source` | integer | Where the command comes from, 0 client, 1 server. Cannot be changed. |
| `client` | integer | Player number of the client, or 0 for the server. Cannot be changed. |

## on_preprocess_packet

A network packet arrives. Answering false drops it.

```lua
hl.on_preprocess_packet(function(data, from) end)
hl.on_post_preprocess_packet(function(data, from, result) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `data` | string | Contents of the network packet. |
| `from` | string | Network address the client connects from. Cannot be changed. |

**Answer** (boolean): Whether the packet is processed.

## on_send_serverinfo

The server sends a client the information about itself and the map.

```lua
hl.on_send_serverinfo(function(player) end)
hl.on_post_send_serverinfo(function(player) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `player` | integer | Player number (slot), from 1. Cannot be changed. |

## on_send_resources

The server sends a client the list of files to load.

```lua
hl.on_send_resources(function(player) end)
hl.on_post_send_resources(function(player) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `player` | integer | Player number (slot), from 1. Cannot be changed. |

## on_write_full_client_update

A player's information is sent to one client or to everyone.

```lua
hl.on_write_full_client_update(function(player, info, receiver) end)
hl.on_post_write_full_client_update(function(player, info, receiver) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `player` | integer | Player number (slot), from 1. Cannot be changed. |
| `info` | string | The settings string of the player. |
| `receiver` | integer? | Player number of the client that gets it, or none for everyone. Cannot be changed. |

## on_should_send_consistency_list

The server decides whether to ask a client about its checked files.

```lua
hl.on_should_send_consistency_list(function(player, force) end)
hl.on_post_should_send_consistency_list(function(player, force, result) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `player` | integer | Player number (slot), from 1. Cannot be changed. |
| `force` | boolean | Whether the list is asked for anyway. Cannot be changed. |

**Answer** (boolean): Whether the client is asked about its files.

## on_check_consistency_response

A client reports a checked file. Answering true means it differs.

```lua
hl.on_check_consistency_response(function(player, resource, hash) end)
hl.on_post_check_consistency_response(function(player, resource, hash, result) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `player` | integer | Player number (slot), from 1. Cannot be changed. |
| `resource` | integer | Number of the checked file. Cannot be changed. |
| `hash` | integer | Number made from the file contents. |

**Answer** (boolean): True when the client's file differs.

## on_transfer_consistency_info

The server marks the files that clients must check. The answer is their number.

```lua
hl.on_transfer_consistency_info(function() end)
hl.on_post_transfer_consistency_info(function(result) end)
```

**Answer** (integer): Number of files to check.

## on_file_response

A client's file hash is received, for the file checks of filecheck.toml.

```lua
hl.on_file_response(function(player, file, hash) end)
hl.on_post_file_response(function(player, file, hash) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `player` | integer | Player number (slot), from 1. Cannot be changed. |
| `file` | string | Name of the checked file. |
| `hash` | integer | Number made from the file contents. |

## on_file_check_command

A file check matched, and its command is queued.

```lua
hl.on_file_check_command(function(player, file, hash, command) end)
hl.on_post_file_check_command(function(player, file, hash, command) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `player` | integer | Player number (slot), from 1. Cannot be changed. |
| `file` | string | Name of the checked file. Cannot be changed. |
| `hash` | integer | Number made from the file contents. |
| `command` | string | The command line or command name. |

## on_file_checks_done

All file checks of a player are finished.

```lua
hl.on_file_checks_done(function(player) end)
hl.on_post_file_checks_done(function(player) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `player` | integer | Player number (slot), from 1. Cannot be changed. |

## on_set_client_key_value

A value in a client's settings is set.

```lua
hl.on_set_client_key_value(function(client, key, value) end)
hl.on_post_set_client_key_value(function(client, key, value) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `client` | integer | Entity number of the client. Cannot be changed. |
| `key` | string | Name of the setting. |
| `value` | string | The value. |

## on_set_physics_key_value

A value in a client's movement settings is set.

```lua
hl.on_set_physics_key_value(function(client, key, value) end)
hl.on_post_set_physics_key_value(function(client, key, value) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `client` | integer | Entity number of the client. Cannot be changed. |
| `key` | string | Name of the setting. |
| `value` | string | The value. |

## on_physics_info_string

The server reads all movement settings of a client.

```lua
hl.on_physics_info_string(function(client) end)
hl.on_post_physics_info_string(function(client, result) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `client` | integer | Entity number of the client. Cannot be changed. |

**Answer** (string): The movement settings string.

## on_info_key_value

A value is read from a client's settings.

```lua
hl.on_info_key_value(function(client, key) end)
hl.on_post_info_key_value(function(client, key, result) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `client` | integer | Entity number of the client. Cannot be changed. |
| `key` | string | Name of the setting. |

**Answer** (string): The value of the setting.

## on_set_serverinfo

A value in the server's public information is set.

```lua
hl.on_set_serverinfo(function(key, value) end)
hl.on_post_set_serverinfo(function(key, value) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `key` | string | Name of the setting. |
| `value` | string | The value. |

## on_set_client_maxspeed

A player's maximum speed is set.

```lua
hl.on_set_client_maxspeed(function(ent, speed) end)
hl.on_post_set_client_maxspeed(function(ent, speed) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `ent` | integer | Entity number of the entity. Players use their slot number. Cannot be changed. |
| `speed` | number | Speed in units per second. |

## on_player_auth_id

The server asks for the ID string of a player, such as a Steam ID.

```lua
hl.on_player_auth_id(function(ent) end)
hl.on_post_player_auth_id(function(ent, result) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `ent` | integer | Entity number of the entity. Players use their slot number. Cannot be changed. |

**Answer** (string): The ID string of the player.

## on_can_skip_player

The server asks whether a player predicts its own weapon.

```lua
hl.on_can_skip_player(function(ent) end)
hl.on_post_can_skip_player(function(ent, result) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `ent` | integer | Entity number of the entity. Players use their slot number. Cannot be changed. |

**Answer** (boolean): Whether the player predicts its own weapon.

## on_write_voice_codec

The voice setup is written for a spawning client.

```lua
hl.on_write_voice_codec(function() end)
hl.on_post_write_voice_codec(function() end)
```

## on_set_client_listening

The game sets whether one player hears another's voice.

```lua
hl.on_set_client_listening(function(receiver, sender, listen) end)
hl.on_post_set_client_listening(function(receiver, sender, listen) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `receiver` | integer | Player number of the one who receives it. Cannot be changed. |
| `sender` | integer | Player number of the speaker. Cannot be changed. |
| `listen` | boolean | Whether the receiver hears the sender. |

## on_voice_listening

The server asks whether a receiver gets a sender's voice right now.

```lua
hl.on_voice_listening(function(receiver, sender, listen) end)
hl.on_post_voice_listening(function(receiver, sender, listen, result) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `receiver` | integer | Player number of the one who receives it. Cannot be changed. |
| `sender` | integer | Player number of the speaker. Cannot be changed. |
| `listen` | boolean | Whether the receiver hears the sender. |

**Answer** (boolean): Whether the receiver hears the sender.

## on_allow_lag_compensation

The server asks whether others are rewound for this player's command.

```lua
hl.on_allow_lag_compensation(function(player) end)
hl.on_post_allow_lag_compensation(function(player, result) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `player` | integer | Player number (slot), from 1. Cannot be changed. |

**Answer** (boolean): Whether others are rewound for this player.
