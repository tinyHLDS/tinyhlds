//! Writes the Lua API pages (docs/src/lua) and the editor types
//! (plugins/scripts/types/hl.d.lua) from the table files and `reference_docs.toml`, and
//! fails when a file in the repository is not current or a name has no text.
//! `TH_UPDATE_DOCS=1` rewrites them.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::fmt::Write;
use std::path::PathBuf;

use gs_hooks::actions::{Kind, ACTIONS};
use gs_hooks::gamedata::{self, Data};
use gs_mod::testutil::MockEngine;
use gs_mod::{HostConfig, PluginHost};

use crate::{api, bind, constants, msg, ScriptPlugin};

/// The `hl` names that no table file makes: name, arguments as Lua types them, what it
/// returns, and what it does. A test fails when `hl` has a name that no list has.
#[rustfmt::skip]
const HAND: &[(&str, &str, &str, &str)] = &[
    ("on_add_to_full_pack", "filter: table?, handler: fun(player: integer, ent: integer, state: table)", "", "What one player is about to be told about one object. Read and write the fields of state (origin, angles, modelindex, sequence, frame, skin, effects, scale, rendermode, renderamt, rendercolor, renderfx, solid and more); state.shown = false or returning hl.BLOCK hides it from this player, true shows one that the game left out. Only this player's copy changes. filter = {player=, ent=, class=} is checked before the handler runs; use it. Only while the script loads."),
    ("on_client_data", "filter: table?, handler: fun(player: integer, data: table)", "", "What a player is about to be told about itself: health, maxspeed, fov, view_ofs, punchangle, weapons, viewmodel and more. filter = {player=}. Only while the script loads."),
    ("on_create_baseline", "filter: table?, handler: fun(ent: integer, state: table)", "", "The baseline of an object, made as the map starts. filter = {ent=, class=}. Only while the script loads."),
    ("on_trace", "filter: table?, handler: fun(t: table)", "", "A trace was made, by the game or a script. t has kind, from, to, flags, hull, ignore and ent to read, and hit, fraction, pos, normal, dist, hitgroup, start_solid, all_solid, open and water to read and write. filter = {kind='line'|'hull'|'model'|'monster_hull', ent=, class=}: ent is the traced object or the one the trace ignores. A trace the handler makes itself does not come back to it. Only while the script loads."),
    ("set_object_box", "ent: integer, x1: number, y1: number, z1: number, x2: number, y2: number, z2: number", "", "The box around the origin that collision links use (absmin and absmax). The game may set it again for its own objects."),
    ("set_collide", "a: integer, b: integer, collide: boolean", "", "false lets two objects pass through each other, true makes them collide again. Forgotten when one is removed."),
    ("bone_position", "ent: integer, bone: integer", "number?, number?, number?", "Where a bone of the object's model is. nil when the model has no such bone."),
    ("attachment", "ent: integer, index: integer", "number?, number?, number?", "Where an attachment (0 to 3) of the object's model is. nil when it has none."),
    ("entities_in_pvs", "ent: integer", "integer[]", "The entities that could be seen from the object."),
    ("client_in_pvs", "ent: integer", "integer?", "A player who could see the object; the server looks at one player at a time."),
    ("change_yaw", "ent: integer", "", "Turns the object towards its ideal_yaw by at most yaw_speed."),
    ("change_pitch", "ent: integer", "", "Turns the object towards its idealpitch by at most pitch_speed."),
    ("move_to_origin", "ent: integer, x: number, y: number, z: number, dist: number, strafe: boolean?", "boolean", "One step of a monster towards a point. It must be on the ground, or fly or swim. strafe steps straight at the point and keeps the yaw."),
    ("trace_toss", "ent: integer, ignore: integer?", "table", "Where the object would first hit if thrown with its velocity and gravity, up to 10 seconds. The result of hl.trace, and velocity at that moment."),
    ("trace_texture", "ent: integer, from: number[], to: number[]", "string?", "The name of the texture of ent (0 is the world) that the line hits."),
    ("ambient_sound", "ent: integer, x: number, y: number, z: number, sample: string, volume: number?, attenuation: number?, flags: integer?, pitch: integer?", "", "A sound that stays at a place."),
    ("particle", "x: number, y: number, z: number, dx: number, dy: number, dz: number, color: integer, count: integer, player: integer?", "", "Particles at a place, for one player or everybody."),
    ("fade_volume", "player: integer, percent: integer, out_time: integer, hold: integer, in_time: integer", "", "Lowers the volume of a player's game by percent for a while; times are seconds."),
    ("make_static", "ent: integer", "", "Makes the object a fixed part of the map for players who join later, and removes it."),
    ("sound", "source: integer|number[], file: string, options: table?", "", "Plays a sound from an entity or at a place. Options: volume (0 to 1), pitch (100 is normal), attenuation (0.8 far, 2 close, 0 everywhere), channel (hl.CHANNEL), to (one player), and stop = true to end the sound."),
    ("weapons", "player: integer", "integer[]", "The weapons a player carries, in slot order."),
    ("weapon", "player: integer, class: string?", "integer?", "The weapon of this class that the player carries; without a class, the one in hand. nil for none."),
    ("model_index", "name: string", "integer?", "The number of a model or sprite that the map loaded, nil for another."),
    ("model_info", "ent: integer", "table", "What the model of an entity has: sequences and bones, by number from 0, and the counts controllers and hitboxes. A sequence has name, frames, fps and seconds. bones are names. Keep the result, it is made new on each call."),
    ("path", "from: integer|number[], to: integer|number[]", "table?, boolean|string", "A way to walk, from the map's navigation file: a list of points {x, y, z}, each with ladder ('up' or 'down'), crouch and jump where needed. The second value is false when it ends short of the goal. nil and the reason when there is none."),
    ("run", "fn: fun(...), ...: any", "hl.Task", "Runs fn as a task that can wait. The values after fn are its arguments."),
    ("wait", "seconds: number", "", "Inside hl.run: goes on after some seconds of game time. 0 is the next frame. A change of the map ends the task. A player may have left in the meantime, so check hl.valid or the userid."),
    ("await", "start: fun(done: fun(...))", "any", "Inside hl.run: calls start(done) and goes on when done is called. Gives what done was given, or nil and why when start returns that. For functions that answer later, such as hl.http and databases."),
    ("show_only", "ent: integer|userdata, who: integer|integer[]|string|function|nil", "", "Who is sent an object: a player, a list of players, a team ('t', 'ct' or 'spectator'), a function that gets a player and answers, or everybody for nil. It is decided at the call; call it again when a team changes. The object still blocks and is hit as before. A player who takes a free place does not see it."),
    ("ui", "", "", "Panels, the game's own HUD, marks in the world and screens with a mouse."),
    ("web", "", "", "Pages in the information window, with buttons that come back to the plugin."),
    ("fx", "", "", "Effects the players see. They cost the server almost nothing."),
    ("screen", "", "", "Effects on the screen of one player, or of everybody for 0."),
    ("BLOCK", "", "", "Return it from a before handler to stop the game's own step. When the step has an answer, return that after it, as in return hl.BLOCK, false."),
    ("OVERRIDE", "", "", "Return it, with a value, to let the step run but answer with your value."),
    ("on_class", "class: string, event: string, opts: table?, handler: fun(...)", "table", "Run handler for one event of the objects of one class only, such as hl.on_class('weapon_ak47', 'primary_attack', fn). The handler takes the arguments of the event's hl.on_<hook> and can block, replace and change them as there; opts {post=true} runs it after, with the answer last. The handle has stop() and start(). Events: see the guide. Only while the script loads."),
    ("on_player_event", "event: string, opts: table?, handler: fun(...)", "table", "hl.on_class for every player, bots too. Only while the script loads."),
    ("on_command", "name: string, handler: fun(player: integer, args: string): boolean?", "", "A client sends the command `name`. Return true when you handled it. Only while the script loads."),
    ("on_menu_select", "handler: fun(player: integer, key: integer)", "", "A player picks a slot of a menu this script showed with show_menu. Only while the script loads."),
    ("on_map_start", "handler: fun()", "", "A map starts. Only while the script loads."),
    ("set_arg", "name_or_index: string|integer, value: any", "", "Change an argument of the step, inside a before handler. A vector takes three numbers."),
    ("time", "", "number", "Game time in seconds."),
    ("real_time", "", "number", "Seconds since the server started."),
    ("host_frame_time", "", "number", "Seconds the last frame took."),
    ("max_clients", "", "integer", "The number of player slots."),
    ("classname", "ent: integer", "string", "The class of an entity, such as player."),
    ("origin", "ent: integer", "number, number, number", "Where an entity is."),
    ("say", "player: integer, text: string", "", "Chat text to one player."),
    ("log", "text: string", "", "A line in the server log."),
    ("plugin", "info: table", "", "What the plugin is: name, version, author, and needs, the plugins that load first. Only while the script loads."),
    ("config", "settings: table", "table", "Declares settings, each {default=, type=, min=, max=, choices=, help=}, and returns their values, from the plugin's, the map prefix's and the map's TOML files. Only while the script loads."),
    ("on_precache", "handler: fun()", "", "The map loads: precache here. Only while the script loads. Only for a plugin in addons/th."),
    ("on_plugin_end", "handler: fun()", "", "The plugin is unloaded or reloaded, or the server stops. Only while the script loads. Only for a plugin in addons/th."),
    ("on_plugin_pause", "handler: fun()", "", "The plugin is about to pause. Only while the script loads. Only for a plugin in addons/th."),
    ("on_plugin_unpause", "handler: fun()", "", "The plugin runs again. Only while the script loads. Only for a plugin in addons/th."),
    ("on_map_end", "handler: fun()", "", "The map is left. Only while the script loads. Only for a plugin in addons/th."),
    ("on_configs_loaded", "handler: fun()", "", "The server settings of the map are in place. It comes before on_map_start. Only while the script loads. Only for a plugin in addons/th."),
    ("on_config_changed", "handler: fun(key: string, new: any, old: any)", "", "A setting of hl.config has a new value. Only while the script loads. Only for a plugin in addons/th."),
    ("set_fail_state", "reason: string", "", "Stops this plugin with a reason, which the log and th plugins show."),
    ("precache_model", "path: string", "integer", "Precache a model. Only inside on_precache."),
    ("precache_sound", "path: string", "integer", "Precache a sound under sound/. Only inside on_precache."),
    ("precache_generic", "path: string", "integer", "Precache a file a client downloads. Only inside on_precache."),
    ("precache_event", "path: string", "integer", "Precache an event. Only inside on_precache."),
    ("server_print", "text: string", "", "A line on the server console."),
    ("log_message", "text: string", "", "A line in the game's server log."),
    ("log_error", "text: string", "", "An error line in the log."),
    ("log_file", "name: string, text: string", "", "A line in addons/th/logs/name.log. Only for a plugin in addons/th."),
    ("map_name", "", "string", "The map that runs or loads."),
    ("game_name", "", "string", "The game folder's name. Only for a plugin in addons/th."),
    ("is_map_valid", "name: string", "boolean", "Whether the map can be loaded."),
    ("map_cycle", "", "table[]", "The maps of mapcyclefile in order, as read at the map's start: map, and min and max players (0: none)."),
    ("change_level", "name: string", "", "Changes to another map."),
    ("get_localinfo", "key: string", "string", "A value of localinfo, empty when unset."),
    ("pause_plugin", "name: string", "", "Pauses a plugin at the next frame. Only for a plugin in addons/th."),
    ("unpause_plugin", "name: string", "", "Continues a paused plugin at the next frame. Only for a plugin in addons/th."),
    ("dir", "kind: string", "string", "A folder from the game folder: base, configs, data, custom, logs or plugin. Only for a plugin in addons/th."),
    ("read_toml", "name: string", "table?", "The table of configs/plugins/<plugin>/name.toml, or nil. Only for a plugin in addons/th."),
    ("model_data", "", "string", "The model file, inside a model-load handler."),
    ("field", "name: string", "integer", "The number of a data name, to keep for hot code."),
    ("get", "ent: integer, field: string|integer", "any", "Read a value of an entity, a player or a weapon. The game's own values, such as money, give an error for a player who is still joining: see state of hl.player_info."),
    ("set", "ent: integer, field: string|integer, ...: any", "", "Write a value. A vector takes three numbers."),
    ("rules_get", "name: string", "any", "Read a value of the game rules."),
    ("rules_set", "name: string, value: any", "", "Write a value of the game rules."),
    ("timer", "seconds: number, handler: fun(), again: boolean?", "integer", "Call handler after some seconds of game time, or again and again."),
    ("cancel_timer", "id: integer", "boolean", "Stop a timer. False when it had ended."),
    ("add_cvar_listener", "name: string, handler: fun(name: string, old: string, new: string)", "integer", "Call handler after a server setting changes."),
    ("remove_cvar_listener", "id: integer", "boolean", "Stop a cvar listener."),
    ("writer", "size: integer?, allow_overflow: boolean?", "hl.Writer", "A buffer that writes the bytes of engine messages."),
    ("reader", "bytes: string", "hl.Reader", "A buffer that reads the bytes of engine messages."),
    ("command", "spec: table", "", "Make a command: name, right, help, usage, places ({'console','chat','server'}), plain, args_min and run(player, args). Player 0 is the server console. A plugin of addons/th only."),
    ("commands", "place: string?", "table", "The commands of all plugins: name, right, help, usage and plugin."),
    ("reply", "player: integer, text: string", "", "Answer a command, in the player's console or on the server's."),
    ("find_target", "admin: integer, text: string, options: table?", "integer[]?, string?", "The players a text names: part of a name, #userid, a SteamID, or with multiple=true also @all, @t, @ct, @spec, @alive, @dead, @me. A text in the form of an address matches no name. Options: alive, dead, bots, ignore_immunity, quiet. nil and why when there is nobody."),
    ("rights", "player: integer", "string[]", "The rights of a player."),
    ("has_right", "player: integer, right: string", "boolean", "Whether the player has the right."),
    ("add_right", "player: integer, right: string", "", "Give a connected player a right until they leave."),
    ("remove_right", "player: integer, right: string", "", "Take a right from a connected player until they leave."),
    ("admins", "", "table[]", "The entries in force: steam_id, ip, player_name or tag, group, can, and password (true or false)."),
    ("add_admin", "entry: table", "", "Add an entry as in admins.toml, until the map's plugins are loaded again."),
    ("clear_admins", "", "", "Drop the entries a script added."),
    ("json", "", "", "JSON: decode(text) gives the value, or nil and where the text is wrong; encode(value, pretty) gives the text, or nil and where the value is wrong; valid(text); equals(a, b); array(t) marks a table as a list, so an empty one is written [] and not {}; null stands for a JSON null."),
    ("file", "", "", "Files in addons/th/data/<plugin>; configs: and scripting: paths read those folders. read, write, append, delete, rename, list, exists, size, time, mkdir, rmdir take a callback as the last argument while the game runs; open gives a handle at load time; pack and unpack make little endian numbers."),
    ("store", "name: string", "hl.Store", "Named values kept across restarts, shared by all plugins that use the name: get(key) gives the value and when it was last set; set(key, value, keep) (keep: never pruned; nil removes); touch, remove, prune(age in seconds), keys(start). Open it while the script loads."),
    ("database", "name: string", "hl.Database", "A database of configs/databases.toml. query(sql, values, done) and transaction(queries, done) return at once and call done(result, err) on a later frame; values are bound, never part of the text; escape(text) for text that has to be."),
    ("stats", "options: {key: string?, bots: boolean?, max_entries: integer?, keep_days: integer?, formula: (fun(stats: table): number)?}?", "hl.Stats", "Turns the statistics on and gives them. Call it while the script loads. key is steamid (default), name or ip; bots are left out unless bots is true."),
    ("set_admin_source", "list: table[]?, options: {with_file: boolean?}?", "", "Entries that take the place of admins.toml, such as from a database; with_file keeps the entries of the file too. nil gives the file back."),
    ("cvar", "spec: table", "table", "Make a server setting: name, default, min, max, help, protected. The result has get, number, bool and set. A value the setting has stays."),
    ("get_cvar", "name: string", "string?", "A setting as text, nil when there is none."),
    ("cvar_number", "name: string", "number", "A setting as a number."),
    ("cvar_bool", "name: string", "boolean", "A setting as yes or no."),
    ("set_cvar", "name: string, value: any", "boolean", "Write a setting. False when there is none."),
    ("cvar_exists", "name: string", "boolean", "Whether there is a setting of this name."),
    ("cvar_flags", "name: string", "integer?", "The flags of a setting."),
    ("set_cvar_flags", "name: string, flags: integer", "boolean", "Write the flags of a setting."),
    ("cvar_bounds", "name: string", "number?, number?", "The least and the most a setting holds."),
    ("set_cvar_bounds", "name: string, min: number?, max: number?", "boolean", "Hold a setting between two values; nil for no limit."),
    ("cvars", "plugin: string?", "table[]", "The settings plugins made: name, value, default, help, plugin, min, max."),
    ("query_cvar", "player: integer, name: string, handler: fun(player: integer, name: string, value: string?)", "boolean", "Ask a player's game for a setting. The value is text from the player, nil when they leave or do not answer."),
    ("server_command", "name: string, ...: any", "", "Queue a server command with these arguments."),
    ("server_exec", "", "", "Run the queued server commands now, where the server can."),
    ("client_command", "player: integer, name: string, ...: any", "", "Send a command to the player's game."),
    ("fake_command", "player: integer, name: string, ...: any", "boolean", "Run a command as if the player typed it."),
    ("player_info", "player: integer", "table?", "player, userid, name, steam_id, ip, port, ping, loss, time (seconds since the connect), bot, hltv, state ('connecting' or 'playing'), team ('t', 'ct' or 'spectator') and alive. nil for no client."),
    ("players", "filter: table?, into: table?", "integer[]", "The players in game. Filter: alive, team, bot, hltv, name, part (of a name), steam_id, ip, userid, and connecting=true for those still joining. With a list `into`, that one is written over and returned, and no new one is made."),
    ("user_info", "player: integer, key: string", "string", "A key of the client's setinfo."),
    ("set_user_info", "player: integer, key: string, value: string", "", "Set a key of a client's info. A key that starts with * cannot be set."),
    ("aim", "player: integer", "table?", "What the player looks at: entity (0 is the world), x, y, z, hitgroup and distance."),
    ("attacker", "player: integer", "integer?, integer?, integer?", "Who or what hurt the player last, the attacker's weapon and the hit group."),
    ("set_hit_zones", "attacker: integer, victim: integer, mask: integer?", "", "Which hit groups an attacker can hit on a victim, a bit each (1 generic, 2 head, 4 chest, 8 stomach, 16 and 32 arms, 64 and 128 legs). 0 stands for every player, nil takes the setting back."),
    ("hit_zones", "attacker: integer, victim: integer", "integer", "The bits set_hit_zones set."),
    ("set_silent_steps", "player: integer, silent: boolean", "", "The player's steps make no sound."),
    ("silent_steps", "player: integer", "boolean", "Whether the player's steps are silent."),
    ("set_listen", "receiver: integer, sender: integer, hears: boolean?", "", "Whether receiver hears sender's voice, whatever the game says. nil gives it back to the game."),
    ("listens", "receiver: integer, sender: integer", "boolean?", "What set_listen set."),
    ("ref", "ent: integer", "lightuserdata", "A handle of the object now in this slot. Every call takes it in place of the number, and fails once the object is gone."),
    ("valid", "ent: integer|lightuserdata", "boolean", "Whether the object is there. False for the handle of a removed one."),
    ("ent", "ent: integer|lightuserdata", "integer", "The entity number. An error for the handle of a removed object."),
    ("trace", "from: number[], to: number[], options: table?", "table", "A line or box trace, as the game makes it. Options: hull ('point', 'human', 'large', 'head'), ignore, monsters, glass, model, box."),
    ("last_trace", "", "table", "The result of the last trace, the game's or yours."),
    ("point_contents", "point: number[]", "integer", "What is at a point: -1 empty, -2 solid, -3 water, -4 slime, -5 lava, -6 sky."),
    ("visible", "ent: integer, target: integer|number[]", "boolean", "Whether the eyes of ent see the target."),
    ("find", "query: table", "integer[]", "The entities that fit all of class, targetname, target, model, owner, near with radius, box = {mins, maxs} and after, lowest number first."),
    ("each", "query: table", "fun(): integer?", "The entities of hl.find one by one; those removed on the way are left out."),
    ("entity_count", "", "integer, integer", "The entities in use and the most there can be."),
    ("walk_move", "ent: integer, yaw: number, dist: number", "boolean", "One step towards yaw, up and down stairs, never off a ledge. Not for players."),
    ("on_floor", "ent: integer", "boolean", "Whether all of its box stands on something."),
    ("drop_to_floor", "ent: integer", "integer", "Puts it on the floor: 1 done, 0 no floor within 256 units, -1 inside something solid."),
    ("global", "name: string", "any", "A variable of the engine: time, frametime, maxclients, maxentities, mapname, v_forward, deathmatch, coop or teamplay. Read only."),
    ("angle_vectors", "angles: number[]", "number[], number[], number[]", "Forward, right and up of the angles {pitch, yaw, roll}."),
    ("vector_angles", "direction: number[]", "number[]", "The angles of a direction."),
    ("length", "vector: number[]", "number", "The length of a vector."),
    ("distance", "a: integer|number[], b: integer|number[]", "number", "The distance between two points or entities."),
    ("velocity_by_aim", "ent: integer, speed: number", "number[]", "A velocity of this speed the way the entity looks."),
    ("in_view_cone", "ent: integer, target: integer|number[], flat: boolean?", "boolean", "Whether the target is within the field of view. flat looks only at the direction on the ground."),
    ("in_world", "ent: integer", "boolean", "Whether origin and speed are within the map's limits."),
    ("intersects", "a: integer, b: integer", "boolean", "Whether the boxes of two entities touch."),
    ("center", "ent: integer", "number[]", "The middle of an entity's box, also for brush entities."),
    ("trace_forward", "start: number[], angles: number[], give: number?, ignore: integer?", "table", "Rays from 36 units below start to 36 above: x, y and distance of the nearest hit, and the low and high offsets that are as near, within give (20)."),
    ("lookup_sequence", "ent: integer, label: string", "integer?, number?, number?", "The number, frame rate and ground speed of a model's sequence; nil when there is none."),
    ("set_controller", "ent: integer, index: integer, value: number", "", "Turns bone controller 0 to 3, or 4, the mouth."),
    ("model_bounds", "ent: integer, sequence: integer?", "number[], number[]", "Mins and maxs that the model file names."),
    ("decal_index", "name: string", "integer?", "The number of a decal, or nil."),
    ("attach_view", "player: integer, ent: integer?", "", "The player looks from ent; without it from their own eyes again."),
    ("light_style", "style: integer, pattern: string", "", "The light pattern of style 0 to 63 for everybody, letters a (dark) to z (bright)."),
    ("cmd", "player: integer", "table?", "The command whose on_cmd_start runs: buttons, impulse, forwardmove, sidemove, upmove, msec, viewangles. nil at any other time."),
    ("set_cmd", "player: integer, field: string, ...: number", "", "In on_cmd_start, changes a field of the command before the move runs on it; viewangles takes three numbers. msec cannot change."),
    ("set_view", "player: integer, view: string?", "", "The view of a player: 'third_person', 'upleft', 'top', or 'none' for their own eyes. A camera object follows the player."),
    ("set_lights", "pattern: string?, player: integer?", "", "The light of the map, letters a (dark) to z (bright), for one player or everybody. nil gives the map's own light."),
    ("crosshair", "player: integer, pitch: number, yaw: number", "", "Moves a player's crosshair by these degrees, -25 to 25."),
    ("decal", "x: number, y: number, z: number, name: string|integer, player: integer?", "", "Puts a decal on the world at a place, for one player or everybody."),
    ("create", "class: string, spec: table?", "integer", "Creates an object: keys, fields, model, size={mins, maxs}, origin, angles, velocity, and the callbacks of on_object."),
    ("on_object", "ent: integer, handlers: table?", "", "The functions touch(ent, other), think(ent), blocked(ent, other) and use(ent, activator, caller, use_type, value) of one object; hl.BLOCK stops the game's own. nil ends them; they end with the object."),
    ("set_speak", "player: integer, ...: string", "", "A player's voice: any of the words 'muted', 'all' (everybody hears them) and 'listen_all' (they hear everybody). No word gives it back to the game."),
    ("speak", "player: integer", "string ...", "The words that set_speak set."),
    ("set_no_knives", "on: boolean", "", "Players get no knife from now on."),
    ("no_knives", "", "boolean", "Whether set_no_knives is on."),
    ("thing", "ent: integer", "table?", "The values of a hostage (follow, id, next_use, last_use), an armoury item (item, count), a weapon box (weapon) or the planted bomb (explode_time, defuser). set_thing writes them."),
    ("weapon_info", "which: integer|string", "table?", "A weapon by number, class name or buy alias: id, name, alias, cost, class and slot."),
    ("find_by_owner", "classname: string, owner: integer", "integer?", "The first entity of a class that a player owns."),
    ("slap", "player: integer, damage: integer?, by: integer?", "boolean", "Push a player and take health; kills at 0. Logged. False for a dead player."),
    ("slay", "player: integer, by: integer?", "", "Kill a player and log it."),
    ("kick", "player: integer, reason: string?, by: integer?", "", "Drop a player and log it."),
    ("ban", "who: integer|string, options: table?", "boolean", "Ban a player, a SteamID or an address: minutes (0 for ever), reason, ip=true, by. Uses the server's ban lists and logs it."),
    ("language", "player: integer", "string", "The player's language: setinfo lang when there are texts for it, else th.toml's language, else en. 0 is the server."),
    ("languages", "", "string[]", "The codes there are texts for."),
    ("has_language", "code: string", "boolean", "Whether there are texts in this language."),
    ("has_phrase", "key: string, code: string?", "boolean", "Whether a phrase exists, in en when no code is given."),
    ("add_phrases", "code: string, texts: table", "", "Add phrases from the script, over those of the files."),
    ("t", "player: integer, key: string, ...: any", "string", "The phrase in the player's language. {1}, {2} take the further arguments, {name} the keys of one table. A missing phrase is the key."),
    ("say_t", "player: integer, key: string, ...: any", "", "A chat line from a phrase, each in the receiver's language. 0 is everybody."),
    ("center_t", "player: integer, key: string, ...: any", "", "As say_t, in the middle of the screen."),
    ("clock", "", "integer", "The wall clock in seconds since 1970."),
    ("date", "format: string?, time: integer?", "string", "A time as text in the server's time zone, with the % parts of strftime."),
    ("mktime", "parts: table", "integer?", "The seconds of a local time: year, month, day, hour, min, sec."),
    ("parse_time", "text: string, format: string?", "integer?", "Read a time written with %Y %m %d %H %M %S."),
    ("time_left", "", "number?", "Seconds until mp_timelimit ends the map; nil without a limit."),
    ("time_length", "seconds: number, player: integer?", "string", "A length of time in words."),
    ("every", "spec: table", "table", "A timer: delay, run(timer), and name, count, player (stops when they leave), until_map_end, before_map_end (runs when this much time is left), after_map_start (runs this long after the start). Without count it repeats."),
    ("find_timer", "name: string", "table?", "The first running timer of a name."),
    ("stop_timer", "timer: string|table", "integer", "Stop timers by name or handle; how many there were."),
    ("change_timer", "timer: string|table, delay: number", "integer", "Give timers a new delay."),
    ("DEFAULT", "", "", "The byte that makes chat text normal."),
    ("TEAM", "", "", "The byte that gives chat text a team's color."),
    ("GREEN", "", "", "The byte that makes chat text green."),
    ("chat_color", "player: integer, text: string, color: string?", "", "A chat line with color bytes; color 'red', 'blue' or 'grey' is what hl.TEAM shows. 0 is everybody."),
    ("hud", "player: integer, text: string, options: table?", "", "Text on the screen: x, y (0 to 1, -1 centres), color, color2, effect, fxtime, hold, fadein, fadeout, channel 1 to 4 or slot (a name plugins share), big=true for director text. 0 is everybody."),
    ("clear_hud", "player: integer, slot: string|integer", "", "Remove the text of a slot or channel."),
    ("motd", "player: integer, text: string, title: string?", "", "The window of the message of the day, with up to 1536 bytes."),
    ("send_message", "player: integer, name: string, data: string|table?, opts: {listen: boolean?, reach: string?, origin: number[]?}?", "boolean", "Send a user message the game registered, as its bytes or as a list of its values; 0 is everybody. A wrong size or type is an error. listen = true lets a send inside a listener reach the listeners, and false keeps any send from listeners and blocks. reach: unreliable (one player), broadcast, or pvs and pas around origin."),
    ("on_message", "name_or_id: string|integer, opts: table|function, handler: fun(msg: table)?", "table", "Listen to a message to players. Options: player, alive, dead, bots, once, where={[position]=value or function}, after, block. msg has name, id, dest, player, entity, origin and args(), get(i), set(i, value), type(i), count(), stop(). Returns a handle with stop() and start()."),
    ("block_message", "name_or_id: string|integer, mode: string?", "", "Block a message: 'once', 'always', or nil to let it through again."),
    ("message_blocked", "name_or_id: string|integer", "string?", "'once' or 'always' when this plugin blocks the message."),
    ("message_id", "name: string", "integer?", "The number of a message. The game's are there from the map start."),
    ("message_name", "id: integer", "string?", "The name of a message."),
    ("on_log", "opts: table|function, handler: fun(line: table)?", "table", "Listen to the game log. Options: match, count, where={[position]=value or function}, once, block. line has text, args, quoted, players and stop(). Returns a handle with stop() and start()."),
    ("parse_log_player", "text: string", "table?", "The name, userid, auth, team and player of a \"name<userid><auth><team>\" of a log line."),
    ("death_message", "killer: integer, victim: integer, headshot: boolean?, weapon: string?", "", "A line in the kill list of everybody."),
    ("show_activity", "admin: integer, text: string, ...: any", "", "Tell everybody what an admin did, as a phrase key or text. The setting th_show_activity, else th.toml show_activity: 'name', 'anonymous' or 'off'."),
    ("log_admin", "admin: integer, what: string, ...: any", "", "A line of the admin log: who, then what. Each value is cleaned of quotes and control bytes."),
    ("identity", "player: integer", "table?", "Who a player is: kind (as identity.toml names it, 'steam' or 'hltv' without that file), protocol (47 or 48) and confirmed (Steam approved the id). Never trust an id for anything that matters unless confirmed is true. nil for a bot and for no client. Example: local who = hl.identity(p); if who and who.confirmed then end"),
    ("userid", "player: integer", "integer?", "The userid of who has this number now; nil when nobody has it. Cheaper than hl.player_info."),
    ("cvar_secrecy", "name: string", "string?", "Whether a setting is safe to show and change: \"secret\" for a password, a key or one that names a file, folder or download place (ask the highest right, never show it), \"rights\" for one that decides who has rights, else nil."),
    ("menu", "spec: table", "table", "A menu: title, items ({text= (a string, or a function(player, item) asked only when its page is shown), right=, enabled=, hide=, on_select=, ...} or {blank=true} or {label=}), on_select(player, item, index, menu), on_close(player, reason, menu), exit, page_size, hide. It has show(player, seconds?, page?), close(player) and add(item). Reasons: exit, replaced, dead, left, timeout, closed, map, gone."),
    ("menu_open", "player: integer", "table?, integer?", "The menu of this plugin the player has open, and its page."),
    ("player_menu", "spec: table", "table", "A menu of players: title, players (a filter of hl.players), on_select(player, target, menu), on_close."),
    ("regex", "pattern: string, flags: string?", "hl.Regex?, string?", "A compiled pattern of the Rust regex form (no look-around, no back references). flags: i, m, s, x, U. nil and why when the pattern is wrong or too large."),
    ("regex_escape", "text: string", "string", "The text with every character that means something in a pattern escaped."),
    ("upper", "text: string", "string", "The text in capitals, in every alphabet."),
    ("lower", "text: string", "string", "The text in small letters, in every alphabet."),
    ("title", "text: string", "string", "Each word with a capital first letter and small ones after it."),
    ("utf8_len", "text: string", "integer", "How many characters the text has."),
    ("utf8_sub", "text: string, first: integer, last: integer?", "string", "The characters first to last, counted as string.sub counts bytes."),
    ("utf8_cut", "text: string, bytes: integer", "string", "The longest start of the text that is at most bytes long and ends on a whole character."),
    ("is_text", "text: string, class: string", "boolean", "Whether every character is of the class: letter, upper, lower, digit, alnum, space, punct, symbol or control."),
    ("hash", "kind: string, text: string", "string", "The md5, sha1, sha256, crc32, sha3_224 to sha3_512 or keccak_224 to keccak_512 of the text, in hexadecimal. md5 and sha1 are not safe for passwords or signatures."),
    ("hash_file", "kind: string, path: string, done: fun(hash: string?, err: string?)?", "string?, string?", "The hash of a file, with paths as hl.file takes them. Without done it works only while the script loads."),
    ("geo", "who: integer|string, language: string?", "table?", "Where a player or address is, from a .mmdb file in addons/th/data: code, code3, country, continent_code, continent, region_code, region, city, time_zone, latitude, longitude. Names in the player's language where the file has it. nil without a file or an entry."),
    ("geo_distance", "a: table|integer|string, b: table|integer|string", "number?", "Kilometres between two places (players, addresses or results of hl.geo)."),
    ("socket", "spec: {type: string?, host: string, port: integer, timeout: number?, on_connect: fun(s: hl.Socket)?, on_data: fun(s: hl.Socket, bytes: string)?, on_close: fun(s: hl.Socket, err: string?)?}", "hl.Socket?, string?", "A tcp or udp connection, without waiting. Off unless the owner sets network for the plugin in plugins.toml."),
    ("http", "", "", "Web requests that do not hold up the game. done(response, err) gets a table with status, headers and body. The plugin's network setting must allow the host."),
    ("provide", "name: string, functions: table<string, function>", "", "Offer a library that other plugins call. Only while the script loads."),
    ("use", "name: string, options: {optional: boolean?}?", "table?, string?", "The library of another plugin. Its functions take and give plain values: numbers, texts, booleans, tables of them and handles."),
    ("event", "name: string, options: {stop: boolean?}?", "hl.Event", "An event of the plugins' own, to fire. With stop, a listener may end it."),
    ("on_event", "name: string, handler: fun(...): any, options: {priority: number?}?", "", "Hear an event of plugins; higher priority first. Return a value to answer, or hl.BLOCK, value to stop it. Only while the script loads."),
    ("shared", "", "", "Values all plugins see, by name: hl.shared.name = value, nil removes. They are copied when set and when read."),
    ("caller", "", "string?", "In a function of hl.provide or a listener of hl.on_event: the plugin that called or fired; nil elsewhere."),
    ("plugins", "", "table[]", "The plugins of addons/th: name, title, version, author, status (running, paused or failed), provides, error."),
    ("plugin_info", "name: string", "table?", "The entry of hl.plugins() of one plugin."),
];

