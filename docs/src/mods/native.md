# Plugins in C and Rust

Most mods are best written in Lua: a script cannot crash the server, and it reloads while
the server runs. Write a plugin in C or Rust when you need every bit of speed or a library
that Lua cannot reach. Such a plugin is part of the server process, so a mistake in it can
stop the server.

## A C plugin

`include/tinyhlds_plugin.h` is the whole interface, with a comment for each call.
`plugins/example-c/hello.c` is a small plugin that uses it:

```sh
plugins/example-c/build.sh myplugins     # makes myplugins/hello.so
cargo build --release -p tinyhlds --features dynplugins
./tinyhlds -game cstrike +ip 127.0.0.1 +map de_dust2 --plugins myplugins
```

Every `.so` in the folder is loaded at the start. The released Linux build has the
`dynplugins` feature on. C plugins work on Linux with glibc only.

## A Rust plugin

A Rust plugin is built into the server. `plugins/example-hello` is one, and the `plugins`
feature of the `tinyhlds` crate switches it on. Registering a handler takes one line:
`reg.pre_take_damage(priority, |ctx, ...| ...)`.

## Net hooks

The Net hooks are the server's own steps for a client: `connect_client`, the
five checks of a connect (`check_protocol`, `check_key_info`,
`check_ip_restrictions`, `check_user_info`, `finish_certificate_check`),
`client_connected`, `drop_client`, `handle_net_command`, `spawn_command`,
`send_serverinfo`, `send_resources`, `should_send_consistency_list`,
`check_consistency_response`, `file_response`, `file_check_command` and
`file_checks_done` (the checks of `filecheck.toml`), `write_voice_codec`, and
`server_frame` for each frame of the running server. Rust plugins register them with gs-mod's
`Registrar` (`pre_drop_client`, `post_drop_client` and so on), Lua scripts
as `hl.on_drop_client` and so on. C plugins cannot register them yet.

The engine's own calls are Net hooks too: `set_model`, `set_size`, `set_origin`,
`set_view`, `light_style`, `static_decal`, `emit_ambient_sound`, `decal_index`,
`model_index`, `model_frames`, `drop_to_floor`, `point_contents`,
`find_entity_by_string`, `find_entity_in_sphere`, `find_client_in_pvs`,
`reg_user_msg`, `info_key_value`, `set_serverinfo`, `set_client_key_value`,
`set_physics_key_value`, `physics_info_string`, `player_auth_id`,
`set_group_mask`, `set_client_maxspeed`, `set_client_listening`,
`voice_listening`, `allow_lag_compensation`, `can_skip_player`,
`check_visibility`, `add_to_full_pack`, `is_map_valid`, `alert_message`,
`game_description`, `sys_error`, `pm_find_texture_type` and the traces
(`trace_line`, `trace_hull`, `trace_model`, `trace_monster_hull`,
`trace_texture`). Lua binds the traces and the per-player view with
`hl.on_trace` and `hl.on_add_to_full_pack`.

A connect check that returns false refuses the client (in Lua, `return
hl.BLOCK, false`). A blocked `handle_net_command` also drops the rest of that
packet, because its bytes are not read. A blocked `drop_client` keeps the
client, except at a map shutdown, where the slot is freed with no goodbye. A
blocked `server_frame` reads no client and sends nothing; only the console
still runs, so keep a way to remove the handler.

## The static (musl) binary

A binary built for a `-musl` target is linked statically. Scripts run in it as in any
other build, with `hl.database`, `hl.http` and `hl.socket`. It cannot load a shared
library, so no C plugin: with `--plugins` each `.so` is skipped with `Dynamic loading
not supported`.

## Game data for C and Rust

`gamedata.toml` has one row for each value: its name, type, range, whether it
is read only, and what else a write does (move the entity, set its model, turn
a player's view). `set` works at once for an entity and fires no hook.

A C plugin calls `data_find`, `data_get` and `data_set` of `ThHost`, with the
`TH_DATA_*` number of a field. A Rust plugin uses `gs_hooks::gamedata::entity`,
which has a typed function for each field.

A write fails with an error and changes nothing when the name, type, range or
entity is wrong. The world cannot be written. A map brush keeps its solid and
movetype, only a player can take movetype 3 (walk), and a player's model is set
with `set_player_model`. A write of a player's `frags` also sends the score to
the scoreboard.

A C plugin uses `data_find`, `data_get` and `data_set` for players and weapons,
and `rules_find`, `rules_get` and `rules_set` with the `TH_RULE_*` numbers.

A write of player, weapon or rules data is taken at the queue point, with its
messages (money, score, team and so on), and it wins over a change the game made
in between. If the player or weapon is gone by then, nothing happens. A write
the game refuses (a team change) is an error line.