/// One row of `hooks.toml`.
struct Hook {
    args: Vec<(String, String)>,
    fixed: Vec<String>,
    ret: Option<String>,
}

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn hooks_toml() -> HashMap<(String, String), Hook> {
    let text = std::fs::read_to_string(root().join("hooks.toml")).expect("hooks.toml");
    let doc: toml::Table = toml::from_str(&text).expect("hooks.toml");
    let word = |v: &toml::Value| v.as_str().expect("a string").to_string();
    let list = |v: Option<&toml::Value>| v.and_then(|v| v.as_array()).cloned().unwrap_or_default();
    list(doc.get("hook"))
        .iter()
        .map(|h| {
            let args = list(h.get("args"));
            let hook = Hook {
                args: args.iter().map(|a| (word(&a[0]), word(&a[1]))).collect(),
                fixed: list(h.get("fixed")).iter().map(word).collect(),
                ret: h.get("ret").map(word),
            };
            ((word(&h["owner"]), word(&h["method"])), hook)
        })
        .collect()
}

/// The Lua type of a Rust type of the hook table.
fn lua_type(ty: &str) -> &'static str {
    match ty.trim_start_matches("Option<").trim_end_matches('>') {
        "u16" | "u8" | "u32" | "i32" => "integer",
        "f32" => "number",
        "bool" => "boolean",
        "&str" | "&[u8]" | "String" | "std::sync::Arc<str" => "string",
        other => panic!("no Lua type for {other}"),
    }
}

fn is_vector(ty: &str) -> bool {
    ty.contains("f32; 3") || ty.contains("f32 ; 3")
}

/// What a step answers, as Lua values: names and types. A vector is three numbers.
fn answer(hook: &Hook) -> Vec<(String, String)> {
    let Some(ty) = hook.ret.as_deref().filter(|r| *r != "()") else {
        return Vec::new();
    };
    let nil = if ty.starts_with("Option<") { "?" } else { "" };
    if is_vector(ty) {
        let axis = |a| (format!("result_{a}"), format!("number{nil}"));
        return ["x", "y", "z"].map(axis).to_vec();
    }
    vec![("result".to_string(), format!("{}{nil}", lua_type(ty)))]
}

/// The names and types of what a handler gets for the arguments of a hook.
fn params(name: &str, hook: &Hook) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for (arg, ty) in &hook.args {
        // A whole model file is not passed: hl.model_data reads it.
        if matches!(name, "load_brush_model" | "load_studio_model") && arg == "data" {
            continue;
        }
        let nil = if ty.starts_with("Option<") { "?" } else { "" };
        if is_vector(ty) {
            for axis in ["x", "y", "z"] {
                out.push((format!("{arg}_{axis}"), format!("number{nil}")));
            }
        } else {
            out.push((arg.clone(), format!("{}{nil}", lua_type(ty))));
        }
    }
    out
}

/// A hook of the original: its name, its arguments with their types, and its table row.
type Listed = (&'static str, Vec<(String, String)>, Hook);

/// The hooks of `hl`.
fn hooks() -> Vec<Listed> {
    let mut table = hooks_toml();
    let groups = [
        ("GameDll", bind::GAME),
        ("Combat", bind::COMBAT),
        ("Movement", bind::MOVEMENT),
        ("Net", bind::NET),
    ];
    let mut out = Vec::new();
    for (owner, list) in groups {
        for b in list.iter().filter(|b| !b.post) {
            let hook = table
                .remove(&(owner.to_string(), b.hook.to_string()))
                .unwrap_or_else(|| panic!("hooks.toml has no {owner}.{}", b.hook));
            out.push((b.lua, params(b.hook, &hook), hook));
        }
    }
    out
}

/// `reference_docs.toml`: the text of every hook, argument, answer, action and value.
struct Docs {
    doc: toml::Table,
    used: RefCell<HashSet<(String, String)>>,
}

impl Docs {
    fn read() -> Self {
        let doc = toml::from_str(include_str!("reference_docs.toml")).expect("the texts");
        Self {
            doc,
            used: RefCell::default(),
        }
    }

    fn find(&self, table: &str, name: &str) -> Option<&str> {
        let text = self.doc[table].get(name)?.as_str()?;
        let key = (table.to_string(), name.to_string());
        self.used.borrow_mut().insert(key);
        Some(text)
    }

    fn text(&self, table: &str, name: &str) -> &str {
        self.find(table, name)
            .unwrap_or_else(|| panic!("reference_docs.toml: [{table}] has no {name}"))
    }

    /// The text of an argument: its own for this hook or action, else that of the name.
    fn arg(&self, of: &str, arg: &str) -> &str {
        self.find("arg", &format!("{of}.{arg}"))
            .unwrap_or_else(|| self.text("arg", arg))
    }

    /// The type and the text of what an action answers.
    fn action_answer(&self, name: &str) -> Option<(&str, &str)> {
        let (ty, _) = self.doc["returns"].get(name)?.as_str()?.split_once(": ")?;
        matches!(ty, "integer" | "string")
            .then(|| (ty, &self.text("returns", name)[ty.len() + 2..]))
    }

    /// The pages of one kind: `topic` for functions, `events` for events.
    fn topics(&self, kind: &str) -> Vec<Topic<'_>> {
        let words = |t: &'_ toml::Value, key: &str| -> Vec<String> {
            let list = t.get(key).and_then(|v| v.as_array());
            let list = list.into_iter().flatten().filter_map(|v| v.as_str());
            list.map(str::to_string).collect()
        };
        let list = self.doc[kind].as_array().expect("topics");
        list.iter()
            .map(|t| Topic {
                file: t["file"].as_str().expect("a file"),
                title: t["title"].as_str().expect("a title"),
                intro: t["intro"].as_str().expect("an intro"),
                names: words(t, "names"),
                tables: words(t, "tables"),
            })
            .collect()
    }
}

/// A page of functions.
struct Topic<'a> {
    file: &'a str,
    title: &'a str,
    intro: &'a str,
    /// A short script that uses the page.
    names: Vec<String>,
    /// The tables and classes of [`SUB`] on this page.
    tables: Vec<String>,
}

/// The actions a script calls: a function of `HAND` with the same name hides an action.
fn actions() -> impl Iterator<Item = &'static (&'static str, &'static [(&'static str, Kind)])> {
    let hidden = |name: &str| HAND.iter().any(|h| h.0 == name);
    ACTIONS.iter().filter(move |a| !hidden(a.0))
}

/// The name of an argument without the axis of a vector, and the axis.
fn base(arg: &str, ty: &str) -> (String, &'static str) {
    if ty.starts_with("number") {
        for (end, axis) in [("_x", "x"), ("_y", "y"), ("_z", "z")] {
            if let Some(name) = arg.strip_suffix(end) {
                return (name.to_string(), axis);
            }
        }
    }
    (arg.to_string(), "")
}

fn action_args(args: &[(&str, Kind)]) -> Vec<(String, &'static str)> {
    let mut out = Vec::new();
    for (name, kind) in args {
        let ty = match kind {
            Kind::Player | Kind::Ent | Kind::AnyEnt | Kind::Int => "integer",
            Kind::Bool => "boolean",
            Kind::Num => "number",
            Kind::Text => "string",
            Kind::Vec3 => {
                for axis in ["x", "y", "z"] {
                    out.push((format!("{name}_{axis}"), "number"));
                }
                continue;
            }
        };
        out.push((name.to_string(), ty));
    }
    out
}

fn typed(args: &[(String, impl std::fmt::Display)]) -> String {
    let list: Vec<_> = args.iter().map(|(n, t)| format!("{n}: {t}")).collect();
    list.join(", ")
}

fn data_type(kind: gamedata::Kind) -> &'static str {
    match kind {
        gamedata::Kind::Num => "number",
        gamedata::Kind::Int => "integer",
        gamedata::Kind::Vec3 => "vector",
        gamedata::Kind::Text => "text",
        gamedata::Kind::Ent => "entity",
    }
}

/// The functions of `hl.json` and `hl.file`, and the methods of what `hl.file.open`,
/// `hl.store` and `hl.database` give: (owner, name, args, ret, doc).
const SUB: &[(&str, &str, &str, &str, &str)] = &[
    ("ui", "panel", "spec: table", "Panel", "Lines of text on the screen, sent only when they change. In spec: lines, x and y (0 to 1, -1 centres), color, hidden=true, and name (the slot of hl.hud). A line is a text, or a table: name, kind, label, and value for the start. Kinds: 'text'; 'number' (format, as of string.format); 'bar' (max (100), width (20), full ('|'), empty ('.'), show=true adds the number); 'time' (seconds to count down, or up with up=true); 'list' (limit (8)). A player has room for four texts at the same time, those of hl.hud and of other plugins included. Bots get none."),
    ("Panel", "set", "player: integer, line: string, value: any", "", "Changes a line for one player, or for everybody with 0, which also takes back what was set for single players. false hides the line; nil gives a player the value of everybody again."),
    ("Panel", "show", "player: integer?", "", "Shows the panel to one player, or to everybody."),
    ("Panel", "hide", "player: integer?", "", "Hides the panel from one player, or from everybody."),
    ("Panel", "color", "player: integer, color: number[]?", "", "Another color for one player, or for everybody with 0."),
    ("Panel", "remove", "", "", "Ends the panel."),
    ("ui", "timer", "player: integer, seconds: number", "", "The round clock counts down from these seconds. 0 is everybody."),
    ("ui", "money", "player: integer, amount: number, flash: boolean?", "", "The money on the screen, without a change of what the player has."),
    ("ui", "score", "player: integer, options: table?", "", "The row of a player on the scoreboard: frags, deaths, team ('t', 'ct' or 'spectator'), and the signs dead, bomb and vip. What you leave out is as in the game. to is the one player who sees it."),
    ("ui", "team_score", "team: string, score: integer, to: integer?", "", "The points of 't' or 'ct' on the scoreboard."),
    ("ui", "objective", "player: integer, icon: string?, options: table?", "", "The icon beside the round clock, by its name in sprites/hud.txt, such as 'bombticking'. Options: alpha (255) and flash, the seconds between two flashes. Without an icon it goes."),
    ("ui", "status", "player: integer, text: string", "", "The line at the bottom left, where the game shows whom you aim at."),
    ("ui", "hide", "player: integer, parts: string|string[]", "", "Hides parts of the HUD until the map ends: 'weapons' (with the ammo), 'flashlight', 'health' (with the armor), 'timer', 'money' and 'crosshair'. Each call names all that is hidden; an empty list shows everything."),
    ("ui", "marker", "spec: table", "Marker", "A sprite or a model in the world that only some players see. In spec: at ({x, y, z}, or an object to follow), sprite or model, to (as in hl.show_only; a function is asked again all the time), height (45 above an object), scale, alpha (255), frame, color, mode ('additive', 'solid' or 'glow'), through_walls=true, and with that same_size=true, which keeps its size on the screen. Above a dead player it waits. It ends with the object or the map. At most 256 for a plugin; through_walls takes one for each player who sees it."),
    ("Marker", "move", "at: number[]|integer|userdata", "", "To another place or object."),
    ("Marker", "show_to", "who: integer|integer[]|string|function|nil", "", "Other players see it, as in hl.show_only."),
    ("Marker", "set", "name: string, value: any", "", "Changes color, scale, alpha, frame or height."),
    ("Marker", "is_valid", "", "boolean", "False once it was removed or what it followed is gone."),
    ("Marker", "remove", "", "", "Takes it away."),
    ("ui", "screen", "spec: table", "Screen", "Models or sprites to choose from with the mouse. In spec: items, title, on_select(player, item, index, screen), on_close(player, reason, screen), seconds (closes by itself), stay=true (a choice does not close it), color (of what the mouse is on), cursor (a sprite), cursor_scale (0.1), and camera = {origin=, angles=}. Without a camera it looks from the player to where there is room. An item: model or sprite, text (shown below when the mouse is on it), x and y (-1 to 1 of the screen; side by side without them), distance (100), width and height (the part that takes the click), angles, sequence, skin, body, scale, stay, on_select(player, item, index, screen), and what you add yourself. The reasons: 'exit' (the second mouse button), 'closed', 'replace', 'dead', 'time' and 'gone'."),
    ("Screen", "show", "player: integer", "boolean", "Opens it for a player, who stands still and cannot shoot until it closes, but can be hurt. False for a bot."),
    ("Screen", "close", "player: integer", "", "Closes it for a player."),
    ("Screen", "is_open", "player: integer", "boolean", "Whether the player is at this screen."),
    ("fx", "beam", "from: integer|number[], to: integer|number[], options: table?", "", "A beam between two places. At an entity it follows the entity. Options: color, sprite, life, width (2), noise (0 to 255, a shaking line), speed (moves the sprite along), brightness."),
    ("fx", "ring", "at: integer|number[], radius: number, options: table?", "", "A ring that grows to this radius. Options: shape ('cylinder', 'disk' or 'torus'), color, sprite, life, width (16, its height), noise, speed, brightness."),
    ("fx", "trail", "ent: integer, options: table?", "", "A tail behind a moving entity. Options: color, sprite, life (how long the tail is, in seconds), width (4), brightness."),
    ("fx", "stop_beams", "ent: integer, options: table?", "", "Ends the beams and the trail of an entity."),
    ("fx", "explosion", "at: integer|number[], options: table?", "", "An explosion, without damage. Options: sprite, scale (2.5), fps (15), and light, sound and particles, which false turns off."),
    ("fx", "sprite", "at: integer|number[], options: table?", "", "Plays a sprite once. Options: sprite, scale, brightness."),
    ("fx", "glow", "at: integer|number[], options: table?", "", "A sprite that fades away. Options: sprite, life, scale, brightness."),
    ("fx", "smoke", "at: integer|number[], options: table?", "", "A puff of smoke that rises. Options: sprite, scale (2), fps (10)."),
    ("fx", "fire", "at: integer|number[], options: table?", "", "Flames over an area. Options: sprite, radius (60), count (10), life (2)."),
    ("fx", "light", "at: integer|number[], options: table?", "", "Lights up the place. Options: color, radius (200), life, decay (units the radius loses each second)."),
    ("fx", "sparks", "at: integer|number[], options: table?", "", "Sparks."),
    ("fx", "gunshot", "at: integer|number[], options: table?", "", "Dust and the sound of a bullet that hits a wall."),
    ("fx", "ricochet", "at: integer|number[], options: table?", "", "The flash and the sound of a bullet that bounces off. Options: scale."),
    ("fx", "teleport", "at: integer|number[], options: table?", "", "The splash of a teleport."),
    ("fx", "blood", "at: integer|number[], options: table?", "", "Blood. Options: scale (10), palette (247, red)."),
    ("fx", "tracer", "from: integer|number[], to: integer|number[], options: table?", "", "The streak of a bullet."),
    ("fx", "burst", "at: integer|number[], options: table?", "", "Particles that fly apart. Options: radius (50), life, palette (250)."),
    ("fx", "implosion", "at: integer|number[], options: table?", "", "Streaks that fly to the place. Options: radius (100), count (40), life (0.5)."),
    ("fx", "fountain", "from: integer|number[], to: integer|number[], options: table?", "", "Sprites thrown from one place towards another. Options: sprite, count (10), life, scale (0.5), speed (100), spread (50)."),
    ("fx", "line", "from: integer|number[], to: integer|number[], options: table?", "", "A dotted line. Good for showing an area while you build. Options: color, life."),
    ("fx", "box", "mins: integer|number[], maxs: integer|number[], options: table?", "", "A dotted box between two corners. Options: color, life."),
    ("fx", "break_model", "at: integer|number[], model: string, options: table?", "", "Pieces of a model that fall. Options: count (10), life (2.5), material ('glass', 'metal', 'flesh', 'wood' or 'concrete', for the sound), size, velocity, spread (100)."),
    ("fx", "throw_model", "at: integer|number[], model: string, options: table?", "", "One model that flies and falls. Options: velocity, yaw, life (2.5)."),
    ("fx", "icon", "player: integer, sprite: string, options: table?", "", "A sprite above a player's head. Options: life (2), height (35)."),
    ("fx", "stop_icons", "player: integer, options: table?", "", "Takes away the sprites above a player's head."),
    ("fx", "raw", "bytes: string, options: table?", "", "Any other effect, as the bytes of its message. See hl.file.pack. Options: at, a place: only those who could see it get it."),
    ("screen", "fade", "player: integer, options: table?", "", "Colors the screen and clears it again. Options: color (black), alpha (255), seconds (1, how long the change takes), hold (0), out = true to go from clear to the color, stay = true to keep it until the next fade."),
    ("screen", "shake", "player: integer, options: table?", "", "Shakes the screen. Options: strength (4, at most 7.9), seconds (1, at most 7.9), speed (40)."),
    ("screen", "progress", "player: integer, seconds: integer?", "", "The bar that fills, as while defusing. 0 or nothing takes it away."),
    ("screen", "icon", "player: integer, name: string, options: table|false?", "", "An icon at the left of the screen, such as 'dmg_heat', 'dmg_cold', 'buyzone' or 'c4'. Options: color, flash = true. false takes it away."),
    ("Task", "stop", "", "", "Ends the task at its current wait."),
    (
        "Stats",
        "get",
        "player: integer, scope: string?, weapon: integer?",
        "table?",
        "The numbers of a player: scope life, round (default), map or rank; weapon 0 or nil is all. Fields: kills, deaths, headshots, team_kills, shots, hits, damage, plants, explosions, defuse_attempts, defuses, body.",
    ),
    (
        "Stats",
        "victim",
        "player: integer, victim: integer?",
        "table?",
        "What the player did to one victim this life (0: all); weapon is that of a kill, else 0.",
    ),
    (
        "Stats",
        "attacker",
        "player: integer, attacker: integer?",
        "table?",
        "What one attacker did to the player this life (0: all); weapon is that of a kill, else 0.",
    ),
    (
        "Stats",
        "reset",
        "player: integer",
        "",
        "Forgets the numbers of the player's life, round and map; saved records stay.",
    ),
    (
        "Stats",
        "rank",
        "player: integer",
        "{place: integer, name: string, id: string, score: number, stats: table}?",
        "The player's place among the saved records.",
    ),
    (
        "Stats",
        "top",
        "count: integer?, from: integer?",
        "table[]",
        "The best records from a place on; 15 from place 1 by default.",
    ),
    (
        "Stats",
        "ranked",
        "",
        "integer",
        "How many records are saved.",
    ),
    (
        "Stats",
        "clear_ranks",
        "",
        "",
        "Removes every saved record.",
    ),
    (
        "Stats",
        "on",
        "event: string, handler: function",
        "",
        "damage(attacker, victim, damage, weapon, hitplace, team_attack), death(killer, victim, weapon, hitplace, team_kill), grenade(player, entity, weapon), planting(player), planted(player), exploded(planter, defuser), defusing(player), defused(player).",
    ),
    (
        "Stats",
        "custom_weapon",
        "name: string, options: {melee: boolean?, log_name: string?}?",
        "integer?",
        "A weapon of the script's own, from number 33 on; the same name gives the same number; nil when there is no room.",
    ),
    (
        "Stats",
        "weapon_shot",
        "weapon: integer, player: integer",
        "",
        "Counts a shot of a script's weapon.",
    ),
    (
        "Stats",
        "weapon_damage",
        "weapon: integer, attacker: integer, victim: integer, damage: integer, hitplace: integer?",
        "",
        "Counts damage the script dealt itself, and the kill when the victim is dead. Not for damage the server sees.",
    ),
    (
        "Stats",
        "weapon",
        "id: integer",
        "{id: integer, name: string, log_name: string, melee: boolean}?",
        "The name of a weapon by number, and whether it is melee.",
    ),
    (
        "Stats",
        "map_objectives",
        "",
        "{bomb: boolean?, hostage: boolean?, vip: boolean?, escape: boolean?}",
        "What the map is about.",
    ),
    (
        "json",
        "decode",
        "text: string",
        "any",
        "The value of a JSON text, or nil and where it is wrong.",
    ),
    (
        "json",
        "encode",
        "value: any, pretty: boolean?",
        "string?",
        "The text of a value, or nil and where it is wrong.",
    ),
    (
        "json",
        "valid",
        "text: string",
        "boolean",
        "Whether the text is JSON.",
    ),
    (
        "json",
        "equals",
        "a: any, b: any",
        "boolean",
        "Whether two values give the same text.",
    ),
    (
        "json",
        "array",
        "list: table?",
        "table",
        "Marks a table as a list, so an empty one is written [].",
    ),
    (
        "file",
        "read",
        "path: string, done: function?",
        "string?",
        "The bytes of a file.",
    ),
    (
        "file",
        "write",
        "path: string, data: string, done: function?",
        "boolean?",
        "Writes a file anew; the old one stays until the new one is whole.",
    ),
    (
        "file",
        "append",
        "path: string, data: string, done: function?",
        "boolean?",
        "Adds to the end of a file.",
    ),
    (
        "file",
        "delete",
        "path: string, done: function?",
        "boolean?",
        "Removes a file.",
    ),
    (
        "file",
        "rename",
        "from: string, to: string, done: function?",
        "boolean?",
        "Renames a file.",
    ),
    (
        "file",
        "list",
        "path: string?, done: function?",
        "string[]?",
        "The names in a folder; a folder ends with /.",
    ),
    (
        "file",
        "exists",
        "path: string, done: function?",
        "string|false",
        "\"file\", \"folder\" or false.",
    ),
    (
        "file",
        "size",
        "path: string, done: function?",
        "integer?",
        "The bytes a file has.",
    ),
    (
        "file",
        "time",
        "path: string, done: function?",
        "integer?",
        "When a file was last written, in seconds since 1970.",
    ),
    (
        "file",
        "mkdir",
        "path: string, done: function?",
        "boolean?",
        "Makes a folder.",
    ),
    (
        "file",
        "rmdir",
        "path: string, done: function?",
        "boolean?",
        "Removes an empty folder.",
    ),
    (
        "file",
        "open",
        "path: string, mode: string?",
        "hl.File?",
        "A handle: r, w, a, r+ or w+. Only while the map loads.",
    ),
    (
        "file",
        "pack",
        "kind: string, ...: number",
        "string",
        "Numbers (i8, u8, i16, u16, i32, u32, f32) as little endian bytes.",
    ),
    (
        "file",
        "unpack",
        "kind: string, bytes: string, place: integer?, count: integer?",
        "number|number[]",
        "The numbers in the bytes.",
    ),
    (
        "File",
        "read",
        "bytes: integer?",
        "string?",
        "The next bytes.",
    ),
    ("File", "line", "", "string?", "The next line."),
    (
        "File",
        "lines",
        "",
        "function",
        "For a for loop over the lines.",
    ),
    (
        "File",
        "write",
        "...: string",
        "boolean?",
        "Writes the texts.",
    ),
    (
        "File",
        "seek",
        "whence: string?, offset: integer?",
        "integer?",
        "Moves from set, cur or end and gives the place.",
    ),
    ("File", "tell", "", "integer?", "The place."),
    ("File", "eof", "", "boolean", "Whether the end is reached."),
    ("File", "flush", "", "boolean?", "Writes what is held back."),
    ("File", "close", "", "boolean?", "Ends the handle."),
    (
        "File",
        "read_num",
        "kind: string, count: integer?",
        "number|number[]?",
        "Reads binary numbers.",
    ),
    (
        "File",
        "write_num",
        "kind: string, ...: number",
        "boolean?",
        "Writes binary numbers.",
    ),
    (
        "Store",
        "get",
        "key: string",
        "any, integer?",
        "The value and when it was last set.",
    ),
    (
        "Store",
        "set",
        "key: string, value: any, keep: boolean?",
        "boolean?",
        "Keeps a value; nil removes it; keep: never pruned.",
    ),
    (
        "Store",
        "touch",
        "key: string",
        "boolean",
        "Makes a value new.",
    ),
    (
        "Store",
        "remove",
        "key: string",
        "boolean",
        "Removes a value.",
    ),
    (
        "Store",
        "prune",
        "age: integer",
        "integer",
        "Removes what was not set for age seconds.",
    ),
    (
        "Store",
        "keys",
        "start: string?",
        "string[]",
        "The keys that begin with start.",
    ),
    (
        "Database",
        "query",
        "sql: string, values: table?, done: fun(result: table?, err: string?)?",
        "boolean?",
        "Runs a query; result has rows, columns, affected, insert_id and sets.",
    ),
    (
        "Database",
        "transaction",
        "queries: table, done: fun(results: table[]?, err: string?)?",
        "boolean?",
        "Runs all queries or none.",
    ),
    (
        "Database",
        "escape",
        "text: string",
        "string?",
        "The text made safe between quotes.",
    ),
    ("Regex", "match", "text: string, start: integer?", "table?", "The first match: [0] the whole, [n] and name the groups, from and to its bytes."),
    ("Regex", "test", "text: string", "boolean", "Whether the text holds a match."),
    ("Regex", "all", "text: string, limit: integer?", "table[]", "Every match, as match gives them."),
    ("Regex", "replace", "text: string, with: string|fun(m: table): string?, limit: integer?", "string, integer", "The text with matches replaced, and how many. In a text $1 and ${name} are the groups; a function gets each match."),
    ("Socket", "send", "bytes: string", "boolean?, string?", "Queue bytes to send."),
    ("Socket", "close", "", "nil", "Close after what was queued is sent. No callback runs after it."),
    ("Event", "fire", "...: any", "table[], boolean", "Call every listener; gives their answers as {plugin=, value=} and whether one stopped the event."),
    ("http", "get", "url: string, options: table?, done: fun(response: table?, err: string?)", "boolean?, string?", "Fetches a page. Options: headers, timeout."),
    ("http", "head", "url: string, options: table?, done: fun(response: table?, err: string?)", "boolean?, string?", "Fetches only the status and the headers."),
    ("http", "delete", "url: string, options: table?, done: fun(response: table?, err: string?)", "boolean?, string?", "Sends a DELETE."),
    ("web", "page", "spec: table", "Page", "A page for the information window. In spec: html (a text, or a function(player, page) that gives one each time the page is shown), on_submit(player, form, page), title, minutes (10) until the link closes, and scripts=true, without which nothing in a page runs. form has the fields of a <form method=post> as texts, by name: a player can send anything, so check them. What on_submit returns is the page from then on; without a text, html makes it again. At most 128 KiB, and 256 open pages for a plugin."),
    ("web", "is_on", "", "boolean?, string?", "Whether the owner turned web pages on, or nil and why not."),
    ("web", "escape", "text: any", "string", "A text that stands in a page as it is. Use it for every name and everything a player wrote."),
    ("Page", "show", "player: integer", "boolean?, string?", "Opens the page for a player, or gives nil and why not. It closes when the player leaves, and with the map."),
    ("Page", "link", "player: integer", "string?, string?", "The same page as a link, for a player to open elsewhere. It works for whoever has it. A new link closes the last one."),
    ("Page", "update", "player: integer, html: string?", "boolean", "What the page shows when the player loads it again. Without a text, html makes it."),
    ("Page", "is_open", "player: integer", "boolean", "Whether the player has a link that works."),
    ("Page", "close", "player: integer", "", "Ends the player's link. The window stays until the player closes it."),
    ("http", "post", "url: string, body: string, options: table?, done: fun(response: table?, err: string?)", "boolean?, string?", "Sends a body. Options: headers, timeout."),
    ("http", "put", "url: string, body: string, options: table?, done: fun(response: table?, err: string?)", "boolean?, string?", "Sends a body with PUT."),
    ("http", "patch", "url: string, body: string, options: table?, done: fun(response: table?, err: string?)", "boolean?, string?", "Sends a body with PATCH."),
];

/// How a script writes the call of a row of `SUB`.
fn sub_name(owner: &str, name: &str) -> String {
    match owner {
        "json" | "file" | "http" | "fx" | "screen" | "ui" | "web" => format!("hl.{owner}.{name}"),
        "Stats" => format!("Stats.{name}"),
        class => format!("{class}:{name}"),
    }
}

/// The rows of `HAND` that are no functions.
const VALUES: &[&str] = &["BLOCK", "OVERRIDE"];
const TABLES: &[&str] = &[
    "json", "file", "http", "shared", "fx", "screen", "ui", "web",
];

const NOTE: &str =
    "<!-- Made by the test of crates/gs-script/src/reference.rs; do not edit. -->\n\n";

/// A table cell.
fn cell(text: &str) -> String {
    text.replace('|', "\\|")
}

/// The rows of an argument table; the three numbers of a vector share one.
fn arg_table(
    out: &mut String,
    docs: &Docs,
    of: &str,
    args: &[(String, String)],
    hook: Option<&Hook>,
) {
    if args.is_empty() {
        return;
    }
    out.push_str("\n| Argument | Type | Meaning |\n| --- | --- | --- |\n");
    for (arg, ty) in args {
        let (name, axis) = base(arg, ty);
        let mut text = docs.arg(of, &name).to_string();
        let shown = match axis {
            "" => format!("`{arg}`"),
            "x" => format!("`{name}_x`, `{name}_y`, `{name}_z`"),
            _ => continue,
        };
        if hook.is_some_and(|h| h.fixed.contains(&name)) {
            text.push_str(" Cannot be changed.");
        }
        let _ = writeln!(out, "| {shown} | {} | {} |", cell(ty), cell(&text));
    }
}

/// The page and the heading of every function: `hl.name` and the methods.
fn places(docs: &Docs) -> HashMap<String, String> {
    let mut out = HashMap::new();
    for t in docs.topics("topic") {
        for name in &t.names {
            out.insert(
                format!("hl.{name}"),
                format!("{}.md#{}", t.file, anchor(name)),
            );
        }
        for (owner, name, ..) in SUB.iter().filter(|s| t.tables.iter().any(|o| o == s.0)) {
            let name = sub_name(owner, name);
            let place = format!("{}.md#{}", t.file, anchor(&name));
            out.insert(name, place);
        }
    }
    out
}

/// A text of `HAND` or `SUB` for a page: the names of `hl` become links, and what looks
/// like a tag stays text.
fn prose(text: &str, places: &HashMap<String, String>) -> String {
    let text = text.replace('<', "&lt;").replace('*', "\\*");
    let mut out = String::new();
    let mut rest = text.as_str();
    while let Some(at) = rest.find("hl.") {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let inside = |c: char| c.is_alphanumeric() || matches!(c, '_' | '.');
        let end = rest.find(|c| !inside(c)).unwrap_or(rest.len());
        let name = rest[..end].trim_end_matches('.');
        rest = &rest[name.len()..];
        match places.get(name) {
            Some(place) if !out.ends_with('`') => {
                let _ = write!(out, "[`{name}`]({place})");
            }
            _ if out.ends_with('`') => out.push_str(name),
            _ => {
                let _ = write!(out, "`{name}`");
            }
        }
    }
    out + rest
}

fn function_page(docs: &Docs, topic: &Topic) -> String {
    let mut out = format!("{NOTE}# {}\n\n{}\n", topic.title, topic.intro);
    let places = places(docs);
    let mut item = |title: &str, call: &str, ret: &str, doc: &str| {
        let ret = if ret.is_empty() {
            String::new()
        } else {
            format!(" -> {ret}")
        };
        let _ = write!(out, "\n## {title}\n\n```lua\n{call}{ret}\n```\n\n{doc}\n");
        out.len()
    };
    let mut tables = Vec::new();
    for name in &topic.names {
        if let Some((_, args, ret, doc)) = HAND.iter().find(|h| h.0 == name) {
            let call = if VALUES.contains(&name.as_str()) || TABLES.contains(&name.as_str()) {
                format!("hl.{name}")
            } else {
                format!("hl.{name}({args})")
            };
            item(name, &call, ret, &prose(doc, &places));
            continue;
        }
        let action = actions().find(|a| a.0 == name);
        let (_, args) = action.unwrap_or_else(|| panic!("[[topic]] names {name}, hl does not"));
        let args = owned(action_args(args));
        let answer = docs.action_answer(name);
        let at = item(
            name,
            &format!("hl.{name}({})", typed(&args)),
            answer.map_or("", |a| a.0),
            docs.text("action", name),
        );
        let mut more = String::new();
        arg_table(&mut more, docs, name, &args, None);
        if let Some((_, text)) = answer {
            let _ = write!(more, "\n**Returns** {text}.\n");
        }
        tables.push((at, more));
    }
    for owner in &topic.tables {
        for (_, name, args, ret, doc) in SUB.iter().filter(|s| s.0 == owner) {
            let title = sub_name(owner, name);
            item(
                &title,
                &format!("{title}({args})"),
                ret,
                &prose(doc, &places),
            );
        }
    }
    // The tables belong below their function.
    for (at, more) in tables.iter().rev() {
        out.insert_str(*at, more);
    }
    if topic.file == "messages" {
        let _ = write!(
            out,
            "\n## Methods of a writer\n\n{}\n\n## Methods of a reader\n\n{}\n",
            method_names(msg::writer_methods()),
            method_names(msg::reader_methods())
        );
    }
    out
}

fn owned(args: Vec<(String, &'static str)>) -> Vec<(String, String)> {
    args.into_iter().map(|(n, t)| (n, t.to_string())).collect()
}

fn hook_page(docs: &Docs, page: &Topic) -> String {
    let mut out = format!(
        "{NOTE}# {}\n\n{} How events work: [Events](../mods/events.md).\n\n\
         Each event has a form that runs before the step, `hl.on_NAME`, and one that \
         runs after it, `hl.on_post_NAME`. Before the step you can change an argument \
         with [`hl.set_arg`](events.md#set_arg), or return \
         [`hl.BLOCK`](events.md#block) or [`hl.OVERRIDE`](events.md#override).\n",
        page.title, page.intro
    );
    let mut hooks: HashMap<_, _> = hooks().into_iter().map(|h| (&h.0[3..], h)).collect();
    out.push_str("\n| Event | When |\n| --- | --- |\n");
    for name in &page.names {
        let text = cell(docs.text("hook", name));
        let _ = writeln!(out, "| [`{name}`](#on_{name}) | {text} |");
    }
    for name in &page.names {
        let found = hooks.remove(name.as_str());
        let (_, params, hook) = found.unwrap_or_else(|| panic!("hl has no on_{name}"));
        let names = |list: &[(String, String)]| {
            let list: Vec<_> = list.iter().map(|p| p.0.as_str()).collect();
            list.join(", ")
        };
        let answer = answer(&hook);
        let mut after = params.clone();
        after.extend(answer.iter().cloned());
        let _ = write!(
            out,
            "\n## on_{name}\n\n{}\n\n```lua\nhl.on_{name}(function({}) end)\n\
             hl.on_post_{name}(function({}) end)\n```\n",
            docs.text("hook", name),
            names(&params),
            names(&after)
        );
        arg_table(&mut out, docs, name, &params, Some(&hook));
        if let Some((_, ty)) = answer.first() {
            let ty = if answer.len() == 3 {
                format!("three values, each {ty}")
            } else {
                ty.clone()
            };
            let _ = write!(out, "\n**Answer** ({ty}): {}\n", docs.text("returns", name));
        }
    }
    out
}

/// The pages of the values: file, table of the texts, title, introduction.
const DATA_PAGES: &[(&str, &str, &str, &str)] = &[
    ("values-entity", "entity", "Values of every object", "Read with `hl.get(ent, name)`, write with `hl.set(ent, name, value)`. All objects have these, players and weapons too."),
    ("values-player", "player", "Values of a player", "Read with `hl.get(player, name)`, write with `hl.set(player, name, value)`."),
    ("values-weapon", "weapon", "Values of a weapon", "Read with `hl.get(weapon, name)`, write with `hl.set(weapon, name, value)`. The weapon in a player's hands is `hl.get(player, \"active_item\")`."),
    ("values-rules", "rules", "Values of the match", "Read with `hl.rules_get(name)`, write with `hl.rules_set(name, value)`."),
];

/// The values of one table: name, type, whether it is read only.
fn data_rows(table: &str) -> Vec<(&'static str, &'static str, bool)> {
    let of = |rows: &'static [Data]| {
        let row = |d: &'static Data| (d.name, data_type(d.kind), d.read_only.is_some());
        rows.iter().map(row).collect()
    };
    match table {
        "player" => of(&gamedata::PLAYER),
        "weapon" => of(&gamedata::WEAPON),
        "rules" => of(&gamedata::RULES),
        _ => {
            let fields = gamedata::FIELDS.iter();
            fields
                .map(|f| (f.name, data_type(f.kind), f.read_only.is_some()))
                .collect()
        }
    }
}

/// The text of a value. The hundred map votes share one.
fn data_text<'a>(docs: &'a Docs, table: &str, name: &str) -> &'a str {
    match name.strip_prefix("map_votes_") {
        Some(_) => docs.text(table, "map_votes_1"),
        None => docs.text(table, name),
    }
}

fn data_page(docs: &Docs, table: &str, title: &str, intro: &str) -> String {
    let mut out = format!(
        "{NOTE}# {title}\n\n{intro}\n\nA vector is three numbers. An entity is the number \
         of an object, or `nil` for none. Values marked \"read only\" cannot be written. \
         Guide: [Data by name](../mods/actions.md#data-by-name).\n\n\
         | Name | Type | Meaning |\n| --- | --- | --- |\n"
    );
    for (name, ty, read_only) in data_rows(table) {
        let shown = match name.strip_prefix("map_votes_") {
            Some("1") => "`map_votes_1` to `map_votes_100`".to_string(),
            Some(_) => continue,
            None => format!("`{name}`"),
        };
        let ro = if read_only { ", read only" } else { "" };
        let text = cell(data_text(docs, table, name));
        let _ = writeln!(out, "| {shown} | {ty}{ro} | {text} |");
    }
    out
}

/// The page of the named numbers.
fn constants_page() -> String {
    let mut out = format!(
        "{NOTE}# Named numbers\n\nUse the name instead of the number: \
         `hl.BUTTON.JUMP`. Several that may be on together are combined with \
         `bit.bor(a, b)` and read with `bit.band(value, a) ~= 0`.\n"
    );
    for (table, doc, names) in constants::TABLES {
        let _ = write!(
            out,
            "\n## hl.{table}\n\n{doc}\n\n| Name | Number | Meaning |\n| --- | --- | --- |\n"
        );
        for (name, value, doc) in *names {
            let _ = writeln!(out, "| `{name}` | {value} | {} |", cell(doc));
        }
    }
    out
}

/// Every page of the API: file, title, text.
fn pages(docs: &Docs) -> Vec<(String, String, String)> {
    let mut out = Vec::new();
    for t in docs.topics("topic") {
        out.push((
            t.file.to_string(),
            t.title.to_string(),
            function_page(docs, &t),
        ));
    }
    for t in docs.topics("events") {
        out.push((t.file.to_string(), t.title.to_string(), hook_page(docs, &t)));
    }
    for (file, table, title, intro) in DATA_PAGES {
        let text = data_page(docs, table, title, intro);
        out.push((file.to_string(), title.to_string(), text));
    }
    out.push((
        "constants".to_string(),
        "Named numbers".to_string(),
        constants_page(),
    ));
    let mut index = format!("{NOTE}{}", include_str!("reference_index.md"));
    let listed = |index: &mut String, head: &str, from: usize, to: usize| {
        let _ = write!(
            index,
            "\n## {head}\n\n| Page | What is on it |\n| --- | --- |\n"
        );
        for (file, title, text) in &out[from..to] {
            let names = text.lines().filter_map(|l| l.strip_prefix("## "));
            let names: Vec<_> = names.collect();
            let what = if from == 0 {
                let link = |n: &&str| format!("[`{n}`]({file}.md#{})", anchor(n));
                let names = names.iter().filter(|n| !n.contains(' '));
                names.map(link).collect::<Vec<_>>().join(", ")
            } else if names.is_empty() || *file == "constants" {
                let rows = text.lines().filter(|l| l.starts_with("| `")).count();
                format!("{rows} names")
            } else {
                format!("{} events", names.len())
            };
            let _ = writeln!(index, "| [{title}]({file}.md) | {what} |");
        }
    };
    let (events, values) = (
        docs.topics("topic").len(),
        docs.topics("topic").len() + docs.topics("events").len(),
    );
    listed(&mut index, "Functions", 0, events);
    listed(&mut index, "Events", events, values);
    listed(&mut index, "Values", values, out.len());
    out.insert(0, ("index".to_string(), "Overview".to_string(), index));
    out
}

/// The anchor that the site gives a heading.
fn anchor(title: &str) -> String {
    let keep = |c: &char| c.is_alphanumeric() || matches!(c, '_' | '-');
    title.to_lowercase().chars().filter(keep).collect()
}

/// `SUMMARY.md` with the list of the API pages.
fn summary(have: &str, pages: &[(String, String, String)]) -> String {
    let (head, rest) = have.split_once("# Lua API\n\n").expect("the Lua API part");
    let (_, tail) = rest.split_once("\n# ").expect("a part after it");
    let line =
        |(file, title, _): &(String, String, String)| format!("- [{title}](lua/{file}.md)\n");
    let list: String = pages.iter().map(line).collect();
    format!("{head}# Lua API\n\n{list}\n# {tail}")
}

fn method_names(names: Vec<&str>) -> String {
    let list: Vec<_> = names.iter().map(|n| format!("`{n}`")).collect();
    list.join(", ")
}

/// One function of the types file.
///
/// An argument is its name, and its type with a text behind it.
fn function(out: &mut String, doc: &str, name: &str, args: &[(String, String)], ret: &str) {
    out.push('\n');
    if !doc.is_empty() {
        let _ = writeln!(out, "---{doc}");
    }
    let mut names = Vec::new();
    for (arg, ty) in args {
        // Lua's own words cannot name a parameter.
        let arg = if matches!(arg.as_str(), "end" | "repeat" | "until" | "local") {
            format!("{arg}_")
        } else {
            arg.clone()
        };
        let _ = writeln!(out, "---@param {arg} {ty}");
        names.push(arg);
    }
    if !ret.is_empty() {
        let _ = writeln!(out, "---@return {ret}");
    }
    let names = names.join(", ");
    let _ = writeln!(out, "function hl.{name}({names}) end");
}

/// The arguments of a hand-written row, split at the commas outside brackets.
fn hand_args(args: &str) -> Vec<(String, String)> {
    let mut parts = vec![String::new()];
    let mut depth = 0;
    for c in args.chars() {
        match c {
            '(' | '{' | '<' => depth += 1,
            ')' | '}' | '>' => depth -= 1,
            ',' if depth == 0 => {
                parts.push(String::new());
                continue;
            }
            _ => {}
        }
        parts.last_mut().expect("a part").push(c);
    }
    parts
        .iter()
        .filter_map(|p| p.trim().split_once(": "))
        .map(|(n, t)| (n.to_string(), t.to_string()))
        .collect()
}

fn types(docs: &Docs) -> String {
    let mut out = String::from(
        "---@meta\n-- Editor types of the `hl` table. Made from the table files; do not edit.\n\
         -- Do not load this file as a script.\n\nhl = {}\n\n\
         ---@class hl.Writer\nlocal Writer = {}\n",
    );
    for name in msg::writer_methods() {
        let _ = writeln!(out, "function Writer:{name}(...) end");
    }
    out.push_str("\n---@class hl.Reader\nlocal Reader = {}\n");
    for name in msg::reader_methods() {
        let _ = writeln!(out, "function Reader:{name}(...) end");
    }
    for (name, args, ret, doc) in HAND {
        if VALUES.contains(name) {
            let _ = writeln!(out, "\n---{doc}\nhl.{name} = nil ---@type lightuserdata");
        } else if TABLES.contains(name) {
            let _ = writeln!(out, "\n---{doc}\nhl.{name} = {{}}");
            if *name == "json" {
                out.push_str("hl.json.null = nil ---@type lightuserdata\n");
            }
        } else {
            function(&mut out, doc, name, &hand_args(args), ret);
        }
    }
    for class in [
        "File", "Store", "Database", "Regex", "Socket", "Event", "Stats", "Task",
    ] {
        let _ = writeln!(out, "\n---@class hl.{class}\nlocal {class} = {{}}");
    }
    for (table, doc, names) in constants::TABLES {
        let _ = writeln!(out, "\n---{doc}\nhl.{table} = {{");
        for (name, value, doc) in *names {
            let _ = writeln!(out, "  {name} = {value}, ---{doc}");
        }
        out.push_str("}\n");
    }
    for (owner, name, args, ret, doc) in SUB {
        let mut names = Vec::new();
        let _ = writeln!(out, "\n---{doc}");
        for (arg, ty) in hand_args(args) {
            let _ = writeln!(out, "---@param {arg} {ty}");
            names.push(arg);
        }
        if !ret.is_empty() {
            let _ = writeln!(out, "---@return {ret}");
        }
        let call = sub_name(owner, name);
        let _ = writeln!(out, "function {call}({}) end", names.join(", "));
    }
    for (name, params, hook) in hooks() {
        let mut post = params.clone();
        post.extend(answer(&hook));
        let doc = docs.text("hook", &name[3..]);
        for (prefix, args, answer) in [("on_", &params, ": any?, any?"), ("on_post_", &post, "")] {
            let handler = format!("fun({}){answer}", typed(args));
            let name = format!("{prefix}{}", &name[3..]);
            function(
                &mut out,
                doc,
                &name,
                &[("handler".to_string(), handler)],
                "",
            );
        }
    }
    for (name, args) in actions() {
        let text = |(arg, ty): (String, &str)| {
            let (short, axis) = base(&arg, ty);
            let text = docs.arg(name, &short);
            let axis = if axis.is_empty() {
                String::new()
            } else {
                format!(" ({axis})")
            };
            (arg, format!("{ty} {text}{axis}"))
        };
        let args: Vec<_> = action_args(args).into_iter().map(text).collect();
        let ret = docs
            .action_answer(name)
            .map(|(ty, text)| format!("{ty} # {text}"));
        let doc = docs.text("action", name);
        function(&mut out, doc, name, &args, &ret.unwrap_or_default());
    }
    for (alias, table) in [
        ("Player", "player"),
        ("Weapon", "weapon"),
        ("Rules", "rules"),
        ("Entity", "entity"),
    ] {
        let _ = write!(out, "\n---@alias hl.{alias}Field");
        for (name, _, _) in data_rows(table) {
            let _ = write!(
                out,
                "\n---| '\"{name}\"' # {}",
                data_text(docs, table, name)
            );
        }
        out.push('\n');
    }
    out.replace(
        "---@param field string|integer",
        "---@param field hl.EntityField|hl.PlayerField|hl.WeaponField|integer",
    )
    .replace(
        "---@param name string\n---@return any\nfunction hl.rules_get",
        "---@param name hl.RulesField\n---@return any\nfunction hl.rules_get",
    )
}

#[test]
fn the_reference_and_the_editor_types_are_current() {
    let update = std::env::var_os("TH_UPDATE_DOCS").is_some();
    let docs = Docs::read();
    let folder = root().join("docs/src");
    let pages = pages(&docs);
    let have = std::fs::read_to_string(folder.join("SUMMARY.md")).expect("SUMMARY.md");
    let mut files = vec![
        (folder.join("SUMMARY.md"), summary(&have, &pages)),
        (root().join("plugins/scripts/types/hl.d.lua"), types(&docs)),
    ];
    let mut names = HashSet::new();
    for (file, _, text) in pages {
        names.insert(format!("{file}.md"));
        files.push((folder.join("lua").join(format!("{file}.md")), text));
    }
    for (path, want) in files {
        if update {
            std::fs::write(&path, &want).expect("write");
        }
        let have = std::fs::read_to_string(&path).unwrap_or_default();
        assert!(
            have == want,
            "{} is not current: run TH_UPDATE_DOCS=1 cargo test -p gs-script reference",
            path.display()
        );
    }
    for file in std::fs::read_dir(folder.join("lua")).expect("the pages") {
        let name = file.expect("a file").file_name();
        let name = name.to_string_lossy();
        assert!(names.contains(&*name), "docs/src/lua/{name} is no page");
    }
}

/// Every function is on one page, and no text of `reference_docs.toml` is left over.
#[test]
fn every_text_belongs_to_a_name_and_every_name_to_a_page() {
    let docs = Docs::read();
    let topics = docs.topics("topic");
    let mut listed: Vec<&str> = topics
        .iter()
        .flat_map(|t| t.names.iter().map(String::as_str))
        .collect();
    let mut want: Vec<&str> = HAND.iter().map(|h| h.0).collect();
    want.extend(actions().map(|a| a.0));
    listed.sort_unstable();
    want.sort_unstable();
    let count = |list: &[&str], name: &str| list.iter().filter(|n| **n == name).count();
    for name in listed.iter().chain(&want) {
        assert_eq!(count(&listed, name), 1, "{name}: pages that have it");
        assert_eq!(count(&want, name), 1, "{name}: hl has no such name");
    }
    let pages_of_events = docs.topics("events");
    for (hook, ..) in hooks() {
        let on = pages_of_events.iter().flat_map(|t| &t.names);
        assert_eq!(on.filter(|n| **n == hook[3..]).count(), 1, "{hook}: pages");
    }
    for (owner, ..) in SUB {
        let on = topics
            .iter()
            .filter(|t| t.tables.iter().any(|o| o == owner));
        assert_eq!(on.count(), 1, "{owner}: pages that have it");
    }
    let _ = (pages(&docs), types(&docs));
    let used = docs.used.borrow();
    for table in [
        "hook", "arg", "returns", "action", "entity", "player", "weapon", "rules",
    ] {
        for name in docs.doc[table].as_table().expect("a table").keys() {
            let key = (table.to_string(), name.clone());
            // The Rust action of the same name, which hl.decal hides.
            let hidden = HAND
                .iter()
                .any(|h| h.0 == name.split('.').next().unwrap_or(name));
            assert!(
                used.contains(&key) || hidden,
                "[{table}] {name} is nothing in hl"
            );
        }
    }
}

/// Every name a script finds in `hl` is in the original.
#[test]
fn every_name_of_hl_is_in_the_reference() {
    let mut host = PluginHost::<()>::new(HostConfig::default(), std::sync::Arc::new(|_, _| ()));
    let script = ScriptPlugin::from_source(
        "names",
        "local t = {} for k in pairs(hl) do t[#t + 1] = k end error(table.concat(t, ' '), 0)",
    );
    let error = host
        .load(
            Box::new(script),
            &mut Default::default(),
            &mut MockEngine::default(),
            None,
        )
        .expect_err("the script raises its names")
        .to_string();
    let found: Vec<_> = error
        .rsplit(": ")
        .next()
        .expect("names")
        .split(' ')
        .collect();
    let mut listed: Vec<&str> = HAND.iter().map(|h| h.0).collect();
    listed.extend(bind::all().map(|b| b.lua));
    listed.extend(ACTIONS.iter().map(|a| a.0));
    listed.extend(constants::TABLES.iter().map(|t| t.0));
    for name in &found {
        assert!(listed.contains(name), "hl.{name} is not in the reference");
    }
    for name in &listed {
        assert!(found.contains(name), "hl has no {name}");
    }
    // Every function of api.rs is one of the hand-written rows.
    let life = crate::life::FUNCTIONS
        .iter()
        .map(|f| f.0)
        .chain(crate::life::NUMBERED.iter().map(|f| f.0))
        .map(|name| name.to_str().unwrap_or_default())
        .chain(crate::life::EVENTS);
    for name in life {
        assert!(HAND.iter().any(|h| h.0 == name), "{name}");
    }
    for (name, _) in api::FUNCTIONS {
        let name = name.to_str().expect("a name");
        assert!(HAND.iter().any(|h| h.0 == name), "{name}");
    }
}

/// Every function of `hl.json`, `hl.file` and `hl.http` and every method is in the original.
#[test]
fn every_function_of_the_tables_is_in_the_reference() {
    let lua = concat!(
        include_str!("saving.lua"),
        "\n",
        include_str!("extras.lua"),
        "\n",
        include_str!("stats.lua"),
        "\n",
        include_str!("kit.lua"),
        "\n",
        include_str!("ui.lua"),
        "\n",
        include_str!("web.lua")
    );
    for (owner, name, ..) in SUB {
        let owner = *owner;
        let made = match owner {
            "fx" | "screen" | "ui" | "web" => lua.contains(&format!("function {owner}.{name}(")),
            "json" | "http" => lua.contains(&format!("\n  {name} = ")),
            "file" => {
                lua.contains(&format!("\n  {name} = "))
                    || lua.contains(&format!("function hl.file.{name}("))
            }
            "File" => lua.contains(&format!("function Handle:{name}(")),
            "Stats" => lua.contains(&format!("function S.{name}(")),
            "Event" => lua.contains(&format!("{name} = firer_of(core.caster(")),
            class => lua.contains(&format!("function {class}:{name}(")),
        };
        assert!(made, "{owner} has no {name}");
    }
    let defined = lua.lines().filter_map(|l| l.strip_prefix("function "));
    for call in defined.filter_map(|l| l.split('(').next()) {
        let call = call.replace("Handle:", "File:").replace("S.", "Stats.");
        let call = match call.split_once('.') {
            Some(("fx" | "screen" | "ui" | "web", _)) => format!("hl.{call}"),
            _ => call,
        };
        let listed = SUB.iter().any(|s| sub_name(s.0, s.1) == call);
        assert!(
            listed || HAND.iter().any(|h| format!("hl.{}", h.0) == call),
            "{call}"
        );
    }
}
