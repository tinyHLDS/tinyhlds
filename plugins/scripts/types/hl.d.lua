---@meta
-- Editor types of the `hl` table. Made from the table files; do not edit.
-- Do not load this file as a script.

hl = {}

---@class hl.Writer
local Writer = {}
function Writer:bytes(...) end
function Writer:overflowed(...) end
function Writer:clear(...) end
function Writer:space(...) end
function Writer:write(...) end
function Writer:print(...) end
function Writer:byte(...) end
function Writer:char(...) end
function Writer:short(...) end
function Writer:long(...) end
function Writer:float(...) end
function Writer:string(...) end
function Writer:angle(...) end
function Writer:hires_angle(...) end
function Writer:coord(...) end
function Writer:vec3_coord(...) end
function Writer:usercmd(...) end
function Writer:server_block(...) end
function Writer:start_bits(...) end
function Writer:is_bit_writing(...) end
function Writer:end_bits(...) end
function Writer:one_bit(...) end
function Writer:bits(...) end
function Writer:sbits(...) end
function Writer:bit_string(...) end
function Writer:bit_data(...) end
function Writer:bit_angle(...) end
function Writer:bit_coord(...) end
function Writer:bit_vec3_coord(...) end

---@class hl.Reader
local Reader = {}
function Reader:begin(...) end
function Reader:read_count(...) end
function Reader:bad_read(...) end
function Reader:byte(...) end
function Reader:char(...) end
function Reader:short(...) end
function Reader:long(...) end
function Reader:float(...) end
function Reader:buf(...) end
function Reader:string(...) end
function Reader:string_line(...) end
function Reader:angle(...) end
function Reader:hires_angle(...) end
function Reader:coord(...) end
function Reader:vec3_coord(...) end
function Reader:usercmd(...) end
function Reader:start_bits(...) end
function Reader:is_bit_reading(...) end
function Reader:end_bits(...) end
function Reader:current_bit(...) end
function Reader:one_bit(...) end
function Reader:bits(...) end
function Reader:peek_bits(...) end
function Reader:sbits(...) end
function Reader:bit_string(...) end
function Reader:bit_data(...) end
function Reader:bit_angle(...) end
function Reader:bit_coord(...) end
function Reader:bit_vec3_coord(...) end

---What one player is about to be told about one object. Read and write the fields of state (origin, angles, modelindex, sequence, frame, skin, effects, scale, rendermode, renderamt, rendercolor, renderfx, solid and more); state.shown = false or returning hl.BLOCK hides it from this player, true shows one that the game left out. Only this player's copy changes. filter = {player=, ent=, class=} is checked before the handler runs; use it. Only while the script loads.
---@param filter table?
---@param handler fun(player: integer, ent: integer, state: table)
function hl.on_add_to_full_pack(filter, handler) end

---What a player is about to be told about itself: health, maxspeed, fov, view_ofs, punchangle, weapons, viewmodel and more. filter = {player=}. Only while the script loads.
---@param filter table?
---@param handler fun(player: integer, data: table)
function hl.on_client_data(filter, handler) end

---The baseline of an object, made as the map starts. filter = {ent=, class=}. Only while the script loads.
---@param filter table?
---@param handler fun(ent: integer, state: table)
function hl.on_create_baseline(filter, handler) end

---A trace was made, by the game or a script. t has kind, from, to, flags, hull, ignore and ent to read, and hit, fraction, pos, normal, dist, hitgroup, start_solid, all_solid, open and water to read and write. filter = {kind='line'|'hull'|'model'|'monster_hull', ent=, class=}: ent is the traced object or the one the trace ignores. A trace the handler makes itself does not come back to it. Only while the script loads.
---@param filter table?
---@param handler fun(t: table)
function hl.on_trace(filter, handler) end

---The box around the origin that collision links use (absmin and absmax). The game may set it again for its own objects.
---@param ent integer
---@param x1 number
---@param y1 number
---@param z1 number
---@param x2 number
---@param y2 number
---@param z2 number
function hl.set_object_box(ent, x1, y1, z1, x2, y2, z2) end

---false lets two objects pass through each other, true makes them collide again. Forgotten when one is removed.
---@param a integer
---@param b integer
---@param collide boolean
function hl.set_collide(a, b, collide) end

---Where a bone of the object's model is. nil when the model has no such bone.
---@param ent integer
---@param bone integer
---@return number?, number?, number?
function hl.bone_position(ent, bone) end

---Where an attachment (0 to 3) of the object's model is. nil when it has none.
---@param ent integer
---@param index integer
---@return number?, number?, number?
function hl.attachment(ent, index) end

---The entities that could be seen from the object.
---@param ent integer
---@return integer[]
function hl.entities_in_pvs(ent) end

---A player who could see the object; the server looks at one player at a time.
---@param ent integer
---@return integer?
function hl.client_in_pvs(ent) end

---Turns the object towards its ideal_yaw by at most yaw_speed.
---@param ent integer
function hl.change_yaw(ent) end

---Turns the object towards its idealpitch by at most pitch_speed.
---@param ent integer
function hl.change_pitch(ent) end

---One step of a monster towards a point. It must be on the ground, or fly or swim. strafe steps straight at the point and keeps the yaw.
---@param ent integer
---@param x number
---@param y number
---@param z number
---@param dist number
---@param strafe boolean?
---@return boolean
function hl.move_to_origin(ent, x, y, z, dist, strafe) end

---Where the object would first hit if thrown with its velocity and gravity, up to 10 seconds. The result of hl.trace, and velocity at that moment.
---@param ent integer
---@param ignore integer?
---@return table
function hl.trace_toss(ent, ignore) end

---The name of the texture of ent (0 is the world) that the line hits.
---@param ent integer
---@param from number[]
---@param to number[]
---@return string?
function hl.trace_texture(ent, from, to) end

---A sound that stays at a place.
---@param ent integer
---@param x number
---@param y number
---@param z number
---@param sample string
---@param volume number?
---@param attenuation number?
---@param flags integer?
---@param pitch integer?
function hl.ambient_sound(ent, x, y, z, sample, volume, attenuation, flags, pitch) end

---Particles at a place, for one player or everybody.
---@param x number
---@param y number
---@param z number
---@param dx number
---@param dy number
---@param dz number
---@param color integer
---@param count integer
---@param player integer?
function hl.particle(x, y, z, dx, dy, dz, color, count, player) end

---Lowers the volume of a player's game by percent for a while; times are seconds.
---@param player integer
---@param percent integer
---@param out_time integer
---@param hold integer
---@param in_time integer
function hl.fade_volume(player, percent, out_time, hold, in_time) end

---Makes the object a fixed part of the map for players who join later, and removes it.
---@param ent integer
function hl.make_static(ent) end

---Plays a sound from an entity or at a place. Options: volume (0 to 1), pitch (100 is normal), attenuation (0.8 far, 2 close, 0 everywhere), channel (hl.CHANNEL), to (one player), and stop = true to end the sound.
---@param source integer|number[]
---@param file string
---@param options table?
function hl.sound(source, file, options) end

---The weapons a player carries, in slot order.
---@param player integer
---@return integer[]
function hl.weapons(player) end

---The weapon of this class that the player carries; without a class, the one in hand. nil for none.
---@param player integer
---@param class string?
---@return integer?
function hl.weapon(player, class) end

---The number of a model or sprite that the map loaded, nil for another.
---@param name string
---@return integer?
function hl.model_index(name) end

---What the model of an entity has: sequences and bones, by number from 0, and the counts controllers and hitboxes. A sequence has name, frames, fps and seconds. bones are names. Keep the result, it is made new on each call.
---@param ent integer
---@return table
function hl.model_info(ent) end

---A way to walk, from the map's navigation file: a list of points {x, y, z}, each with ladder ('up' or 'down'), crouch and jump where needed. The second value is false when it ends short of the goal. nil and the reason when there is none.
---@param from integer|number[]
---@param to integer|number[]
---@return table?, boolean|string
function hl.path(from, to) end

---Runs fn as a task that can wait. The values after fn are its arguments.
---@param fn fun(...)
---@param ... any
---@return hl.Task
function hl.run(fn, ...) end

---Inside hl.run: goes on after some seconds of game time. 0 is the next frame. A change of the map ends the task. A player may have left in the meantime, so check hl.valid or the userid.
---@param seconds number
function hl.wait(seconds) end

---Inside hl.run: calls start(done) and goes on when done is called. Gives what done was given, or nil and why when start returns that. For functions that answer later, such as hl.http and databases.
---@param start fun(done: fun(...))
---@return any
function hl.await(start) end

---Who is sent an object: a player, a list of players, a team ('t', 'ct' or 'spectator'), a function that gets a player and answers, or everybody for nil. It is decided at the call; call it again when a team changes. The object still blocks and is hit as before. A player who takes a free place does not see it.
---@param ent integer|userdata
---@param who integer|integer[]|string|function|nil
function hl.show_only(ent, who) end

---Panels, the game's own HUD, marks in the world and screens with a mouse.
hl.ui = {}

---Pages in the information window, with buttons that come back to the plugin.
hl.web = {}

---Effects the players see. They cost the server almost nothing.
hl.fx = {}

---Effects on the screen of one player, or of everybody for 0.
hl.screen = {}

---Return it from a before handler to stop the game's own step. When the step has an answer, return that after it, as in return hl.BLOCK, false.
hl.BLOCK = nil ---@type lightuserdata

---Return it, with a value, to let the step run but answer with your value.
hl.OVERRIDE = nil ---@type lightuserdata

---Run handler for one event of the objects of one class only, such as hl.on_class('weapon_ak47', 'primary_attack', fn). The handler takes the arguments of the event's hl.on_<hook> and can block, replace and change them as there; opts {post=true} runs it after, with the answer last. The handle has stop() and start(). Events: see the guide. Only while the script loads.
---@param class string
---@param event string
---@param opts table?
---@param handler fun(...)
---@return table
function hl.on_class(class, event, opts, handler) end

---hl.on_class for every player, bots too. Only while the script loads.
---@param event string
---@param opts table?
---@param handler fun(...)
---@return table
function hl.on_player_event(event, opts, handler) end

---A client sends the command `name`. Return true when you handled it. Only while the script loads.
---@param name string
---@param handler fun(player: integer, args: string): boolean?
function hl.on_command(name, handler) end

---A player picks a slot of a menu this script showed with show_menu. Only while the script loads.
---@param handler fun(player: integer, key: integer)
function hl.on_menu_select(handler) end

---A map starts. Only while the script loads.
---@param handler fun()
function hl.on_map_start(handler) end

---Change an argument of the step, inside a before handler. A vector takes three numbers.
---@param name_or_index string|integer
---@param value any
function hl.set_arg(name_or_index, value) end

---Game time in seconds.
---@return number
function hl.time() end

---Seconds since the server started.
---@return number
function hl.real_time() end

---Seconds the last frame took.
---@return number
function hl.host_frame_time() end

---The number of player slots.
---@return integer
function hl.max_clients() end

---The class of an entity, such as player.
---@param ent integer
---@return string
function hl.classname(ent) end

---Where an entity is.
---@param ent integer
---@return number, number, number
function hl.origin(ent) end

---Chat text to one player.
---@param player integer
---@param text string
function hl.say(player, text) end

---A line in the server log.
---@param text string
function hl.log(text) end

---What the plugin is: name, version, author, and needs, the plugins that load first. Only while the script loads.
---@param info table
function hl.plugin(info) end

---Declares settings, each {default=, type=, min=, max=, choices=, help=}, and returns their values, from the plugin's, the map prefix's and the map's TOML files. Only while the script loads.
---@param settings table
---@return table
function hl.config(settings) end

---The map loads: precache here. Only while the script loads. Only for a plugin in addons/th.
---@param handler fun()
function hl.on_precache(handler) end

---The plugin is unloaded or reloaded, or the server stops. Only while the script loads. Only for a plugin in addons/th.
---@param handler fun()
function hl.on_plugin_end(handler) end

---The plugin is about to pause. Only while the script loads. Only for a plugin in addons/th.
---@param handler fun()
function hl.on_plugin_pause(handler) end

---The plugin runs again. Only while the script loads. Only for a plugin in addons/th.
---@param handler fun()
function hl.on_plugin_unpause(handler) end

---The map is left. Only while the script loads. Only for a plugin in addons/th.
---@param handler fun()
function hl.on_map_end(handler) end

---The server settings of the map are in place. It comes before on_map_start. Only while the script loads. Only for a plugin in addons/th.
---@param handler fun()
function hl.on_configs_loaded(handler) end

---A setting of hl.config has a new value. Only while the script loads. Only for a plugin in addons/th.
---@param handler fun(key: string, new: any, old: any)
function hl.on_config_changed(handler) end

---Stops this plugin with a reason, which the log and th plugins show.
---@param reason string
function hl.set_fail_state(reason) end

---Precache a model. Only inside on_precache.
---@param path string
---@return integer
function hl.precache_model(path) end

---Precache a sound under sound/. Only inside on_precache.
---@param path string
---@return integer
function hl.precache_sound(path) end

---Precache a file a client downloads. Only inside on_precache.
---@param path string
---@return integer
function hl.precache_generic(path) end

---Precache an event. Only inside on_precache.
---@param path string
---@return integer
function hl.precache_event(path) end

---A line on the server console.
---@param text string
function hl.server_print(text) end

---A line in the game's server log.
---@param text string
function hl.log_message(text) end

---An error line in the log.
---@param text string
function hl.log_error(text) end

---A line in addons/th/logs/name.log. Only for a plugin in addons/th.
---@param name string
---@param text string
function hl.log_file(name, text) end

---The map that runs or loads.
---@return string
function hl.map_name() end

---The game folder's name. Only for a plugin in addons/th.
---@return string
function hl.game_name() end

---Whether the map can be loaded.
---@param name string
---@return boolean
function hl.is_map_valid(name) end

---The maps of mapcyclefile in order, as read at the map's start: map, and min and max players (0: none).
---@return table[]
function hl.map_cycle() end

---Changes to another map.
---@param name string
function hl.change_level(name) end

---A value of localinfo, empty when unset.
---@param key string
---@return string
function hl.get_localinfo(key) end

---Pauses a plugin at the next frame. Only for a plugin in addons/th.
---@param name string
function hl.pause_plugin(name) end

---Continues a paused plugin at the next frame. Only for a plugin in addons/th.
---@param name string
function hl.unpause_plugin(name) end

---A folder from the game folder: base, configs, data, custom, logs or plugin. Only for a plugin in addons/th.
---@param kind string
---@return string
function hl.dir(kind) end

---The table of configs/plugins/<plugin>/name.toml, or nil. Only for a plugin in addons/th.
---@param name string
---@return table?
function hl.read_toml(name) end

---The model file, inside a model-load handler.
---@return string
function hl.model_data() end

---The number of a data name, to keep for hot code.
---@param name string
---@return integer
function hl.field(name) end

---Read a value of an entity, a player or a weapon. The game's own values, such as money, give an error for a player who is still joining: see state of hl.player_info.
---@param ent integer
---@param field hl.EntityField|hl.PlayerField|hl.WeaponField|integer
---@return any
function hl.get(ent, field) end

---Write a value. A vector takes three numbers.
---@param ent integer
---@param field hl.EntityField|hl.PlayerField|hl.WeaponField|integer
---@param ... any
function hl.set(ent, field, ...) end

---Read a value of the game rules.
---@param name hl.RulesField
---@return any
function hl.rules_get(name) end

---Write a value of the game rules.
---@param name string
---@param value any
function hl.rules_set(name, value) end

---Call handler after some seconds of game time, or again and again.
---@param seconds number
---@param handler fun()
---@param again boolean?
---@return integer
function hl.timer(seconds, handler, again) end

---Stop a timer. False when it had ended.
---@param id integer
---@return boolean
function hl.cancel_timer(id) end

---Call handler after a server setting changes.
---@param name string
---@param handler fun(name: string, old: string, new: string)
---@return integer
function hl.add_cvar_listener(name, handler) end

---Stop a cvar listener.
---@param id integer
---@return boolean
function hl.remove_cvar_listener(id) end

---A buffer that writes the bytes of engine messages.
---@param size integer?
---@param allow_overflow boolean?
---@return hl.Writer
function hl.writer(size, allow_overflow) end

---A buffer that reads the bytes of engine messages.
---@param bytes string
---@return hl.Reader
function hl.reader(bytes) end

---Make a command: name, right, help, usage, places ({'console','chat','server'}), plain, args_min and run(player, args). Player 0 is the server console. A plugin of addons/th only.
---@param spec table
function hl.command(spec) end

---The commands of all plugins: name, right, help, usage and plugin.
---@param place string?
---@return table
function hl.commands(place) end

---Answer a command, in the player's console or on the server's.
---@param player integer
---@param text string
function hl.reply(player, text) end

---The players a text names: part of a name, #userid, a SteamID, or with multiple=true also @all, @t, @ct, @spec, @alive, @dead, @me. A text in the form of an address matches no name. Options: alive, dead, bots, ignore_immunity, quiet. nil and why when there is nobody.
---@param admin integer
---@param text string
---@param options table?
---@return integer[]?, string?
function hl.find_target(admin, text, options) end

---The rights of a player.
---@param player integer
---@return string[]
function hl.rights(player) end

---Whether the player has the right.
---@param player integer
---@param right string
---@return boolean
function hl.has_right(player, right) end

---Give a connected player a right until they leave.
---@param player integer
---@param right string
function hl.add_right(player, right) end

---Take a right from a connected player until they leave.
---@param player integer
---@param right string
function hl.remove_right(player, right) end

---The entries in force: steam_id, ip, player_name or tag, group, can, and password (true or false).
---@return table[]
function hl.admins() end

---Add an entry as in admins.toml, until the map's plugins are loaded again.
---@param entry table
function hl.add_admin(entry) end

---Drop the entries a script added.
function hl.clear_admins() end

---JSON: decode(text) gives the value, or nil and where the text is wrong; encode(value, pretty) gives the text, or nil and where the value is wrong; valid(text); equals(a, b); array(t) marks a table as a list, so an empty one is written [] and not {}; null stands for a JSON null.
hl.json = {}
hl.json.null = nil ---@type lightuserdata

---Files in addons/th/data/<plugin>; configs: and scripting: paths read those folders. read, write, append, delete, rename, list, exists, size, time, mkdir, rmdir take a callback as the last argument while the game runs; open gives a handle at load time; pack and unpack make little endian numbers.
hl.file = {}

---Named values kept across restarts, shared by all plugins that use the name: get(key) gives the value and when it was last set; set(key, value, keep) (keep: never pruned; nil removes); touch, remove, prune(age in seconds), keys(start). Open it while the script loads.
---@param name string
---@return hl.Store
function hl.store(name) end

---A database of configs/databases.toml. query(sql, values, done) and transaction(queries, done) return at once and call done(result, err) on a later frame; values are bound, never part of the text; escape(text) for text that has to be.
---@param name string
---@return hl.Database
function hl.database(name) end

---Turns the statistics on and gives them. Call it while the script loads. key is steamid (default), name or ip; bots are left out unless bots is true.
---@param options {key: string?, bots: boolean?, max_entries: integer?, keep_days: integer?, formula: (fun(stats: table): number)?}?
---@return hl.Stats
function hl.stats(options) end

---Entries that take the place of admins.toml, such as from a database; with_file keeps the entries of the file too. nil gives the file back.
---@param list table[]?
---@param options {with_file: boolean?}?
function hl.set_admin_source(list, options) end

---Make a server setting: name, default, min, max, help, protected. The result has get, number, bool and set. A value the setting has stays.
---@param spec table
---@return table
function hl.cvar(spec) end

---A setting as text, nil when there is none.
---@param name string
---@return string?
function hl.get_cvar(name) end

---A setting as a number.
---@param name string
---@return number
function hl.cvar_number(name) end

---A setting as yes or no.
---@param name string
---@return boolean
function hl.cvar_bool(name) end

---Write a setting. False when there is none.
---@param name string
---@param value any
---@return boolean
function hl.set_cvar(name, value) end

---Whether there is a setting of this name.
---@param name string
---@return boolean
function hl.cvar_exists(name) end

---The flags of a setting.
---@param name string
---@return integer?
function hl.cvar_flags(name) end

---Write the flags of a setting.
---@param name string
---@param flags integer
---@return boolean
function hl.set_cvar_flags(name, flags) end

---The least and the most a setting holds.
---@param name string
---@return number?, number?
function hl.cvar_bounds(name) end

---Hold a setting between two values; nil for no limit.
---@param name string
---@param min number?
---@param max number?
---@return boolean
function hl.set_cvar_bounds(name, min, max) end

---The settings plugins made: name, value, default, help, plugin, min, max.
---@param plugin string?
---@return table[]
function hl.cvars(plugin) end

---Ask a player's game for a setting. The value is text from the player, nil when they leave or do not answer.
---@param player integer
---@param name string
---@param handler fun(player: integer, name: string, value: string?)
---@return boolean
function hl.query_cvar(player, name, handler) end

---Queue a server command with these arguments.
---@param name string
---@param ... any
function hl.server_command(name, ...) end

---Run the queued server commands now, where the server can.
function hl.server_exec() end

---Send a command to the player's game.
---@param player integer
---@param name string
---@param ... any
function hl.client_command(player, name, ...) end

---Run a command as if the player typed it.
---@param player integer
---@param name string
---@param ... any
---@return boolean
function hl.fake_command(player, name, ...) end

---player, userid, name, steam_id, ip, port, ping, loss, time (seconds since the connect), bot, hltv, state ('connecting' or 'playing'), team ('t', 'ct' or 'spectator') and alive. nil for no client.
---@param player integer
---@return table?
function hl.player_info(player) end

---The players in game. Filter: alive, team, bot, hltv, name, part (of a name), steam_id, ip, userid, and connecting=true for those still joining. With a list `into`, that one is written over and returned, and no new one is made.
---@param filter table?
---@param into table?
---@return integer[]
function hl.players(filter, into) end

---A key of the client's setinfo.
---@param player integer
---@param key string
---@return string
function hl.user_info(player, key) end

---Set a key of a client's info. A key that starts with * cannot be set.
---@param player integer
---@param key string
---@param value string
function hl.set_user_info(player, key, value) end

---What the player looks at: entity (0 is the world), x, y, z, hitgroup and distance.
---@param player integer
---@return table?
function hl.aim(player) end

---Who or what hurt the player last, the attacker's weapon and the hit group.
---@param player integer
---@return integer?, integer?, integer?
function hl.attacker(player) end

---Which hit groups an attacker can hit on a victim, a bit each (1 generic, 2 head, 4 chest, 8 stomach, 16 and 32 arms, 64 and 128 legs). 0 stands for every player, nil takes the setting back.
---@param attacker integer
---@param victim integer
---@param mask integer?
function hl.set_hit_zones(attacker, victim, mask) end

---The bits set_hit_zones set.
---@param attacker integer
---@param victim integer
---@return integer
function hl.hit_zones(attacker, victim) end

---The player's steps make no sound.
---@param player integer
---@param silent boolean
function hl.set_silent_steps(player, silent) end

---Whether the player's steps are silent.
---@param player integer
---@return boolean
function hl.silent_steps(player) end

---Whether receiver hears sender's voice, whatever the game says. nil gives it back to the game.
---@param receiver integer
---@param sender integer
---@param hears boolean?
function hl.set_listen(receiver, sender, hears) end

---What set_listen set.
---@param receiver integer
---@param sender integer
---@return boolean?
function hl.listens(receiver, sender) end

---A handle of the object now in this slot. Every call takes it in place of the number, and fails once the object is gone.
---@param ent integer
---@return lightuserdata
function hl.ref(ent) end

---Whether the object is there. False for the handle of a removed one.
---@param ent integer|lightuserdata
---@return boolean
function hl.valid(ent) end

---The entity number. An error for the handle of a removed object.
---@param ent integer|lightuserdata
---@return integer
function hl.ent(ent) end

---A line or box trace, as the game makes it. Options: hull ('point', 'human', 'large', 'head'), ignore, monsters, glass, model, box.
---@param from number[]
---@param to number[]
---@param options table?
---@return table
function hl.trace(from, to, options) end

---The result of the last trace, the game's or yours.
---@return table
function hl.last_trace() end

---What is at a point: -1 empty, -2 solid, -3 water, -4 slime, -5 lava, -6 sky.
---@param point number[]
---@return integer
function hl.point_contents(point) end

---Whether the eyes of ent see the target.
---@param ent integer
---@param target integer|number[]
---@return boolean
function hl.visible(ent, target) end

---The entities that fit all of class, targetname, target, model, owner, near with radius, box = {mins, maxs} and after, lowest number first.
---@param query table
---@return integer[]
function hl.find(query) end

---The entities of hl.find one by one; those removed on the way are left out.
---@param query table
---@return fun(): integer?
function hl.each(query) end

---The entities in use and the most there can be.
---@return integer, integer
function hl.entity_count() end

---One step towards yaw, up and down stairs, never off a ledge. Not for players.
---@param ent integer
---@param yaw number
---@param dist number
---@return boolean
function hl.walk_move(ent, yaw, dist) end

---Whether all of its box stands on something.
---@param ent integer
---@return boolean
function hl.on_floor(ent) end

---Puts it on the floor: 1 done, 0 no floor within 256 units, -1 inside something solid.
---@param ent integer
---@return integer
function hl.drop_to_floor(ent) end

---A variable of the engine: time, frametime, maxclients, maxentities, mapname, v_forward, deathmatch, coop or teamplay. Read only.
---@param name string
---@return any
function hl.global(name) end

---Forward, right and up of the angles {pitch, yaw, roll}.
---@param angles number[]
---@return number[], number[], number[]
function hl.angle_vectors(angles) end

---The angles of a direction.
---@param direction number[]
---@return number[]
function hl.vector_angles(direction) end

---The length of a vector.
---@param vector number[]
---@return number
function hl.length(vector) end

---The distance between two points or entities.
---@param a integer|number[]
---@param b integer|number[]
---@return number
function hl.distance(a, b) end

---A velocity of this speed the way the entity looks.
---@param ent integer
---@param speed number
---@return number[]
function hl.velocity_by_aim(ent, speed) end

---Whether the target is within the field of view. flat looks only at the direction on the ground.
---@param ent integer
---@param target integer|number[]
---@param flat boolean?
---@return boolean
function hl.in_view_cone(ent, target, flat) end

---Whether origin and speed are within the map's limits.
---@param ent integer
---@return boolean
function hl.in_world(ent) end

---Whether the boxes of two entities touch.
---@param a integer
---@param b integer
---@return boolean
function hl.intersects(a, b) end

---The middle of an entity's box, also for brush entities.
---@param ent integer
---@return number[]
function hl.center(ent) end

---Rays from 36 units below start to 36 above: x, y and distance of the nearest hit, and the low and high offsets that are as near, within give (20).
---@param start number[]
---@param angles number[]
---@param give number?
---@param ignore integer?
---@return table
function hl.trace_forward(start, angles, give, ignore) end

---The number, frame rate and ground speed of a model's sequence; nil when there is none.
---@param ent integer
---@param label string
---@return integer?, number?, number?
function hl.lookup_sequence(ent, label) end

---Turns bone controller 0 to 3, or 4, the mouth.
---@param ent integer
---@param index integer
---@param value number
function hl.set_controller(ent, index, value) end

---Mins and maxs that the model file names.
---@param ent integer
---@param sequence integer?
---@return number[], number[]
function hl.model_bounds(ent, sequence) end

---The number of a decal, or nil.
---@param name string
---@return integer?
function hl.decal_index(name) end

---The player looks from ent; without it from their own eyes again.
---@param player integer
---@param ent integer?
function hl.attach_view(player, ent) end

---The light pattern of style 0 to 63 for everybody, letters a (dark) to z (bright).
---@param style integer
---@param pattern string
function hl.light_style(style, pattern) end

---The command whose on_cmd_start runs: buttons, impulse, forwardmove, sidemove, upmove, msec, viewangles. nil at any other time.
---@param player integer
---@return table?
function hl.cmd(player) end

---In on_cmd_start, changes a field of the command before the move runs on it; viewangles takes three numbers. msec cannot change.
---@param player integer
---@param field string
---@param ... number
function hl.set_cmd(player, field, ...) end

---The view of a player: 'third_person', 'upleft', 'top', or 'none' for their own eyes. A camera object follows the player.
---@param player integer
---@param view string?
function hl.set_view(player, view) end

---The light of the map, letters a (dark) to z (bright), for one player or everybody. nil gives the map's own light.
---@param pattern string?
---@param player integer?
function hl.set_lights(pattern, player) end

---Moves a player's crosshair by these degrees, -25 to 25.
---@param player integer
---@param pitch number
---@param yaw number
function hl.crosshair(player, pitch, yaw) end

---Puts a decal on the world at a place, for one player or everybody.
---@param x number
---@param y number
---@param z number
---@param name string|integer
---@param player integer?
function hl.decal(x, y, z, name, player) end

---Creates an object: keys, fields, model, size={mins, maxs}, origin, angles, velocity, and the callbacks of on_object.
---@param class string
---@param spec table?
---@return integer
function hl.create(class, spec) end

---The functions touch(ent, other), think(ent), blocked(ent, other) and use(ent, activator, caller, use_type, value) of one object; hl.BLOCK stops the game's own. nil ends them; they end with the object.
---@param ent integer
---@param handlers table?
function hl.on_object(ent, handlers) end

---A player's voice: any of the words 'muted', 'all' (everybody hears them) and 'listen_all' (they hear everybody). No word gives it back to the game.
---@param player integer
---@param ... string
function hl.set_speak(player, ...) end

---The words that set_speak set.
---@param player integer
---@return string ...
function hl.speak(player) end

---Players get no knife from now on.
---@param on boolean
function hl.set_no_knives(on) end

---Whether set_no_knives is on.
---@return boolean
function hl.no_knives() end

---The values of a hostage (follow, id, next_use, last_use), an armoury item (item, count), a weapon box (weapon) or the planted bomb (explode_time, defuser). set_thing writes them.
---@param ent integer
---@return table?
function hl.thing(ent) end

---A weapon by number, class name or buy alias: id, name, alias, cost, class and slot.
---@param which integer|string
---@return table?
function hl.weapon_info(which) end

---The first entity of a class that a player owns.
---@param classname string
---@param owner integer
---@return integer?
function hl.find_by_owner(classname, owner) end

---Push a player and take health; kills at 0. Logged. False for a dead player.
---@param player integer
---@param damage integer?
---@param by integer?
---@return boolean
function hl.slap(player, damage, by) end

---Kill a player and log it.
---@param player integer
---@param by integer?
function hl.slay(player, by) end

---Drop a player and log it.
---@param player integer
---@param reason string?
---@param by integer?
function hl.kick(player, reason, by) end

---Ban a player, a SteamID or an address: minutes (0 for ever), reason, ip=true, by. Uses the server's ban lists and logs it.
---@param who integer|string
---@param options table?
---@return boolean
function hl.ban(who, options) end

---The player's language: setinfo lang when there are texts for it, else th.toml's language, else en. 0 is the server.
---@param player integer
---@return string
function hl.language(player) end

---The codes there are texts for.
---@return string[]
function hl.languages() end

---Whether there are texts in this language.
---@param code string
---@return boolean
function hl.has_language(code) end

---Whether a phrase exists, in en when no code is given.
---@param key string
---@param code string?
---@return boolean
function hl.has_phrase(key, code) end

---Add phrases from the script, over those of the files.
---@param code string
---@param texts table
function hl.add_phrases(code, texts) end

---The phrase in the player's language. {1}, {2} take the further arguments, {name} the keys of one table. A missing phrase is the key.
---@param player integer
---@param key string
---@param ... any
---@return string
function hl.t(player, key, ...) end

---A chat line from a phrase, each in the receiver's language. 0 is everybody.
---@param player integer
---@param key string
---@param ... any
function hl.say_t(player, key, ...) end

---As say_t, in the middle of the screen.
---@param player integer
---@param key string
---@param ... any
function hl.center_t(player, key, ...) end

---The wall clock in seconds since 1970.
---@return integer
function hl.clock() end

---A time as text in the server's time zone, with the % parts of strftime.
---@param format string?
---@param time integer?
---@return string
function hl.date(format, time) end

---The seconds of a local time: year, month, day, hour, min, sec.
---@param parts table
---@return integer?
function hl.mktime(parts) end

---Read a time written with %Y %m %d %H %M %S.
---@param text string
---@param format string?
---@return integer?
function hl.parse_time(text, format) end

---Seconds until mp_timelimit ends the map; nil without a limit.
---@return number?
function hl.time_left() end

---A length of time in words.
---@param seconds number
---@param player integer?
---@return string
function hl.time_length(seconds, player) end

---A timer: delay, run(timer), and name, count, player (stops when they leave), until_map_end, before_map_end (runs when this much time is left), after_map_start (runs this long after the start). Without count it repeats.
---@param spec table
---@return table
function hl.every(spec) end

---The first running timer of a name.
---@param name string
---@return table?
function hl.find_timer(name) end

---Stop timers by name or handle; how many there were.
---@param timer string|table
---@return integer
function hl.stop_timer(timer) end

---Give timers a new delay.
---@param timer string|table
---@param delay number
---@return integer
function hl.change_timer(timer, delay) end

---The byte that makes chat text normal.
function hl.DEFAULT() end

---The byte that gives chat text a team's color.
function hl.TEAM() end

---The byte that makes chat text green.
function hl.GREEN() end

---A chat line with color bytes; color 'red', 'blue' or 'grey' is what hl.TEAM shows. 0 is everybody.
---@param player integer
---@param text string
---@param color string?
function hl.chat_color(player, text, color) end

---Text on the screen: x, y (0 to 1, -1 centres), color, color2, effect, fxtime, hold, fadein, fadeout, channel 1 to 4 or slot (a name plugins share), big=true for director text. 0 is everybody.
---@param player integer
---@param text string
---@param options table?
function hl.hud(player, text, options) end

---Remove the text of a slot or channel.
---@param player integer
---@param slot string|integer
function hl.clear_hud(player, slot) end

---The window of the message of the day, with up to 1536 bytes.
---@param player integer
---@param text string
---@param title string?
function hl.motd(player, text, title) end

---Send a user message the game registered, as its bytes or as a list of its values; 0 is everybody. A wrong size or type is an error. listen = true lets a send inside a listener reach the listeners, and false keeps any send from listeners and blocks. reach: unreliable (one player), broadcast, or pvs and pas around origin.
---@param player integer
---@param name string
---@param data string|table?
---@param opts {listen: boolean?, reach: string?, origin: number[]?}?
---@return boolean
function hl.send_message(player, name, data, opts) end

---Listen to a message to players. Options: player, alive, dead, bots, once, where={[position]=value or function}, after, block. msg has name, id, dest, player, entity, origin and args(), get(i), set(i, value), type(i), count(), stop(). Returns a handle with stop() and start().
---@param name_or_id string|integer
---@param opts table|function
---@param handler fun(msg: table)?
---@return table
function hl.on_message(name_or_id, opts, handler) end

---Block a message: 'once', 'always', or nil to let it through again.
---@param name_or_id string|integer
---@param mode string?
function hl.block_message(name_or_id, mode) end

---'once' or 'always' when this plugin blocks the message.
---@param name_or_id string|integer
---@return string?
function hl.message_blocked(name_or_id) end

---The number of a message. The game's are there from the map start.
---@param name string
---@return integer?
function hl.message_id(name) end

---The name of a message.
---@param id integer
---@return string?
function hl.message_name(id) end

---Listen to the game log. Options: match, count, where={[position]=value or function}, once, block. line has text, args, quoted, players and stop(). Returns a handle with stop() and start().
---@param opts table|function
---@param handler fun(line: table)?
---@return table
function hl.on_log(opts, handler) end

---The name, userid, auth, team and player of a "name<userid><auth><team>" of a log line.
---@param text string
---@return table?
function hl.parse_log_player(text) end

---A line in the kill list of everybody.
---@param killer integer
---@param victim integer
---@param headshot boolean?
---@param weapon string?
function hl.death_message(killer, victim, headshot, weapon) end

---Tell everybody what an admin did, as a phrase key or text. The setting th_show_activity, else th.toml show_activity: 'name', 'anonymous' or 'off'.
---@param admin integer
---@param text string
---@param ... any
function hl.show_activity(admin, text, ...) end

---A line of the admin log: who, then what. Each value is cleaned of quotes and control bytes.
---@param admin integer
---@param what string
---@param ... any
function hl.log_admin(admin, what, ...) end

---Who a player is: kind (as identity.toml names it, 'steam' or 'hltv' without that file), protocol (47 or 48) and confirmed (Steam approved the id). Never trust an id for anything that matters unless confirmed is true. nil for a bot and for no client. Example: local who = hl.identity(p); if who and who.confirmed then end
---@param player integer
---@return table?
function hl.identity(player) end

---The userid of who has this number now; nil when nobody has it. Cheaper than hl.player_info.
---@param player integer
---@return integer?
function hl.userid(player) end

---Whether a setting is safe to show and change: "secret" for a password, a key or one that names a file, folder or download place (ask the highest right, never show it), "rights" for one that decides who has rights, else nil.
---@param name string
---@return string?
function hl.cvar_secrecy(name) end

---A menu: title, items ({text= (a string, or a function(player, item) asked only when its page is shown), right=, enabled=, hide=, on_select=, ...} or {blank=true} or {label=}), on_select(player, item, index, menu), on_close(player, reason, menu), exit, page_size, hide. It has show(player, seconds?, page?), close(player) and add(item). Reasons: exit, replaced, dead, left, timeout, closed, map, gone.
---@param spec table
---@return table
function hl.menu(spec) end

---The menu of this plugin the player has open, and its page.
---@param player integer
---@return table?, integer?
function hl.menu_open(player) end

---A menu of players: title, players (a filter of hl.players), on_select(player, target, menu), on_close.
---@param spec table
---@return table
function hl.player_menu(spec) end

---A compiled pattern of the Rust regex form (no look-around, no back references). flags: i, m, s, x, U. nil and why when the pattern is wrong or too large.
---@param pattern string
---@param flags string?
---@return hl.Regex?, string?
function hl.regex(pattern, flags) end

---The text with every character that means something in a pattern escaped.
---@param text string
---@return string
function hl.regex_escape(text) end

---The text in capitals, in every alphabet.
---@param text string
---@return string
function hl.upper(text) end

---The text in small letters, in every alphabet.
---@param text string
---@return string
function hl.lower(text) end

---Each word with a capital first letter and small ones after it.
---@param text string
---@return string
function hl.title(text) end

---How many characters the text has.
---@param text string
---@return integer
function hl.utf8_len(text) end

---The characters first to last, counted as string.sub counts bytes.
---@param text string
---@param first integer
---@param last integer?
---@return string
function hl.utf8_sub(text, first, last) end

---The longest start of the text that is at most bytes long and ends on a whole character.
---@param text string
---@param bytes integer
---@return string
function hl.utf8_cut(text, bytes) end

---Whether every character is of the class: letter, upper, lower, digit, alnum, space, punct, symbol or control.
---@param text string
---@param class string
---@return boolean
function hl.is_text(text, class) end

---The md5, sha1, sha256, crc32, sha3_224 to sha3_512 or keccak_224 to keccak_512 of the text, in hexadecimal. md5 and sha1 are not safe for passwords or signatures.
---@param kind string
---@param text string
---@return string
function hl.hash(kind, text) end

---The hash of a file, with paths as hl.file takes them. Without done it works only while the script loads.
---@param kind string
---@param path string
---@param done fun(hash: string?, err: string?)?
---@return string?, string?
function hl.hash_file(kind, path, done) end

---Where a player or address is, from a .mmdb file in addons/th/data: code, code3, country, continent_code, continent, region_code, region, city, time_zone, latitude, longitude. Names in the player's language where the file has it. nil without a file or an entry.
---@param who integer|string
---@param language string?
---@return table?
function hl.geo(who, language) end

---Kilometres between two places (players, addresses or results of hl.geo).
---@param a table|integer|string
---@param b table|integer|string
---@return number?
function hl.geo_distance(a, b) end

---A tcp or udp connection, without waiting. Off unless the owner sets network for the plugin in plugins.toml.
---@param spec {type: string?, host: string, port: integer, timeout: number?, on_connect: fun(s: hl.Socket)?, on_data: fun(s: hl.Socket, bytes: string)?, on_close: fun(s: hl.Socket, err: string?)?}
---@return hl.Socket?, string?
function hl.socket(spec) end

---Web requests that do not hold up the game. done(response, err) gets a table with status, headers and body. The plugin's network setting must allow the host.
hl.http = {}

---Offer a library that other plugins call. Only while the script loads.
---@param name string
---@param functions table<string, function>
function hl.provide(name, functions) end

---The library of another plugin. Its functions take and give plain values: numbers, texts, booleans, tables of them and handles.
---@param name string
---@param options {optional: boolean?}?
---@return table?, string?
function hl.use(name, options) end

---An event of the plugins' own, to fire. With stop, a listener may end it.
---@param name string
---@param options {stop: boolean?}?
---@return hl.Event
function hl.event(name, options) end

---Hear an event of plugins; higher priority first. Return a value to answer, or hl.BLOCK, value to stop it. Only while the script loads.
---@param name string
---@param handler fun(...): any
---@param options {priority: number?}?
function hl.on_event(name, handler, options) end

---Values all plugins see, by name: hl.shared.name = value, nil removes. They are copied when set and when read.
hl.shared = {}

---In a function of hl.provide or a listener of hl.on_event: the plugin that called or fired; nil elsewhere.
---@return string?
function hl.caller() end

---The plugins of addons/th: name, title, version, author, status (running, paused or failed), provides, error.
---@return table[]
function hl.plugins() end

---The entry of hl.plugins() of one plugin.
---@param name string
---@return table?
function hl.plugin_info(name) end

---@class hl.File
local File = {}

---@class hl.Store
local Store = {}

---@class hl.Database
local Database = {}

---@class hl.Regex
local Regex = {}

---@class hl.Socket
local Socket = {}

---@class hl.Event
local Event = {}

---@class hl.Stats
local Stats = {}

---@class hl.Task
local Task = {}

---The keys a player holds, in the fields `button` and `oldbuttons`, and for `hl.move_bot`.
hl.BUTTON = {
  ATTACK = 1, ---Fire.
  JUMP = 2, ---Jump.
  DUCK = 4, ---Crouch.
  FORWARD = 8, ---Walk forward.
  BACK = 16, ---Walk back.
  USE = 32, ---Use.
  CANCEL = 64, ---Cancel.
  LEFT = 128, ---Turn left with a key.
  RIGHT = 256, ---Turn right with a key.
  MOVELEFT = 512, ---Step left.
  MOVERIGHT = 1024, ---Step right.
  ATTACK2 = 2048, ---Second fire.
  RUN = 4096, ---Walk slowly.
  RELOAD = 8192, ---Reload.
  ALT1 = 16384, ---An extra key.
  SCORE = 32768, ---The scoreboard is open.
}

---Kinds of damage, for `hl.damage` and the damage events.
hl.DMG = {
  GENERIC = 0, ---No kind.
  CRUSH = 1, ---Crushed by an object.
  BULLET = 2, ---Shot.
  SLASH = 4, ---Cut.
  BURN = 8, ---Burned.
  FREEZE = 16, ---Frozen.
  FALL = 32, ---Fell.
  BLAST = 64, ---Explosion.
  CLUB = 128, ---Hit by a blunt weapon.
  SHOCK = 256, ---Electric shock.
  SONIC = 512, ---Sound.
  ENERGYBEAM = 1024, ---Laser.
  NEVERGIB = 4096, ---The body never breaks up.
  ALWAYSGIB = 8192, ---The body always breaks up.
  DROWN = 16384, ---Drowning.
  PARALYZE = 32768, ---Paralyzed.
  NERVEGAS = 65536, ---Nerve gas.
  POISON = 131072, ---Poison.
  RADIATION = 262144, ---Radiation.
  DROWNRECOVER = 524288, ---Gets its breath back.
  ACID = 1048576, ---Acid.
  SLOWBURN = 2097152, ---Burns slowly.
  SLOWFREEZE = 4194304, ---Freezes slowly.
  MORTAR = 8388608, ---Mortar.
  EXPLOSION = 16777216, ---HE grenade.
}

---The bits of the field `flags`.
hl.FLAG = {
  FLY = 1, ---Flies.
  SWIM = 2, ---Swims.
  CONVEYOR = 4, ---Moves what stands on it.
  CLIENT = 8, ---A player.
  INWATER = 16, ---In water.
  MONSTER = 32, ---A monster.
  GODMODE = 64, ---Takes no damage.
  NOTARGET = 128, ---Monsters do not see it.
  ONGROUND = 512, ---Stands on something.
  PARTIALGROUND = 1024, ---Stands on an edge.
  WATERJUMP = 2048, ---Jumps out of water.
  FROZEN = 4096, ---A player who cannot move.
  FAKECLIENT = 8192, ---A bot.
  DUCKING = 16384, ---Crouches.
  FLOAT = 32768, ---Floats on water.
  ALWAYSTHINK = 2097152, ---Thinks every frame.
  BASEVELOCITY = 4194304, ---Is carried by something that moves.
  MONSTERCLIP = 8388608, ---Stops only at walls for monsters.
  ONTRAIN = 16777216, ---Controls a train.
  SPECTATOR = 67108864, ---A spectator.
  CUSTOMENTITY = 536870912, ---A beam.
  KILLME = 1073741824, ---Is removed at the end of the frame.
  DORMANT = 2147483648, ---Out of the game for now.
}

---How an entity moves, in the field `movetype`.
hl.MOVE = {
  NONE = 0, ---Stays where it is.
  WALK = 3, ---A player.
  STEP = 4, ---Walks in steps, as a monster.
  FLY = 5, ---Flies, stops at walls.
  TOSS = 6, ---Falls and stops on the ground.
  PUSH = 7, ---Pushes what is in its way, as a door.
  NOCLIP = 8, ---Goes through everything.
  FLYMISSILE = 9, ---Flies, hit at a larger box.
  BOUNCE = 10, ---Falls and bounces.
  BOUNCEMISSILE = 11, ---Flies straight and bounces.
  FOLLOW = 12, ---Goes along with `aiment`.
  PUSHSTEP = 13, ---A box that players push.
}

---What an entity stops, in the field `solid`.
hl.SOLID = {
  NOT = 0, ---Nothing.
  TRIGGER = 1, ---Nothing, but it is told of touches.
  BBOX = 2, ---Everything, with its box.
  SLIDEBOX = 3, ---As `BBOX`, but not what stands on it.
  BSP = 4, ---Everything, with its exact form. For parts of the map.
}

---How an entity is drawn, in the field `rendermode`. `renderamt` is the strength, 0 to 255.
hl.RENDER = {
  NORMAL = 0, ---As it is.
  COLOR = 1, ---In one color.
  TEXTURE = 2, ---See-through.
  GLOW = 3, ---A glow of one size at every distance. For sprites.
  ALPHA = 4, ---With holes, for textures that have them.
  ADD = 5, ---Shines. Best for sprites and beams.
}

---An extra effect, in the field `renderfx`.
hl.RENDERFX = {
  NONE = 0, ---None.
  PULSE_SLOW = 1, ---Pulses slowly.
  PULSE_FAST = 2, ---Pulses fast.
  PULSE_SLOW_WIDE = 3, ---Pulses slowly and strongly.
  PULSE_FAST_WIDE = 4, ---Pulses fast and strongly.
  FADE_SLOW = 5, ---Fades away slowly.
  FADE_FAST = 6, ---Fades away fast.
  SOLID_SLOW = 7, ---Appears slowly.
  SOLID_FAST = 8, ---Appears fast.
  STROBE_SLOW = 9, ---Blinks slowly.
  STROBE_FAST = 10, ---Blinks fast.
  STROBE_FASTER = 11, ---Blinks faster.
  FLICKER_SLOW = 12, ---Flickers slowly.
  FLICKER_FAST = 13, ---Flickers fast.
  NO_DISSIPATION = 14, ---Does not get weaker with the distance.
  DISTORT = 15, ---Shakes.
  HOLOGRAM = 16, ---Shakes, and is weaker far away.
  EXPLODE = 18, ---Grows.
  GLOWSHELL = 19, ---A shell of `rendercolor` around the model. `renderamt` is its size.
}

---The bits of the field `effects`.
hl.EFFECT = {
  BRIGHTFIELD = 1, ---A cloud of particles.
  MUZZLEFLASH = 2, ---The flash of a shot.
  BRIGHTLIGHT = 4, ---A bright light above it.
  DIMLIGHT = 8, ---The flashlight of a player.
  INVLIGHT = 16, ---Takes its light from the ceiling.
  NOINTERP = 32, ---Jumps to its next place without a slide.
  LIGHT = 64, ---A light around it.
  NODRAW = 128, ---Not drawn.
  ALWAYS_SENT = 2048, ---Sent to players who are not near it too.
  OWNER_ONLY = 4096, ---Only its owner sees it.
  NOT_OWNER = 8192, ---Its owner does not see it.
}

---Sound channels, for `hl.sound`. A new sound ends the one on the same channel of the same entity.
hl.CHANNEL = {
  AUTO = 0, ---Any free channel.
  WEAPON = 1, ---Weapons.
  VOICE = 2, ---Voices.
  ITEM = 3, ---Items.
  BODY = 4, ---Steps and the body.
  STREAM = 5, ---Long sounds.
  STATIC = 6, ---Never replaced by another sound.
}

---Hit groups, in the damage events and in a trace.
hl.HIT = {
  GENERIC = 0, ---No part.
  HEAD = 1, ---Head.
  CHEST = 2, ---Chest.
  STOMACH = 3, ---Stomach.
  LEFTARM = 4, ---Left arm.
  RIGHTARM = 5, ---Right arm.
  LEFTLEG = 6, ---Left leg.
  RIGHTLEG = 7, ---Right leg.
  SHIELD = 8, ---The shield.
}

---What is at a place, from `hl.point_contents`.
hl.CONTENTS = {
  EMPTY = -1, ---Air.
  SOLID = -2, ---Wall.
  WATER = -3, ---Water.
  SLIME = -4, ---Slime.
  LAVA = -5, ---Lava.
  SKY = -6, ---Sky.
}

---Whether an entity lives, in the field `deadflag`.
hl.DEAD = {
  NO = 0, ---Alive.
  DYING = 1, ---Falls.
  DEAD = 2, ---Dead.
  RESPAWNABLE = 3, ---Dead, and may spawn again.
}

---Weapon numbers, in the field `weapon_id`.
hl.WEAPON = {
  P228 = 1, ---`weapon_p228`.
  SCOUT = 3, ---`weapon_scout`.
  HEGRENADE = 4, ---`weapon_hegrenade`.
  XM1014 = 5, ---`weapon_xm1014`.
  C4 = 6, ---`weapon_c4`.
  MAC10 = 7, ---`weapon_mac10`.
  AUG = 8, ---`weapon_aug`.
  SMOKEGRENADE = 9, ---`weapon_smokegrenade`.
  ELITE = 10, ---`weapon_elite`.
  FIVESEVEN = 11, ---`weapon_fiveseven`.
  UMP45 = 12, ---`weapon_ump45`.
  SG550 = 13, ---`weapon_sg550`.
  GALIL = 14, ---`weapon_galil`.
  FAMAS = 15, ---`weapon_famas`.
  USP = 16, ---`weapon_usp`.
  GLOCK18 = 17, ---`weapon_glock18`.
  AWP = 18, ---`weapon_awp`.
  MP5N = 19, ---`weapon_mp5navy`.
  M249 = 20, ---`weapon_m249`.
  M3 = 21, ---`weapon_m3`.
  M4A1 = 22, ---`weapon_m4a1`.
  TMP = 23, ---`weapon_tmp`.
  G3SG1 = 24, ---`weapon_g3sg1`.
  FLASHBANG = 25, ---`weapon_flashbang`.
  DEAGLE = 26, ---`weapon_deagle`.
  SG552 = 27, ---`weapon_sg552`.
  AK47 = 28, ---`weapon_ak47`.
  KNIFE = 29, ---`weapon_knife`.
  P90 = 30, ---`weapon_p90`.
}

---Lines of text on the screen, sent only when they change. In spec: lines, x and y (0 to 1, -1 centres), color, hidden=true, and name (the slot of hl.hud). A line is a text, or a table: name, kind, label, and value for the start. Kinds: 'text'; 'number' (format, as of string.format); 'bar' (max (100), width (20), full ('|'), empty ('.'), show=true adds the number); 'time' (seconds to count down, or up with up=true); 'list' (limit (8)). A player has room for four texts at the same time, those of hl.hud and of other plugins included. Bots get none.
---@param spec table
---@return Panel
function hl.ui.panel(spec) end

---Changes a line for one player, or for everybody with 0, which also takes back what was set for single players. false hides the line; nil gives a player the value of everybody again.
---@param player integer
---@param line string
---@param value any
function Panel:set(player, line, value) end

---Shows the panel to one player, or to everybody.
---@param player integer?
function Panel:show(player) end

---Hides the panel from one player, or from everybody.
---@param player integer?
function Panel:hide(player) end

---Another color for one player, or for everybody with 0.
---@param player integer
---@param color number[]?
function Panel:color(player, color) end

---Ends the panel.
function Panel:remove() end

---The round clock counts down from these seconds. 0 is everybody.
---@param player integer
---@param seconds number
function hl.ui.timer(player, seconds) end

---The money on the screen, without a change of what the player has.
---@param player integer
---@param amount number
---@param flash boolean?
function hl.ui.money(player, amount, flash) end

---The row of a player on the scoreboard: frags, deaths, team ('t', 'ct' or 'spectator'), and the signs dead, bomb and vip. What you leave out is as in the game. to is the one player who sees it.
---@param player integer
---@param options table?
function hl.ui.score(player, options) end

---The points of 't' or 'ct' on the scoreboard.
---@param team string
---@param score integer
---@param to integer?
function hl.ui.team_score(team, score, to) end

---The icon beside the round clock, by its name in sprites/hud.txt, such as 'bombticking'. Options: alpha (255) and flash, the seconds between two flashes. Without an icon it goes.
---@param player integer
---@param icon string?
---@param options table?
function hl.ui.objective(player, icon, options) end

---The line at the bottom left, where the game shows whom you aim at.
---@param player integer
---@param text string
function hl.ui.status(player, text) end

---Hides parts of the HUD until the map ends: 'weapons' (with the ammo), 'flashlight', 'health' (with the armor), 'timer', 'money' and 'crosshair'. Each call names all that is hidden; an empty list shows everything.
---@param player integer
---@param parts string|string[]
function hl.ui.hide(player, parts) end

---A sprite or a model in the world that only some players see. In spec: at ({x, y, z}, or an object to follow), sprite or model, to (as in hl.show_only; a function is asked again all the time), height (45 above an object), scale, alpha (255), frame, color, mode ('additive', 'solid' or 'glow'), through_walls=true, and with that same_size=true, which keeps its size on the screen. Above a dead player it waits. It ends with the object or the map. At most 256 for a plugin; through_walls takes one for each player who sees it.
---@param spec table
---@return Marker
function hl.ui.marker(spec) end

---To another place or object.
---@param at number[]|integer|userdata
function Marker:move(at) end

---Other players see it, as in hl.show_only.
---@param who integer|integer[]|string|function|nil
function Marker:show_to(who) end

---Changes color, scale, alpha, frame or height.
---@param name string
---@param value any
function Marker:set(name, value) end

---False once it was removed or what it followed is gone.
---@return boolean
function Marker:is_valid() end

---Takes it away.
function Marker:remove() end

---Models or sprites to choose from with the mouse. In spec: items, title, on_select(player, item, index, screen), on_close(player, reason, screen), seconds (closes by itself), stay=true (a choice does not close it), color (of what the mouse is on), cursor (a sprite), cursor_scale (0.1), and camera = {origin=, angles=}. Without a camera it looks from the player to where there is room. An item: model or sprite, text (shown below when the mouse is on it), x and y (-1 to 1 of the screen; side by side without them), distance (100), width and height (the part that takes the click), angles, sequence, skin, body, scale, stay, on_select(player, item, index, screen), and what you add yourself. The reasons: 'exit' (the second mouse button), 'closed', 'replace', 'dead', 'time' and 'gone'.
---@param spec table
---@return Screen
function hl.ui.screen(spec) end

---Opens it for a player, who stands still and cannot shoot until it closes, but can be hurt. False for a bot.
---@param player integer
---@return boolean
function Screen:show(player) end

---Closes it for a player.
---@param player integer
function Screen:close(player) end

---Whether the player is at this screen.
---@param player integer
---@return boolean
function Screen:is_open(player) end

---A beam between two places. At an entity it follows the entity. Options: color, sprite, life, width (2), noise (0 to 255, a shaking line), speed (moves the sprite along), brightness.
---@param from integer|number[]
---@param to integer|number[]
---@param options table?
function hl.fx.beam(from, to, options) end

---A ring that grows to this radius. Options: shape ('cylinder', 'disk' or 'torus'), color, sprite, life, width (16, its height), noise, speed, brightness.
---@param at integer|number[]
---@param radius number
---@param options table?
function hl.fx.ring(at, radius, options) end

---A tail behind a moving entity. Options: color, sprite, life (how long the tail is, in seconds), width (4), brightness.
---@param ent integer
---@param options table?
function hl.fx.trail(ent, options) end

---Ends the beams and the trail of an entity.
---@param ent integer
---@param options table?
function hl.fx.stop_beams(ent, options) end

---An explosion, without damage. Options: sprite, scale (2.5), fps (15), and light, sound and particles, which false turns off.
---@param at integer|number[]
---@param options table?
function hl.fx.explosion(at, options) end

---Plays a sprite once. Options: sprite, scale, brightness.
---@param at integer|number[]
---@param options table?
function hl.fx.sprite(at, options) end

---A sprite that fades away. Options: sprite, life, scale, brightness.
---@param at integer|number[]
---@param options table?
function hl.fx.glow(at, options) end

---A puff of smoke that rises. Options: sprite, scale (2), fps (10).
---@param at integer|number[]
---@param options table?
function hl.fx.smoke(at, options) end

---Flames over an area. Options: sprite, radius (60), count (10), life (2).
---@param at integer|number[]
---@param options table?
function hl.fx.fire(at, options) end

---Lights up the place. Options: color, radius (200), life, decay (units the radius loses each second).
---@param at integer|number[]
---@param options table?
function hl.fx.light(at, options) end

---Sparks.
---@param at integer|number[]
---@param options table?
function hl.fx.sparks(at, options) end

---Dust and the sound of a bullet that hits a wall.
---@param at integer|number[]
---@param options table?
function hl.fx.gunshot(at, options) end

---The flash and the sound of a bullet that bounces off. Options: scale.
---@param at integer|number[]
---@param options table?
function hl.fx.ricochet(at, options) end

---The splash of a teleport.
---@param at integer|number[]
---@param options table?
function hl.fx.teleport(at, options) end

---Blood. Options: scale (10), palette (247, red).
---@param at integer|number[]
---@param options table?
function hl.fx.blood(at, options) end

---The streak of a bullet.
---@param from integer|number[]
---@param to integer|number[]
---@param options table?
function hl.fx.tracer(from, to, options) end

---Particles that fly apart. Options: radius (50), life, palette (250).
---@param at integer|number[]
---@param options table?
function hl.fx.burst(at, options) end

---Streaks that fly to the place. Options: radius (100), count (40), life (0.5).
---@param at integer|number[]
---@param options table?
function hl.fx.implosion(at, options) end

---Sprites thrown from one place towards another. Options: sprite, count (10), life, scale (0.5), speed (100), spread (50).
---@param from integer|number[]
---@param to integer|number[]
---@param options table?
function hl.fx.fountain(from, to, options) end

---A dotted line. Good for showing an area while you build. Options: color, life.
---@param from integer|number[]
---@param to integer|number[]
---@param options table?
function hl.fx.line(from, to, options) end

---A dotted box between two corners. Options: color, life.
---@param mins integer|number[]
---@param maxs integer|number[]
---@param options table?
function hl.fx.box(mins, maxs, options) end

---Pieces of a model that fall. Options: count (10), life (2.5), material ('glass', 'metal', 'flesh', 'wood' or 'concrete', for the sound), size, velocity, spread (100).
---@param at integer|number[]
---@param model string
---@param options table?
function hl.fx.break_model(at, model, options) end

---One model that flies and falls. Options: velocity, yaw, life (2.5).
---@param at integer|number[]
---@param model string
---@param options table?
function hl.fx.throw_model(at, model, options) end

---A sprite above a player's head. Options: life (2), height (35).
---@param player integer
---@param sprite string
---@param options table?
function hl.fx.icon(player, sprite, options) end

---Takes away the sprites above a player's head.
---@param player integer
---@param options table?
function hl.fx.stop_icons(player, options) end

---Any other effect, as the bytes of its message. See hl.file.pack. Options: at, a place: only those who could see it get it.
---@param bytes string
---@param options table?
function hl.fx.raw(bytes, options) end

---Colors the screen and clears it again. Options: color (black), alpha (255), seconds (1, how long the change takes), hold (0), out = true to go from clear to the color, stay = true to keep it until the next fade.
---@param player integer
---@param options table?
function hl.screen.fade(player, options) end

---Shakes the screen. Options: strength (4, at most 7.9), seconds (1, at most 7.9), speed (40).
---@param player integer
---@param options table?
function hl.screen.shake(player, options) end

---The bar that fills, as while defusing. 0 or nothing takes it away.
---@param player integer
---@param seconds integer?
function hl.screen.progress(player, seconds) end

---An icon at the left of the screen, such as 'dmg_heat', 'dmg_cold', 'buyzone' or 'c4'. Options: color, flash = true. false takes it away.
---@param player integer
---@param name string
---@param options table|false?
function hl.screen.icon(player, name, options) end

---Ends the task at its current wait.
function Task:stop() end

---The numbers of a player: scope life, round (default), map or rank; weapon 0 or nil is all. Fields: kills, deaths, headshots, team_kills, shots, hits, damage, plants, explosions, defuse_attempts, defuses, body.
---@param player integer
---@param scope string?
---@param weapon integer?
---@return table?
function Stats.get(player, scope, weapon) end

---What the player did to one victim this life (0: all); weapon is that of a kill, else 0.
---@param player integer
---@param victim integer?
---@return table?
function Stats.victim(player, victim) end

---What one attacker did to the player this life (0: all); weapon is that of a kill, else 0.
---@param player integer
---@param attacker integer?
---@return table?
function Stats.attacker(player, attacker) end

---Forgets the numbers of the player's life, round and map; saved records stay.
---@param player integer
function Stats.reset(player) end

---The player's place among the saved records.
---@param player integer
---@return {place: integer, name: string, id: string, score: number, stats: table}?
function Stats.rank(player) end

---The best records from a place on; 15 from place 1 by default.
---@param count integer?
---@param from integer?
---@return table[]
function Stats.top(count, from) end

---How many records are saved.
---@return integer
function Stats.ranked() end

---Removes every saved record.
function Stats.clear_ranks() end

---damage(attacker, victim, damage, weapon, hitplace, team_attack), death(killer, victim, weapon, hitplace, team_kill), grenade(player, entity, weapon), planting(player), planted(player), exploded(planter, defuser), defusing(player), defused(player).
---@param event string
---@param handler function
function Stats.on(event, handler) end

---A weapon of the script's own, from number 33 on; the same name gives the same number; nil when there is no room.
---@param name string
---@param options {melee: boolean?, log_name: string?}?
---@return integer?
function Stats.custom_weapon(name, options) end

---Counts a shot of a script's weapon.
---@param weapon integer
---@param player integer
function Stats.weapon_shot(weapon, player) end

---Counts damage the script dealt itself, and the kill when the victim is dead. Not for damage the server sees.
---@param weapon integer
---@param attacker integer
---@param victim integer
---@param damage integer
---@param hitplace integer?
function Stats.weapon_damage(weapon, attacker, victim, damage, hitplace) end

---The name of a weapon by number, and whether it is melee.
---@param id integer
---@return {id: integer, name: string, log_name: string, melee: boolean}?
function Stats.weapon(id) end

---What the map is about.
---@return {bomb: boolean?, hostage: boolean?, vip: boolean?, escape: boolean?}
function Stats.map_objectives() end

---The value of a JSON text, or nil and where it is wrong.
---@param text string
---@return any
function hl.json.decode(text) end

---The text of a value, or nil and where it is wrong.
---@param value any
---@param pretty boolean?
---@return string?
function hl.json.encode(value, pretty) end

---Whether the text is JSON.
---@param text string
---@return boolean
function hl.json.valid(text) end

---Whether two values give the same text.
---@param a any
---@param b any
---@return boolean
function hl.json.equals(a, b) end

---Marks a table as a list, so an empty one is written [].
---@param list table?
---@return table
function hl.json.array(list) end

---The bytes of a file.
---@param path string
---@param done function?
---@return string?
function hl.file.read(path, done) end

---Writes a file anew; the old one stays until the new one is whole.
---@param path string
---@param data string
---@param done function?
---@return boolean?
function hl.file.write(path, data, done) end

---Adds to the end of a file.
---@param path string
---@param data string
---@param done function?
---@return boolean?
function hl.file.append(path, data, done) end

---Removes a file.
---@param path string
---@param done function?
---@return boolean?
function hl.file.delete(path, done) end

---Renames a file.
---@param from string
---@param to string
---@param done function?
---@return boolean?
function hl.file.rename(from, to, done) end

---The names in a folder; a folder ends with /.
---@param path string?
---@param done function?
---@return string[]?
function hl.file.list(path, done) end

---"file", "folder" or false.
---@param path string
---@param done function?
---@return string|false
function hl.file.exists(path, done) end

---The bytes a file has.
---@param path string
---@param done function?
---@return integer?
function hl.file.size(path, done) end

---When a file was last written, in seconds since 1970.
---@param path string
---@param done function?
---@return integer?
function hl.file.time(path, done) end

---Makes a folder.
---@param path string
---@param done function?
---@return boolean?
function hl.file.mkdir(path, done) end

---Removes an empty folder.
---@param path string
---@param done function?
---@return boolean?
function hl.file.rmdir(path, done) end

---A handle: r, w, a, r+ or w+. Only while the map loads.
---@param path string
---@param mode string?
---@return hl.File?
function hl.file.open(path, mode) end

---Numbers (i8, u8, i16, u16, i32, u32, f32) as little endian bytes.
---@param kind string
---@param ... number
---@return string
function hl.file.pack(kind, ...) end

---The numbers in the bytes.
---@param kind string
---@param bytes string
---@param place integer?
---@param count integer?
---@return number|number[]
function hl.file.unpack(kind, bytes, place, count) end

---The next bytes.
---@param bytes integer?
---@return string?
function File:read(bytes) end

---The next line.
---@return string?
function File:line() end

---For a for loop over the lines.
---@return function
function File:lines() end

---Writes the texts.
---@param ... string
---@return boolean?
function File:write(...) end

---Moves from set, cur or end and gives the place.
---@param whence string?
---@param offset integer?
---@return integer?
function File:seek(whence, offset) end

---The place.
---@return integer?
function File:tell() end

---Whether the end is reached.
---@return boolean
function File:eof() end

---Writes what is held back.
---@return boolean?
function File:flush() end

---Ends the handle.
---@return boolean?
function File:close() end

---Reads binary numbers.
---@param kind string
---@param count integer?
---@return number|number[]?
function File:read_num(kind, count) end

---Writes binary numbers.
---@param kind string
---@param ... number
---@return boolean?
function File:write_num(kind, ...) end

---The value and when it was last set.
---@param key string
---@return any, integer?
function Store:get(key) end

---Keeps a value; nil removes it; keep: never pruned.
---@param key string
---@param value any
---@param keep boolean?
---@return boolean?
function Store:set(key, value, keep) end

---Makes a value new.
---@param key string
---@return boolean
function Store:touch(key) end

---Removes a value.
---@param key string
---@return boolean
function Store:remove(key) end

---Removes what was not set for age seconds.
---@param age integer
---@return integer
function Store:prune(age) end

---The keys that begin with start.
---@param start string?
---@return string[]
function Store:keys(start) end

---Runs a query; result has rows, columns, affected, insert_id and sets.
---@param sql string
---@param values table?
---@param done fun(result: table?, err: string?)?
---@return boolean?
function Database:query(sql, values, done) end

---Runs all queries or none.
---@param queries table
---@param done fun(results: table[]?, err: string?)?
---@return boolean?
function Database:transaction(queries, done) end

---The text made safe between quotes.
---@param text string
---@return string?
function Database:escape(text) end

---The first match: [0] the whole, [n] and name the groups, from and to its bytes.
---@param text string
---@param start integer?
---@return table?
function Regex:match(text, start) end

---Whether the text holds a match.
---@param text string
---@return boolean
function Regex:test(text) end

---Every match, as match gives them.
---@param text string
---@param limit integer?
---@return table[]
function Regex:all(text, limit) end

---The text with matches replaced, and how many. In a text $1 and ${name} are the groups; a function gets each match.
---@param text string
---@param with string|fun(m: table): string?
---@param limit integer?
---@return string, integer
function Regex:replace(text, with, limit) end

---Queue bytes to send.
---@param bytes string
---@return boolean?, string?
function Socket:send(bytes) end

---Close after what was queued is sent. No callback runs after it.
---@return nil
function Socket:close() end

---Call every listener; gives their answers as {plugin=, value=} and whether one stopped the event.
---@param ... any
---@return table[], boolean
function Event:fire(...) end

---Fetches a page. Options: headers, timeout.
---@param url string
---@param options table?
---@param done fun(response: table?, err: string?)
---@return boolean?, string?
function hl.http.get(url, options, done) end

---Fetches only the status and the headers.
---@param url string
---@param options table?
---@param done fun(response: table?, err: string?)
---@return boolean?, string?
function hl.http.head(url, options, done) end

---Sends a DELETE.
---@param url string
---@param options table?
---@param done fun(response: table?, err: string?)
---@return boolean?, string?
function hl.http.delete(url, options, done) end

---A page for the information window. In spec: html (a text, or a function(player, page) that gives one each time the page is shown), on_submit(player, form, page), title, minutes (10) until the link closes, and scripts=true, without which nothing in a page runs. form has the fields of a <form method=post> as texts, by name: a player can send anything, so check them. What on_submit returns is the page from then on; without a text, html makes it again. At most 128 KiB, and 256 open pages for a plugin.
---@param spec table
---@return Page
function hl.web.page(spec) end

---Whether the owner turned web pages on, or nil and why not.
---@return boolean?, string?
function hl.web.is_on() end

---A text that stands in a page as it is. Use it for every name and everything a player wrote.
---@param text any
---@return string
function hl.web.escape(text) end

---Opens the page for a player, or gives nil and why not. It closes when the player leaves, and with the map.
---@param player integer
---@return boolean?, string?
function Page:show(player) end

---The same page as a link, for a player to open elsewhere. It works for whoever has it. A new link closes the last one.
---@param player integer
---@return string?, string?
function Page:link(player) end

---What the page shows when the player loads it again. Without a text, html makes it.
---@param player integer
---@param html string?
---@return boolean
function Page:update(player, html) end

---Whether the player has a link that works.
---@param player integer
---@return boolean
function Page:is_open(player) end

---Ends the player's link. The window stays until the player closes it.
---@param player integer
function Page:close(player) end

---Sends a body. Options: headers, timeout.
---@param url string
---@param body string
---@param options table?
---@param done fun(response: table?, err: string?)
---@return boolean?, string?
function hl.http.post(url, body, options, done) end

---Sends a body with PUT.
---@param url string
---@param body string
---@param options table?
---@param done fun(response: table?, err: string?)
---@return boolean?, string?
function hl.http.put(url, body, options, done) end

---Sends a body with PATCH.
---@param url string
---@param body string
---@param options table?
---@param done fun(response: table?, err: string?)
---@return boolean?, string?
function hl.http.patch(url, body, options, done) end

---Runs when a client connects. Answering false refuses the client.
---@param handler fun(ent: integer, name: string): any?, any?
function hl.on_client_connect(handler) end

---Runs when a client connects. Answering false refuses the client.
---@param handler fun(ent: integer, name: string, result: boolean)
function hl.on_post_client_connect(handler) end

---A client's file does not match the server's copy. The answer is the disconnect message.
---@param handler fun(ent: integer, filename: string): any?, any?
function hl.on_inconsistent_file(handler) end

---A client's file does not match the server's copy. The answer is the disconnect message.
---@param handler fun(ent: integer, filename: string, result: string?)
function hl.on_post_inconsistent_file(handler) end

---A client brings its own file to the server, such as a spray logo.
---@param handler fun(ent: integer, kind: integer, frames: integer): any?, any?
function hl.on_player_customization(handler) end

---A client brings its own file to the server, such as a spray logo.
---@param handler fun(ent: integer, kind: integer, frames: integer)
function hl.on_post_player_customization(handler) end

---An entity's scheduled think time arrives and the entity runs its own logic.
---@param handler fun(ent: integer): any?, any?
function hl.on_think(handler) end

---An entity's scheduled think time arrives and the entity runs its own logic.
---@param handler fun(ent: integer)
function hl.on_post_think(handler) end

---Runs once each server frame, before physics.
---@param handler fun(): any?, any?
function hl.on_start_frame(handler) end

---Runs once each server frame, before physics.
---@param handler fun()
function hl.on_post_start_frame(handler) end

---Runs for each player command, before the player moves.
---@param handler fun(ent: integer): any?, any?
function hl.on_player_pre_think(handler) end

---Runs for each player command, before the player moves.
---@param handler fun(ent: integer)
function hl.on_post_player_pre_think(handler) end

---Runs for each player command, after the player moves.
---@param handler fun(ent: integer): any?, any?
function hl.on_player_post_think(handler) end

---Runs for each player command, after the player moves.
---@param handler fun(ent: integer)
function hl.on_post_player_post_think(handler) end

---The server starts to run one input command of a player, before the pre-think.
---@param handler fun(ent: integer, seed: integer): any?, any?
function hl.on_cmd_start(handler) end

---The server starts to run one input command of a player, before the pre-think.
---@param handler fun(ent: integer, seed: integer)
function hl.on_post_cmd_start(handler) end

---One input command of a player is finished, after the post-think.
---@param handler fun(ent: integer): any?, any?
function hl.on_cmd_end(handler) end

---One input command of a player is finished, after the post-think.
---@param handler fun(ent: integer)
function hl.on_post_cmd_end(handler) end

---A player uses the kill command to commit suicide.
---@param handler fun(ent: integer): any?, any?
function hl.on_client_kill(handler) end

---A player uses the kill command to commit suicide.
---@param handler fun(ent: integer)
function hl.on_post_client_kill(handler) end

---The map gives an entity one setting, a key and its value, before the entity spawns.
---@param handler fun(ent: integer, key: string, value: string): any?, any?
function hl.on_key_value(handler) end

---The map gives an entity one setting, a key and its value, before the entity spawns.
---@param handler fun(ent: integer, key: string, value: string)
function hl.on_post_key_value(handler) end

---An entity spawns. Answering false removes the entity.
---@param handler fun(ent: integer): any?, any?
function hl.on_spawn(handler) end

---An entity spawns. Answering false removes the entity.
---@param handler fun(ent: integer, result: boolean)
function hl.on_post_spawn(handler) end

---A new map is loaded and active.
---@param handler fun(max_clients: integer): any?, any?
function hl.on_server_activate(handler) end

---A new map is loaded and active.
---@param handler fun(max_clients: integer)
function hl.on_post_server_activate(handler) end

---A client sends a command to the game. The answer says whether the game handled it.
---@param handler fun(ent: integer, cmd: string): any?, any?
function hl.on_client_command(handler) end

---A client sends a command to the game. The answer says whether the game handled it.
---@param handler fun(ent: integer, cmd: string, result: boolean)
function hl.on_post_client_command(handler) end

---A client has loaded in, and the game sets up its player.
---@param handler fun(ent: integer): any?, any?
function hl.on_client_put_in_server(handler) end

---A client has loaded in, and the game sets up its player.
---@param handler fun(ent: integer)
function hl.on_post_client_put_in_server(handler) end

---The game throws away its own data about an entity that is being freed.
---@param handler fun(ent: integer): any?, any?
function hl.on_release_entity_private_data(handler) end

---The game throws away its own data about an entity that is being freed.
---@param handler fun(ent: integer)
function hl.on_post_release_entity_private_data(handler) end

---A player who had spawned leaves the server, before the slot is cleared.
---@param handler fun(ent: integer): any?, any?
function hl.on_client_disconnect(handler) end

---A player who had spawned leaves the server, before the slot is cleared.
---@param handler fun(ent: integer)
function hl.on_post_client_disconnect(handler) end

---The current map is being left.
---@param handler fun(): any?, any?
function hl.on_server_deactivate(handler) end

---The current map is being left.
---@param handler fun()
function hl.on_post_server_deactivate(handler) end

---A client's settings string changes, such as its name. The answer is the string the game keeps.
---@param handler fun(ent: integer, info: string): any?, any?
function hl.on_client_user_info_changed(handler) end

---A client's settings string changes, such as its name. The answer is the string the game keeps.
---@param handler fun(ent: integer, info: string, result: string?)
function hl.on_post_client_user_info_changed(handler) end

---The game picks the point that decides what a client can see.
---@param handler fun(view: integer, client: integer): any?, any?
function hl.on_setup_visibility(handler) end

---The game picks the point that decides what a client can see.
---@param handler fun(view: integer, client: integer, result_x: number?, result_y: number?, result_z: number?)
function hl.on_post_setup_visibility(handler) end

---One entity touches another, for example a trigger or a solid object.
---@param handler fun(touched: integer, other: integer): any?, any?
function hl.on_touch(handler) end

---One entity touches another, for example a trigger or a solid object.
---@param handler fun(touched: integer, other: integer)
function hl.on_post_touch(handler) end

---A moving object, such as a door, cannot push another entity out of its way.
---@param handler fun(pusher: integer, other: integer): any?, any?
function hl.on_blocked(handler) end

---A moving object, such as a door, cannot push another entity out of its way.
---@param handler fun(pusher: integer, other: integer)
function hl.on_post_blocked(handler) end

---An entity is used, for example a button or a door.
---@param handler fun(ent: integer, activator: integer?, caller: integer?, use_type: integer, value: number): any?, any?
function hl.on_use_entity(handler) end

---An entity is used, for example a button or a door.
---@param handler fun(ent: integer, activator: integer?, caller: integer?, use_type: integer, value: number)
function hl.on_post_use_entity(handler) end

---A bullet or beam hits something. Changes to damage, hit group and hit point count.
---@param handler fun(victim: integer, attacker: integer, damage: number, dir_x: number, dir_y: number, dir_z: number, hitgroup: integer, bits: integer, end_pos_x: number, end_pos_y: number, end_pos_z: number): any?, any?
function hl.on_trace_attack(handler) end

---A bullet or beam hits something. Changes to damage, hit group and hit point count.
---@param handler fun(victim: integer, attacker: integer, damage: number, dir_x: number, dir_y: number, dir_z: number, hitgroup: integer, bits: integer, end_pos_x: number, end_pos_y: number, end_pos_z: number)
function hl.on_post_trace_attack(handler) end

---A player or another entity takes damage. The answer says whether damage was taken.
---@param handler fun(victim: integer, inflictor: integer, attacker: integer, damage: number, bits: integer): any?, any?
function hl.on_take_damage(handler) end

---A player or another entity takes damage. The answer says whether damage was taken.
---@param handler fun(victim: integer, inflictor: integer, attacker: integer, damage: number, bits: integer, result: boolean)
function hl.on_post_take_damage(handler) end

---A player or another entity is killed.
---@param handler fun(victim: integer, inflictor: integer?, attacker: integer, gib: integer): any?, any?
function hl.on_killed(handler) end

---A player or another entity is killed.
---@param handler fun(victim: integer, inflictor: integer?, attacker: integer, gib: integer)
function hl.on_post_killed(handler) end

---A player is healed. Answering false means nothing was healed.
---@param handler fun(player: integer, health: number, bits: integer): any?, any?
function hl.on_take_health(handler) end

---A player is healed. Answering false means nothing was healed.
---@param handler fun(player: integer, health: number, bits: integer, result: boolean)
function hl.on_post_take_health(handler) end

---Frags are added to one player's score.
---@param handler fun(player: integer, score: integer, allow_negative: boolean): any?, any?
function hl.on_add_points(handler) end

---Frags are added to one player's score.
---@param handler fun(player: integer, score: integer, allow_negative: boolean)
function hl.on_post_add_points(handler) end

---Frags are added to the score of every player on a team.
---@param handler fun(player: integer, score: integer, allow_negative: boolean): any?, any?
function hl.on_add_points_to_team(handler) end

---Frags are added to the score of every player on a team.
---@param handler fun(player: integer, score: integer, allow_negative: boolean)
function hl.on_post_add_points_to_team(handler) end

---A player's money changes.
---@param handler fun(player: integer, amount: integer, reward: integer, track: boolean): any?, any?
function hl.on_add_account(handler) end

---A player's money changes.
---@param handler fun(player: integer, amount: integer, reward: integer, track: boolean)
function hl.on_post_add_account(handler) end

---A player spawns into the world.
---@param handler fun(player: integer): any?, any?
function hl.on_player_spawn(handler) end

---A player spawns into the world.
---@param handler fun(player: integer)
function hl.on_post_player_spawn(handler) end

---A player is respawned for a new round.
---@param handler fun(player: integer): any?, any?
function hl.on_round_respawn(handler) end

---A player is respawned for a new round.
---@param handler fun(player: integer)
function hl.on_post_round_respawn(handler) end

---A player receives the starting equipment.
---@param handler fun(player: integer): any?, any?
function hl.on_give_default_items(handler) end

---A player receives the starting equipment.
---@param handler fun(player: integer)
function hl.on_post_give_default_items(handler) end

---The game chooses a spawn point for a player.
---@param handler fun(player: integer): any?, any?
function hl.on_select_spawn_point(handler) end

---The game chooses a spawn point for a player.
---@param handler fun(player: integer, result: integer)
function hl.on_post_select_spawn_point(handler) end

---A player gets spawn protection.
---@param handler fun(player: integer, seconds: number): any?, any?
function hl.on_set_spawn_protection(handler) end

---A player gets spawn protection.
---@param handler fun(player: integer, seconds: number)
function hl.on_post_set_spawn_protection(handler) end

---A player's spawn protection ends.
---@param handler fun(player: integer): any?, any?
function hl.on_remove_spawn_protection(handler) end

---A player's spawn protection ends.
---@param handler fun(player: integer)
function hl.on_post_remove_spawn_protection(handler) end

---The game sets the animation of a player model.
---@param handler fun(player: integer, anim: integer): any?, any?
function hl.on_set_animation(handler) end

---The game sets the animation of a player model.
---@param handler fun(player: integer, anim: integer)
function hl.on_post_set_animation(handler) end

---A player makes a pain sound after a hit.
---@param handler fun(player: integer, hitgroup: integer, has_armor: boolean): any?, any?
function hl.on_pain(handler) end

---A player makes a pain sound after a hit.
---@param handler fun(player: integer, hitgroup: integer, has_armor: boolean)
function hl.on_post_pain(handler) end

---A dying player makes the death sound.
---@param handler fun(player: integer): any?, any?
function hl.on_death_sound(handler) end

---A dying player makes the death sound.
---@param handler fun(player: integer)
function hl.on_post_death_sound(handler) end

---Runs when the game makes a dead player's body disappear.
---@param handler fun(player: integer): any?, any?
function hl.on_disappear(handler) end

---Runs when the game makes a dead player's body disappear.
---@param handler fun(player: integer)
function hl.on_post_disappear(handler) end

---Runs repeatedly for a dead player, until the death steps are over.
---@param handler fun(player: integer): any?, any?
function hl.on_player_death_think(handler) end

---Runs repeatedly for a dead player, until the death steps are over.
---@param handler fun(player: integer)
function hl.on_post_player_death_think(handler) end

---A hit slows down a player and can push the player back.
---@param handler fun(player: integer, attacker: integer, knockback: number, velocity_modifier: number): any?, any?
function hl.on_take_damage_impulse(handler) end

---A hit slows down a player and can push the player back.
---@param handler fun(player: integer, attacker: integer, knockback: number, velocity_modifier: number)
function hl.on_post_take_damage_impulse(handler) end

---The game applies damage over time, such as poison, and drowning recovery.
---@param handler fun(player: integer): any?, any?
function hl.on_check_time_based_damage(handler) end

---The game applies damage over time, such as poison, and drowning recovery.
---@param handler fun(player: integer)
function hl.on_post_check_time_based_damage(handler) end

---A player's screen is blinded by a flash.
---@param handler fun(player: integer, duration: number, hold: number, fade: number, alpha: integer): any?, any?
function hl.on_blind(handler) end

---A player's screen is blinded by a flash.
---@param handler fun(player: integer, duration: number, hold: number, fade: number, alpha: integer)
function hl.on_post_blind(handler) end

---A flashbang blinds a player.
---@param handler fun(player: integer, attacker: integer?, fade_time: number, fade_hold: number, alpha: integer): any?, any?
function hl.on_player_blind(handler) end

---A flashbang blinds a player.
---@param handler fun(player: integer, attacker: integer?, fade_time: number, fade_hold: number, alpha: integer)
function hl.on_post_player_blind(handler) end

---The game changes the model name stored in a player's settings.
---@param handler fun(player: integer, model: string): any?, any?
function hl.on_set_user_info_model(handler) end

---The game changes the model name stored in a player's settings.
---@param handler fun(player: integer, model: string)
function hl.on_post_set_user_info_model(handler) end

---A player's new name is checked and set. Answering false refuses the name.
---@param handler fun(player: integer, name: string): any?, any?
function hl.on_set_user_info_name(handler) end

---A player's new name is checked and set. Answering false refuses the name.
---@param handler fun(player: integer, name: string, result: boolean)
function hl.on_post_set_user_info_name(handler) end

---A player becomes the VIP.
---@param handler fun(player: integer): any?, any?
function hl.on_make_vip(handler) end

---A player becomes the VIP.
---@param handler fun(player: integer)
function hl.on_post_make_vip(handler) end

---A player is given the bomb. Answering false means the player cannot carry it.
---@param handler fun(player: integer): any?, any?
function hl.on_make_bomber(handler) end

---A player is given the bomb. Answering false means the player cannot carry it.
---@param handler fun(player: integer, result: boolean)
function hl.on_post_make_bomber(handler) end

---A joining player enters the game.
---@param handler fun(player: integer): any?, any?
function hl.on_get_into_game(handler) end

---A joining player enters the game.
---@param handler fun(player: integer)
function hl.on_post_get_into_game(handler) end

---A player is moved to the other team.
---@param handler fun(player: integer): any?, any?
function hl.on_switch_team(handler) end

---A player is moved to the other team.
---@param handler fun(player: integer)
function hl.on_post_switch_team(handler) end

---The game asks whether a player may change to a team.
---@param handler fun(player: integer, team: integer): any?, any?
function hl.on_can_switch_team(handler) end

---The game asks whether a player may change to a team.
---@param handler fun(player: integer, team: integer, result: boolean)
function hl.on_post_can_switch_team(handler) end

---Runs every frame for a player who is still joining.
---@param handler fun(player: integer): any?, any?
function hl.on_joining_think(handler) end

---Runs every frame for a player who is still joining.
---@param handler fun(player: integer)
function hl.on_post_joining_think(handler) end

---An idle player is kicked.
---@param handler fun(player: integer, reason: string): any?, any?
function hl.on_drop_idle_player(handler) end

---An idle player is kicked.
---@param handler fun(player: integer, reason: string)
function hl.on_post_drop_idle_player(handler) end

---A player picks a model in the appearance menu.
---@param handler fun(player: integer, slot: integer): any?, any?
function hl.on_choose_appearance(handler) end

---A player picks a model in the appearance menu.
---@param handler fun(player: integer, slot: integer)
function hl.on_post_choose_appearance(handler) end

---A player picks a team. The answer says whether the choice was accepted.
---@param handler fun(player: integer, slot: integer): any?, any?
function hl.on_choose_team(handler) end

---A player picks a team. The answer says whether the choice was accepted.
---@param handler fun(player: integer, slot: integer, result: boolean)
function hl.on_post_choose_team(handler) end

---The game equips a player at spawn.
---@param handler fun(player: integer): any?, any?
function hl.on_spawn_equip(handler) end

---The game equips a player at spawn.
---@param handler fun(player: integer)
function hl.on_post_spawn_equip(handler) end

---The game sets a player's maximum speed again.
---@param handler fun(player: integer): any?, any?
function hl.on_reset_max_speed(handler) end

---The game sets a player's maximum speed again.
---@param handler fun(player: integer)
function hl.on_post_reset_max_speed(handler) end

---The game loads the models and sounds that players need.
---@param handler fun(player: integer): any?, any?
function hl.on_precache(handler) end

---The game loads the models and sounds that players need.
---@param handler fun(player: integer)
function hl.on_post_precache(handler) end

---Each frame, the game sends a player the changes to the screen information.
---@param handler fun(player: integer): any?, any?
function hl.on_update_client_data(handler) end

---Each frame, the game sends a player the changes to the screen information.
---@param handler fun(player: integer)
function hl.on_post_update_client_data(handler) end

---The game handles a player's use key and impulse command.
---@param handler fun(player: integer): any?, any?
function hl.on_impulse_commands(handler) end

---The game handles a player's use key and impulse command.
---@param handler fun(player: integer)
function hl.on_post_impulse_commands(handler) end

---A player starts to spectate.
---@param handler fun(player: integer, position_x: number, position_y: number, position_z: number, angles_x: number, angles_y: number, angles_z: number): any?, any?
function hl.on_start_observer(handler) end

---A player starts to spectate.
---@param handler fun(player: integer, position_x: number, position_y: number, position_z: number, angles_x: number, angles_y: number, angles_z: number)
function hl.on_post_start_observer(handler) end

---A dead player's view changes to the death camera.
---@param handler fun(player: integer): any?, any?
function hl.on_start_death_cam(handler) end

---A dead player's view changes to the death camera.
---@param handler fun(player: integer)
function hl.on_post_start_death_cam(handler) end

---The game asks whether a spectator may watch the player in a slot.
---@param handler fun(player: integer, index: integer, same_team: boolean): any?, any?
function hl.on_observer_is_valid_target(handler) end

---The game asks whether a spectator may watch the player in a slot.
---@param handler fun(player: integer, index: integer, same_team: boolean, result: integer?)
function hl.on_post_observer_is_valid_target(handler) end

---A spectator's camera mode changes.
---@param handler fun(player: integer, mode: integer): any?, any?
function hl.on_observer_set_mode(handler) end

---A spectator's camera mode changes.
---@param handler fun(player: integer, mode: integer)
function hl.on_post_observer_set_mode(handler) end

---A spectator switches to another player to watch.
---@param handler fun(player: integer, reverse: boolean, by_name: boolean, name: string): any?, any?
function hl.on_observer_find_next_player(handler) end

---A spectator switches to another player to watch.
---@param handler fun(player: integer, reverse: boolean, by_name: boolean, name: string)
function hl.on_post_observer_find_next_player(handler) end

---Runs repeatedly while a player spectates, to handle keys and the camera.
---@param handler fun(player: integer): any?, any?
function hl.on_observer_think(handler) end

---Runs repeatedly while a player spectates, to handle keys and the camera.
---@param handler fun(player: integer)
function hl.on_post_observer_think(handler) end

---The game updates the status text about the target a player looks at.
---@param handler fun(player: integer): any?, any?
function hl.on_update_status_bar(handler) end

---The game updates the status text about the target a player looks at.
---@param handler fun(player: integer)
function hl.on_post_update_status_bar(handler) end

---The game asks which camera mode a dead player is limited to.
---@param handler fun(player: integer): any?, any?
function hl.on_get_force_camera(handler) end

---The game asks which camera mode a dead player is limited to.
---@param handler fun(player: integer, result: integer)
function hl.on_post_get_force_camera(handler) end

---A weapon is added to a player's inventory.
---@param handler fun(player: integer, item: integer): any?, any?
function hl.on_add_player_item(handler) end

---A weapon is added to a player's inventory.
---@param handler fun(player: integer, item: integer, result: boolean)
function hl.on_post_add_player_item(handler) end

---A weapon is removed from a player's inventory.
---@param handler fun(player: integer, item: integer): any?, any?
function hl.on_remove_player_item(handler) end

---A weapon is removed from a player's inventory.
---@param handler fun(player: integer, item: integer, result: boolean)
function hl.on_post_remove_player_item(handler) end

---A player is given reserve ammo.
---@param handler fun(player: integer, count: integer, name: string, max: integer): any?, any?
function hl.on_give_ammo(handler) end

---A player is given reserve ammo.
---@param handler fun(player: integer, count: integer, name: string, max: integer, result: integer)
function hl.on_post_give_ammo(handler) end

---A player is given an item by its class name.
---@param handler fun(player: integer, classname: string): any?, any?
function hl.on_give_named_item(handler) end

---A player is given an item by its class name.
---@param handler fun(player: integer, classname: string, result: integer?)
function hl.on_post_give_named_item(handler) end

---A player is given the tactical shield.
---@param handler fun(player: integer, deploy: boolean): any?, any?
function hl.on_give_shield(handler) end

---A player is given the tactical shield.
---@param handler fun(player: integer, deploy: boolean)
function hl.on_post_give_shield(handler) end

---The game asks whether an item is restricted. Answering true blocks it.
---@param handler fun(player: integer, item: integer, kind: integer): any?, any?
function hl.on_has_restrict_item(handler) end

---The game asks whether an item is restricted. Answering true blocks it.
---@param handler fun(player: integer, item: integer, kind: integer, result: boolean)
function hl.on_post_has_restrict_item(handler) end

---A player drops a weapon.
---@param handler fun(player: integer, name: string): any?, any?
function hl.on_drop_player_item(handler) end

---A player drops a weapon.
---@param handler fun(player: integer, name: string, result: integer?)
function hl.on_post_drop_player_item(handler) end

---A player drops the tactical shield.
---@param handler fun(player: integer, deploy: boolean): any?, any?
function hl.on_drop_shield(handler) end

---A player drops the tactical shield.
---@param handler fun(player: integer, deploy: boolean, result: integer?)
function hl.on_post_drop_shield(handler) end

---All weapons and items are taken from a player.
---@param handler fun(player: integer, remove_suit: boolean): any?, any?
function hl.on_remove_all_items(handler) end

---All weapons and items are taken from a player.
---@param handler fun(player: integer, remove_suit: boolean)
function hl.on_post_remove_all_items(handler) end

---The game asks whether a player may have a weapon.
---@param handler fun(player: integer, item: integer): any?, any?
function hl.on_can_have_player_item(handler) end

---The game asks whether a player may have a weapon.
---@param handler fun(player: integer, item: integer, result: boolean)
function hl.on_post_can_have_player_item(handler) end

---The game decides which weapons a dead player drops.
---@param handler fun(player: integer): any?, any?
function hl.on_dead_player_weapons(handler) end

---The game decides which weapons a dead player drops.
---@param handler fun(player: integer, result: integer)
function hl.on_post_dead_player_weapons(handler) end

---A player has received a weapon. The game does nothing more here.
---@param handler fun(player: integer, item: integer): any?, any?
function hl.on_player_got_weapon(handler) end

---A player has received a weapon. The game does nothing more here.
---@param handler fun(player: integer, item: integer)
function hl.on_post_player_got_weapon(handler) end

---The game asks whether a player switches to a new weapon.
---@param handler fun(player: integer, item: integer): any?, any?
function hl.on_should_switch_weapon(handler) end

---The game asks whether a player switches to a new weapon.
---@param handler fun(player: integer, item: integer, result: boolean)
function hl.on_post_should_switch_weapon(handler) end

---The game switches a player away from the current weapon to the next best one.
---@param handler fun(player: integer, current: integer): any?, any?
function hl.on_get_next_best_weapon(handler) end

---The game switches a player away from the current weapon to the next best one.
---@param handler fun(player: integer, current: integer, result: boolean)
function hl.on_post_get_next_best_weapon(handler) end

---The game removes the guns that lie in the world.
---@param handler fun(): any?, any?
function hl.on_remove_guns(handler) end

---The game removes the guns that lie in the world.
---@param handler fun()
function hl.on_post_remove_guns(handler) end

---The game gives the bomb to a Terrorist.
---@param handler fun(): any?, any?
function hl.on_give_c4(handler) end

---The game gives the bomb to a Terrorist.
---@param handler fun(result: integer?)
function hl.on_post_give_c4(handler) end

---A player buys one clip of ammo for a weapon.
---@param handler fun(player: integer, item: integer, blink: boolean): any?, any?
function hl.on_buy_gun_ammo(handler) end

---A player buys one clip of ammo for a weapon.
---@param handler fun(player: integer, item: integer, blink: boolean, result: boolean)
function hl.on_post_buy_gun_ammo(handler) end

---A player buys a weapon.
---@param handler fun(player: integer, weapon: integer): any?, any?
function hl.on_buy_weapon_by_weapon_id(handler) end

---A player buys a weapon.
---@param handler fun(player: integer, weapon: integer, result: integer?)
function hl.on_post_buy_weapon_by_weapon_id(handler) end

---A player buys from the equipment menu.
---@param handler fun(player: integer, slot: integer): any?, any?
function hl.on_buy_item(handler) end

---A player buys from the equipment menu.
---@param handler fun(player: integer, slot: integer)
function hl.on_post_buy_item(handler) end

---A dropped weapon box is created in the world.
---@param handler fun(item: integer, owner: integer?, model: string, origin_x: number, origin_y: number, origin_z: number, angles_x: number, angles_y: number, angles_z: number, velocity_x: number, velocity_y: number, velocity_z: number, life: number, pack_ammo: boolean): any?, any?
function hl.on_create_weapon_box(handler) end

---A dropped weapon box is created in the world.
---@param handler fun(item: integer, owner: integer?, model: string, origin_x: number, origin_y: number, origin_z: number, angles_x: number, angles_y: number, angles_z: number, velocity_x: number, velocity_y: number, velocity_z: number, life: number, pack_ammo: boolean, result: integer?)
function hl.on_post_create_weapon_box(handler) end

---A weapon box gets its model.
---@param handler fun(weaponbox: integer, model: string): any?, any?
function hl.on_weaponbox_set_model(handler) end

---A weapon box gets its model.
---@param handler fun(weaponbox: integer, model: string)
function hl.on_post_weaponbox_set_model(handler) end

---A round is about to end. Answering false means the round did not end.
---@param handler fun(win_status: integer, event: integer, delay: number): any?, any?
function hl.on_round_end(handler) end

---A round is about to end. Answering false means the round did not end.
---@param handler fun(win_status: integer, event: integer, delay: number, result: boolean)
function hl.on_post_round_end(handler) end

---The game checks whether a team has won the round.
---@param handler fun(): any?, any?
function hl.on_check_win_conditions(handler) end

---The game checks whether a team has won the round.
---@param handler fun()
function hl.on_post_check_win_conditions(handler) end

---The game starts the next round.
---@param handler fun(): any?, any?
function hl.on_restart_round(handler) end

---The game starts the next round.
---@param handler fun()
function hl.on_post_restart_round(handler) end

---The game resets the map objects for a new round.
---@param handler fun(): any?, any?
function hl.on_clean_up_map(handler) end

---The game resets the map objects for a new round.
---@param handler fun()
function hl.on_post_clean_up_map(handler) end

---The game searches the map for its goals, such as bomb sites and hostages.
---@param handler fun(): any?, any?
function hl.on_check_map_conditions(handler) end

---The game searches the map for its goals, such as bomb sites and hostages.
---@param handler fun()
function hl.on_post_check_map_conditions(handler) end

---The freeze time ends and players can move.
---@param handler fun(): any?, any?
function hl.on_on_round_freeze_end(handler) end

---The freeze time ends and players can move.
---@param handler fun()
function hl.on_post_on_round_freeze_end(handler) end

---Runs every frame for the game rules.
---@param handler fun(): any?, any?
function hl.on_rules_think(handler) end

---Runs every frame for the game rules.
---@param handler fun()
function hl.on_post_rules_think(handler) end

---The game moves players to even out the teams.
---@param handler fun(): any?, any?
function hl.on_balance_teams(handler) end

---The game moves players to even out the teams.
---@param handler fun()
function hl.on_post_balance_teams(handler) end

---The match is over and the scoreboard pause begins.
---@param handler fun(): any?, any?
function hl.on_go_to_intermission(handler) end

---The match is over and the scoreboard pause begins.
---@param handler fun()
function hl.on_post_go_to_intermission(handler) end

---The game changes to the next map.
---@param handler fun(): any?, any?
function hl.on_change_level(handler) end

---The game changes to the next map.
---@param handler fun()
function hl.on_post_change_level(handler) end

---The game rules are told that the map is being left.
---@param handler fun(): any?, any?
function hl.on_rules_server_deactivate(handler) end

---The game rules are told that the map is being left.
---@param handler fun()
function hl.on_post_rules_server_deactivate(handler) end

---The game works out how much damage a fall does to a player.
---@param handler fun(player: integer): any?, any?
function hl.on_fplayer_fall_damage(handler) end

---The game works out how much damage a fall does to a player.
---@param handler fun(player: integer, result: number)
function hl.on_post_fplayer_fall_damage(handler) end

---The game asks whether an attacker may hurt a player.
---@param handler fun(player: integer, attacker: integer): any?, any?
function hl.on_fplayer_can_take_damage(handler) end

---The game asks whether an attacker may hurt a player.
---@param handler fun(player: integer, attacker: integer, result: boolean)
function hl.on_post_fplayer_can_take_damage(handler) end

---The game rules handle a player who spawns.
---@param handler fun(player: integer): any?, any?
function hl.on_rules_player_spawn(handler) end

---The game rules handle a player who spawns.
---@param handler fun(player: integer)
function hl.on_post_rules_player_spawn(handler) end

---The game asks whether a player may spawn now.
---@param handler fun(player: integer): any?, any?
function hl.on_fplayer_can_respawn(handler) end

---The game asks whether a player may spawn now.
---@param handler fun(player: integer, result: boolean)
function hl.on_post_fplayer_can_respawn(handler) end

---The game picks a spawn point and places the player there.
---@param handler fun(player: integer): any?, any?
function hl.on_get_player_spawn_spot(handler) end

---The game picks a spawn point and places the player there.
---@param handler fun(player: integer, result: integer?)
function hl.on_post_get_player_spawn_spot(handler) end

---The game rules handle a change of a player's settings.
---@param handler fun(player: integer, info: string): any?, any?
function hl.on_rules_client_user_info_changed(handler) end

---The game rules handle a change of a player's settings.
---@param handler fun(player: integer, info: string)
function hl.on_post_rules_client_user_info_changed(handler) end

---The game rules handle a player's death, including score and money.
---@param handler fun(victim: integer, killer: integer, inflictor: integer?): any?, any?
function hl.on_player_killed(handler) end

---The game rules handle a player's death, including score and money.
---@param handler fun(victim: integer, killer: integer, inflictor: integer?)
function hl.on_post_player_killed(handler) end

---The game prepares the kill message for a death.
---@param handler fun(victim: integer, killer: integer, inflictor: integer?): any?, any?
function hl.on_death_notice(handler) end

---The game prepares the kill message for a death.
---@param handler fun(victim: integer, killer: integer, inflictor: integer?)
function hl.on_post_death_notice(handler) end

---The kill message is sent to the clients.
---@param handler fun(killer: integer?, victim: integer, assister: integer?, inflictor: integer?, weapon: string, flags: integer, rarity: integer): any?, any?
function hl.on_send_death_message(handler) end

---The kill message is sent to the clients.
---@param handler fun(killer: integer?, victim: integer, assister: integer?, inflictor: integer?, weapon: string, flags: integer, rarity: integer)
function hl.on_post_send_death_message(handler) end

---The game asks whether a team has no spawn point left.
---@param handler fun(team: integer): any?, any?
function hl.on_team_full(handler) end

---The game asks whether a team has no spawn point left.
---@param handler fun(team: integer, result: boolean)
function hl.on_post_team_full(handler) end

---The game asks whether a team change makes the teams unfair.
---@param handler fun(new_team: integer, cur_team: integer): any?, any?
function hl.on_team_stacked(handler) end

---The game asks whether a team change makes the teams unfair.
---@param handler fun(new_team: integer, cur_team: integer, result: boolean)
function hl.on_post_team_stacked(handler) end

---The game asks whether one player hears another's voice.
---@param handler fun(listener: integer, sender: integer): any?, any?
function hl.on_can_player_hear_player(handler) end

---The game asks whether one player hears another's voice.
---@param handler fun(listener: integer, sender: integer, result: boolean)
function hl.on_post_can_player_hear_player(handler) end

---A player sends a command that the game rules handle.
---@param handler fun(player: integer, command: string, arg: string): any?, any?
function hl.on_internal_command(handler) end

---A player sends a command that the game rules handle.
---@param handler fun(player: integer, command: string, arg: string)
function hl.on_post_internal_command(handler) end

---The game creates its rules object for the map.
---@param handler fun(): any?, any?
function hl.on_install_game_rules(handler) end

---The game creates its rules object for the map.
---@param handler fun()
function hl.on_post_install_game_rules(handler) end

---The game asks whether a weapon can be taken in hand.
---@param handler fun(item: integer): any?, any?
function hl.on_can_deploy(handler) end

---The game asks whether a weapon can be taken in hand.
---@param handler fun(item: integer, result: boolean)
function hl.on_post_can_deploy(handler) end

---A weapon is taken in hand, with its models and animation.
---@param handler fun(item: integer, view_model: string, weapon_model: string, anim: integer, anim_ext: string, skiplocal: boolean): any?, any?
function hl.on_default_deploy(handler) end

---A weapon is taken in hand, with its models and animation.
---@param handler fun(item: integer, view_model: string, weapon_model: string, anim: integer, anim_ext: string, skiplocal: boolean, result: boolean)
function hl.on_post_default_deploy(handler) end

---A weapon that uses a clip starts to reload.
---@param handler fun(item: integer, clip_size: integer, anim: integer, delay: number): any?, any?
function hl.on_default_reload(handler) end

---A weapon that uses a clip starts to reload.
---@param handler fun(item: integer, clip_size: integer, anim: integer, delay: number, result: boolean)
function hl.on_post_default_reload(handler) end

---A shotgun does the next step of loading shells one at a time.
---@param handler fun(item: integer, anim: integer, start_anim: integer, delay: number, start_delay: number, sound1: string, sound2: string): any?, any?
function hl.on_default_shotgun_reload(handler) end

---A shotgun does the next step of loading shells one at a time.
---@param handler fun(item: integer, anim: integer, start_anim: integer, delay: number, start_delay: number, sound1: string, sound2: string, result: boolean)
function hl.on_post_default_shotgun_reload(handler) end

---Runs for the weapon in hand, after the player has moved.
---@param handler fun(item: integer): any?, any?
function hl.on_item_post_frame(handler) end

---Runs for the weapon in hand, after the player has moved.
---@param handler fun(item: integer)
function hl.on_post_item_post_frame(handler) end

---A shot pushes the player's view with recoil.
---@param handler fun(item: integer, up_base: number, lateral_base: number, up_modifier: number, lateral_modifier: number, up_max: number, lateral_max: number, direction_change: integer): any?, any?
function hl.on_kick_back(handler) end

---A shot pushes the player's view with recoil.
---@param handler fun(item: integer, up_base: number, lateral_base: number, up_modifier: number, lateral_modifier: number, up_max: number, lateral_max: number, direction_change: integer)
function hl.on_post_kick_back(handler) end

---A weapon animation is sent to the player.
---@param handler fun(item: integer, anim: integer, skiplocal: boolean): any?, any?
function hl.on_send_weapon_anim(handler) end

---A weapon animation is sent to the player.
---@param handler fun(item: integer, anim: integer, skiplocal: boolean)
function hl.on_post_send_weapon_anim(handler) end

---A player throws a grenade.
---@param handler fun(player: integer, item: integer, src_x: number, src_y: number, src_z: number, velocity_x: number, velocity_y: number, velocity_z: number, time: number, usevent: integer): any?, any?
function hl.on_throw_grenade(handler) end

---A player throws a grenade.
---@param handler fun(player: integer, item: integer, src_x: number, src_y: number, src_z: number, velocity_x: number, velocity_y: number, velocity_z: number, time: number, usevent: integer, result: integer?)
function hl.on_post_throw_grenade(handler) end

---A player presses use.
---@param handler fun(player: integer): any?, any?
function hl.on_use_empty(handler) end

---A player presses use.
---@param handler fun(player: integer)
function hl.on_post_use_empty(handler) end

---A player starts to defuse the bomb.
---@param handler fun(bomb: integer, player: integer): any?, any?
function hl.on_defuse_bomb_start(handler) end

---A player starts to defuse the bomb.
---@param handler fun(bomb: integer, player: integer)
function hl.on_post_defuse_bomb_start(handler) end

---A player stops defusing the bomb, either done or interrupted.
---@param handler fun(bomb: integer, player: integer, defused: boolean): any?, any?
function hl.on_defuse_bomb_end(handler) end

---A player stops defusing the bomb, either done or interrupted.
---@param handler fun(bomb: integer, player: integer, defused: boolean)
function hl.on_post_defuse_bomb_end(handler) end

---An HE grenade explodes.
---@param handler fun(grenade: integer, fraction: number, end_pos_x: number, end_pos_y: number, end_pos_z: number, plane_normal_x: number, plane_normal_y: number, plane_normal_z: number, bits: integer): any?, any?
function hl.on_explode_he_grenade(handler) end

---An HE grenade explodes.
---@param handler fun(grenade: integer, fraction: number, end_pos_x: number, end_pos_y: number, end_pos_z: number, plane_normal_x: number, plane_normal_y: number, plane_normal_z: number, bits: integer)
function hl.on_post_explode_he_grenade(handler) end

---A flashbang explodes.
---@param handler fun(grenade: integer, fraction: number, end_pos_x: number, end_pos_y: number, end_pos_z: number, plane_normal_x: number, plane_normal_y: number, plane_normal_z: number, bits: integer): any?, any?
function hl.on_explode_flashbang(handler) end

---A flashbang explodes.
---@param handler fun(grenade: integer, fraction: number, end_pos_x: number, end_pos_y: number, end_pos_z: number, plane_normal_x: number, plane_normal_y: number, plane_normal_z: number, bits: integer)
function hl.on_post_explode_flashbang(handler) end

---A smoke grenade starts to smoke.
---@param handler fun(grenade: integer): any?, any?
function hl.on_explode_smoke_grenade(handler) end

---A smoke grenade starts to smoke.
---@param handler fun(grenade: integer)
function hl.on_post_explode_smoke_grenade(handler) end

---The planted bomb explodes.
---@param handler fun(grenade: integer, fraction: number, end_pos_x: number, end_pos_y: number, end_pos_z: number, plane_normal_x: number, plane_normal_y: number, plane_normal_z: number, bits: integer): any?, any?
function hl.on_explode_bomb(handler) end

---The planted bomb explodes.
---@param handler fun(grenade: integer, fraction: number, end_pos_x: number, end_pos_y: number, end_pos_z: number, plane_normal_x: number, plane_normal_y: number, plane_normal_z: number, bits: integer)
function hl.on_post_explode_bomb(handler) end

---An HE grenade is created and flies.
---@param handler fun(owner: integer, start_x: number, start_y: number, start_z: number, velocity_x: number, velocity_y: number, velocity_z: number, time: number, team: integer, usevent: integer): any?, any?
function hl.on_throw_he_grenade(handler) end

---An HE grenade is created and flies.
---@param handler fun(owner: integer, start_x: number, start_y: number, start_z: number, velocity_x: number, velocity_y: number, velocity_z: number, time: number, team: integer, usevent: integer, result: integer?)
function hl.on_post_throw_he_grenade(handler) end

---A flashbang is created and flies.
---@param handler fun(owner: integer, start_x: number, start_y: number, start_z: number, velocity_x: number, velocity_y: number, velocity_z: number, time: number): any?, any?
function hl.on_throw_flashbang(handler) end

---A flashbang is created and flies.
---@param handler fun(owner: integer, start_x: number, start_y: number, start_z: number, velocity_x: number, velocity_y: number, velocity_z: number, time: number, result: integer?)
function hl.on_post_throw_flashbang(handler) end

---A smoke grenade is created and flies.
---@param handler fun(owner: integer, start_x: number, start_y: number, start_z: number, velocity_x: number, velocity_y: number, velocity_z: number, time: number, usevent: integer): any?, any?
function hl.on_throw_smoke_grenade(handler) end

---A smoke grenade is created and flies.
---@param handler fun(owner: integer, start_x: number, start_y: number, start_z: number, velocity_x: number, velocity_y: number, velocity_z: number, time: number, usevent: integer, result: integer?)
function hl.on_post_throw_smoke_grenade(handler) end

---The planted bomb is created in the world.
---@param handler fun(owner: integer, start_x: number, start_y: number, start_z: number, angles_x: number, angles_y: number, angles_z: number): any?, any?
function hl.on_plant_bomb(handler) end

---The planted bomb is created in the world.
---@param handler fun(owner: integer, start_x: number, start_y: number, start_z: number, angles_x: number, angles_y: number, angles_z: number, result: integer?)
function hl.on_post_plant_bomb(handler) end

---The game asks whether a bullet can go on through what it hit. Answering false stops it.
---@param handler fun(src_x: number, src_y: number, src_z: number, end_x: number, end_y: number, end_z: number, attacker: integer, hit: integer): any?, any?
function hl.on_is_penetrable_entity(handler) end

---The game asks whether a bullet can go on through what it hit. Answering false stops it.
---@param handler fun(src_x: number, src_y: number, src_z: number, end_x: number, end_y: number, end_z: number, attacker: integer, hit: integer, result: boolean)
function hl.on_post_is_penetrable_entity(handler) end

---Bullets are fired from an entity.
---@param handler fun(entity: integer, shots: integer, src_x: number, src_y: number, src_z: number, dir_x: number, dir_y: number, dir_z: number, spread_x: number, spread_y: number, spread_z: number, distance: number, bullet_type: integer, tracer_freq: integer, damage: integer, attacker: integer): any?, any?
function hl.on_fire_bullets(handler) end

---Bullets are fired from an entity.
---@param handler fun(entity: integer, shots: integer, src_x: number, src_y: number, src_z: number, dir_x: number, dir_y: number, dir_z: number, spread_x: number, spread_y: number, spread_z: number, distance: number, bullet_type: integer, tracer_freq: integer, damage: integer, attacker: integer)
function hl.on_post_fire_bullets(handler) end

---A shotgun blast of pellets is fired.
---@param handler fun(entity: integer, shots: integer, src_x: number, src_y: number, src_z: number, dir_x: number, dir_y: number, dir_z: number, spread_x: number, spread_y: number, spread_z: number, distance: number, tracer_freq: integer, damage: integer, attacker: integer): any?, any?
function hl.on_fire_buckshots(handler) end

---A shotgun blast of pellets is fired.
---@param handler fun(entity: integer, shots: integer, src_x: number, src_y: number, src_z: number, dir_x: number, dir_y: number, dir_z: number, spread_x: number, spread_y: number, spread_z: number, distance: number, tracer_freq: integer, damage: integer, attacker: integer)
function hl.on_post_fire_buckshots(handler) end

---A player's gun fires a bullet that can go through things.
---@param handler fun(entity: integer, src_x: number, src_y: number, src_z: number, dir_x: number, dir_y: number, dir_z: number, spread: number, distance: number, penetration: integer, bullet_type: integer, damage: integer, range_modifier: number, attacker: integer, pistol: boolean, shared_rand: integer): any?, any?
function hl.on_fire_bullets3(handler) end

---A player's gun fires a bullet that can go through things.
---@param handler fun(entity: integer, src_x: number, src_y: number, src_z: number, dir_x: number, dir_y: number, dir_z: number, spread: number, distance: number, penetration: integer, bullet_type: integer, damage: integer, range_modifier: number, attacker: integer, pistol: boolean, shared_rand: integer, result_x: number, result_y: number, result_z: number)
function hl.on_post_fire_bullets3(handler) end

---The stored hits of an attack are thrown away before new ones are collected.
---@param handler fun(): any?, any?
function hl.on_clear_multi_damage(handler) end

---The stored hits of an attack are thrown away before new ones are collected.
---@param handler fun()
function hl.on_post_clear_multi_damage(handler) end

---One hit is added to the damage that is collected for an entity.
---@param handler fun(inflictor: integer, entity: integer, damage: number, bits: integer): any?, any?
function hl.on_add_multi_damage(handler) end

---One hit is added to the damage that is collected for an entity.
---@param handler fun(inflictor: integer, entity: integer, damage: number, bits: integer)
function hl.on_post_add_multi_damage(handler) end

---The collected damage is applied to the entity that was hit.
---@param handler fun(inflictor: integer, attacker: integer): any?, any?
function hl.on_apply_multi_damage(handler) end

---The collected damage is applied to the entity that was hit.
---@param handler fun(inflictor: integer, attacker: integer)
function hl.on_post_apply_multi_damage(handler) end

---Runs when the game handles a player's jumping.
---@param handler fun(player: integer): any?, any?
function hl.on_player_jump(handler) end

---Runs when the game handles a player's jumping.
---@param handler fun(player: integer)
function hl.on_post_player_jump(handler) end

---Runs when the game handles a player's ducking.
---@param handler fun(player: integer): any?, any?
function hl.on_player_duck(handler) end

---Runs when the game handles a player's ducking.
---@param handler fun(player: integer)
function hl.on_post_player_duck(handler) end

---A player sends a radio message to a listener.
---@param handler fun(player: integer, msg_id: string, msg_verbose: string?, pitch: integer, show_icon: boolean): any?, any?
function hl.on_player_radio(handler) end

---A player sends a radio message to a listener.
---@param handler fun(player: integer, msg_id: string, msg_verbose: string?, pitch: integer, show_icon: boolean)
function hl.on_post_player_radio(handler) end

---A text menu is shown to a player.
---@param handler fun(player: integer, bits: integer, time: integer, need_more: integer, text: string): any?, any?
function hl.on_show_menu(handler) end

---A text menu is shown to a player.
---@param handler fun(player: integer, bits: integer, time: integer, need_more: integer, text: string)
function hl.on_post_show_menu(handler) end

---A graphical game menu is shown to a player.
---@param handler fun(player: integer, menu: integer, bits: integer, old_menu: string): any?, any?
function hl.on_show_vgui_menu(handler) end

---A graphical game menu is shown to a player.
---@param handler fun(player: integer, menu: integer, bits: integer, old_menu: string)
function hl.on_post_show_vgui_menu(handler) end

---A hint is shown to a player. The answer says whether the player may get it.
---@param handler fun(player: integer, text: string, duration: number, display_if_dead: boolean, is_override: boolean): any?, any?
function hl.on_hint_message_ex(handler) end

---A hint is shown to a player. The answer says whether the player may get it.
---@param handler fun(player: integer, text: string, duration: number, display_if_dead: boolean, is_override: boolean, result: boolean)
function hl.on_post_hint_message_ex(handler) end

---An entity's animation data is reset for a new animation.
---@param handler fun(entity: integer): any?, any?
function hl.on_reset_sequence_info(handler) end

---An entity's animation data is reset for a new animation.
---@param handler fun(entity: integer)
function hl.on_post_reset_sequence_info(handler) end

---A head is thrown off a killed player or entity.
---@param handler fun(victim: integer): any?, any?
function hl.on_spawn_head_gib(handler) end

---A head is thrown off a killed player or entity.
---@param handler fun(victim: integer, result: integer?)
function hl.on_post_spawn_head_gib(handler) end

---Body pieces are thrown off a killed player or entity.
---@param handler fun(victim: integer, count: integer, human: boolean): any?, any?
function hl.on_spawn_random_gibs(handler) end

---Body pieces are thrown off a killed player or entity.
---@param handler fun(victim: integer, count: integer, human: boolean)
function hl.on_post_spawn_random_gibs(handler) end

---A new body piece gets its model.
---@param handler fun(gib: integer, model: string): any?, any?
function hl.on_gib_spawn(handler) end

---A new body piece gets its model.
---@param handler fun(gib: integer, model: string)
function hl.on_post_gib_spawn(handler) end

---A flying body piece bounces off something.
---@param handler fun(gib: integer, other: integer): any?, any?
function hl.on_gib_bounce_touch(handler) end

---A flying body piece bounces off something.
---@param handler fun(gib: integer, other: integer)
function hl.on_post_gib_bounce_touch(handler) end

---A body piece checks whether it has landed.
---@param handler fun(gib: integer): any?, any?
function hl.on_gib_wait_till_land(handler) end

---A body piece checks whether it has landed.
---@param handler fun(gib: integer)
function hl.on_post_gib_wait_till_land(handler) end

---A chat line is sent to its readers, the console and the log.
---@param handler fun(player: integer, cmd: string, teamonly: boolean, text: string, format: string, console_format: string, sender_dead: boolean, place: string?, console_uses_place: boolean): any?, any?
function hl.on_send_say_message(handler) end

---A chat line is sent to its readers, the console and the log.
---@param handler fun(player: integer, cmd: string, teamonly: boolean, text: string, format: string, console_format: string, sender_dead: boolean, place: string?, console_uses_place: boolean)
function hl.on_post_send_say_message(handler) end

---The bots are told about something that happened in the game.
---@param handler fun(event: integer, entity: integer?, other: integer?): any?, any?
function hl.on_bot_manager_on_event(handler) end

---The bots are told about something that happened in the game.
---@param handler fun(event: integer, entity: integer?, other: integer?)
function hl.on_post_bot_manager_on_event(handler) end

---A weapon makes its primary attack.
---@param handler fun(item: integer): any?, any?
function hl.on_weapon_primary_attack(handler) end

---A weapon makes its primary attack.
---@param handler fun(item: integer)
function hl.on_post_weapon_primary_attack(handler) end

---A weapon makes its secondary attack.
---@param handler fun(item: integer): any?, any?
function hl.on_weapon_secondary_attack(handler) end

---A weapon makes its secondary attack.
---@param handler fun(item: integer)
function hl.on_post_weapon_secondary_attack(handler) end

---A weapon is told to reload, even if nothing can be loaded.
---@param handler fun(item: integer): any?, any?
function hl.on_weapon_reload(handler) end

---A weapon is told to reload, even if nothing can be loaded.
---@param handler fun(item: integer)
function hl.on_post_weapon_reload(handler) end

---Runs each frame for a weapon while no attack button is held.
---@param handler fun(item: integer): any?, any?
function hl.on_weapon_idle(handler) end

---Runs each frame for a weapon while no attack button is held.
---@param handler fun(item: integer)
function hl.on_post_weapon_idle(handler) end

---A weapon is taken in hand.
---@param handler fun(item: integer): any?, any?
function hl.on_item_deploy(handler) end

---A weapon is taken in hand.
---@param handler fun(item: integer, result: boolean)
function hl.on_post_item_deploy(handler) end

---A weapon is put away.
---@param handler fun(item: integer): any?, any?
function hl.on_item_holster(handler) end

---A weapon is put away.
---@param handler fun(item: integer)
function hl.on_post_item_holster(handler) end

---A weapon is added to a player. Answering false refuses it.
---@param handler fun(item: integer, player: integer): any?, any?
function hl.on_item_add_to_player(handler) end

---A weapon is added to a player. Answering false refuses it.
---@param handler fun(item: integer, player: integer, result: boolean)
function hl.on_post_item_add_to_player(handler) end

---A player picks up a weapon of a kind already held. Answering true removes the new copy.
---@param handler fun(item: integer, copy: integer): any?, any?
function hl.on_item_add_duplicate(handler) end

---A player picks up a weapon of a kind already held. Answering true removes the new copy.
---@param handler fun(item: integer, copy: integer, result: boolean)
function hl.on_post_item_add_duplicate(handler) end

---A weapon starts to follow its owner and becomes invisible in the world.
---@param handler fun(item: integer, player: integer): any?, any?
function hl.on_item_attach_to_player(handler) end

---A weapon starts to follow its owner and becomes invisible in the world.
---@param handler fun(item: integer, player: integer)
function hl.on_post_item_attach_to_player(handler) end

---A weapon is dropped, or removed because it is used up.
---@param handler fun(item: integer): any?, any?
function hl.on_item_drop(handler) end

---A weapon is dropped, or removed because it is used up.
---@param handler fun(item: integer)
function hl.on_post_item_drop(handler) end

---A weapon makes the click of an empty gun.
---@param handler fun(item: integer): any?, any?
function hl.on_weapon_play_empty_sound(handler) end

---A weapon makes the click of an empty gun.
---@param handler fun(item: integer)
function hl.on_post_weapon_play_empty_sound(handler) end

---A weapon gets ready to play its empty click again.
---@param handler fun(item: integer): any?, any?
function hl.on_weapon_reset_empty_sound(handler) end

---A weapon gets ready to play its empty click again.
---@param handler fun(item: integer)
function hl.on_post_weapon_reset_empty_sound(handler) end

---A used up weapon is put away and another one is taken.
---@param handler fun(item: integer): any?, any?
function hl.on_weapon_retire(handler) end

---A used up weapon is put away and another one is taken.
---@param handler fun(item: integer)
function hl.on_post_weapon_retire(handler) end

---A picked up weapon gives its ammo to the held weapon.
---@param handler fun(item: integer, original: integer): any?, any?
function hl.on_weapon_extract_ammo(handler) end

---A picked up weapon gives its ammo to the held weapon.
---@param handler fun(item: integer, original: integer, result: boolean)
function hl.on_post_weapon_extract_ammo(handler) end

---The ammo in a weapon's clip is moved to the player's reserve.
---@param handler fun(item: integer): any?, any?
function hl.on_weapon_extract_clip_ammo(handler) end

---The ammo in a weapon's clip is moved to the player's reserve.
---@param handler fun(item: integer, result: integer)
function hl.on_post_weapon_extract_clip_ammo(handler) end

---The game asks whether a weapon can be put away. Answering false keeps it in hand.
---@param handler fun(item: integer): any?, any?
function hl.on_item_can_holster(handler) end

---The game asks whether a weapon can be put away. Answering false keeps it in hand.
---@param handler fun(item: integer, result: boolean)
function hl.on_post_item_can_holster(handler) end

---The game asks how fast a player may move with a weapon.
---@param handler fun(item: integer): any?, any?
function hl.on_item_max_speed(handler) end

---The game asks how fast a player may move with a weapon.
---@param handler fun(item: integer, result: number)
function hl.on_post_item_max_speed(handler) end

---The game asks whether the owner may drop a weapon.
---@param handler fun(item: integer): any?, any?
function hl.on_item_can_drop(handler) end

---The game asks whether the owner may drop a weapon.
---@param handler fun(item: integer, result: boolean)
function hl.on_post_item_can_drop(handler) end

---Runs for the weapon in hand, before the player thinks.
---@param handler fun(item: integer): any?, any?
function hl.on_item_pre_frame(handler) end

---Runs for the weapon in hand, before the player thinks.
---@param handler fun(item: integer)
function hl.on_post_item_pre_frame(handler) end

---A taken item is set to appear again. Blocking it keeps the item gone.
---@param handler fun(item: integer): any?, any?
function hl.on_item_respawn(handler) end

---A taken item is set to appear again. Blocking it keeps the item gone.
---@param handler fun(item: integer)
function hl.on_post_item_respawn(handler) end

---A map entity is reset for a new round.
---@param handler fun(ent: integer): any?, any?
function hl.on_entity_restart(handler) end

---A map entity is reset for a new round.
---@param handler fun(ent: integer)
function hl.on_post_entity_restart(handler) end

---The game asks what color an entity bleeds.
---@param handler fun(ent: integer): any?, any?
function hl.on_blood_color(handler) end

---The game asks what color an entity bleeds.
---@param handler fun(ent: integer, result: integer)
function hl.on_post_blood_color(handler) end

---Blood marks are made behind an entity that was hit.
---@param handler fun(ent: integer, damage: number, dir_x: number, dir_y: number, dir_z: number, bits: integer): any?, any?
function hl.on_trace_bleed(handler) end

---Blood marks are made behind an entity that was hit.
---@param handler fun(ent: integer, damage: number, dir_x: number, dir_y: number, dir_z: number, bits: integer)
function hl.on_post_trace_bleed(handler) end

---The game asks how a player may use an entity.
---@param handler fun(ent: integer): any?, any?
function hl.on_object_caps(handler) end

---The game asks how a player may use an entity.
---@param handler fun(ent: integer, result: integer)
function hl.on_post_object_caps(handler) end

---The game asks where a train or path goes next.
---@param handler fun(ent: integer): any?, any?
function hl.on_next_target(handler) end

---The game asks where a train or path goes next.
---@param handler fun(ent: integer, result: integer)
function hl.on_post_next_target(handler) end

---The game asks how long a train or camera waits.
---@param handler fun(ent: integer): any?, any?
function hl.on_toggle_delay(handler) end

---The game asks how long a train or camera waits.
---@param handler fun(ent: integer, result: number)
function hl.on_post_toggle_delay(handler) end

---The game asks whether a player stands where an object is controlled from.
---@param handler fun(ent: integer, player: integer): any?, any?
function hl.on_on_controls(handler) end

---The game asks whether a player stands where an object is controlled from.
---@param handler fun(ent: integer, player: integer, result: boolean)
function hl.on_post_on_controls(handler) end

---The game asks which point of an entity a blast or a tank aims at.
---@param handler fun(ent: integer, target_x: number, target_y: number, target_z: number): any?, any?
function hl.on_body_target(handler) end

---The game asks which point of an entity a blast or a tank aims at.
---@param handler fun(ent: integer, target_x: number, target_y: number, target_z: number, result_x: number, result_y: number, result_z: number)
function hl.on_post_body_target(handler) end

---A player is sent the changes of a weapon's information.
---@param handler fun(item: integer, player: integer): any?, any?
function hl.on_item_update_client_data(handler) end

---A player is sent the changes of a weapon's information.
---@param handler fun(item: integer, player: integer)
function hl.on_post_item_update_client_data(handler) end

---The game asks whether an entity is still inside the map.
---@param handler fun(ent: integer): any?, any?
function hl.on_is_in_world(handler) end

---The game asks whether an entity is still inside the map.
---@param handler fun(ent: integer, result: boolean)
function hl.on_post_is_in_world(handler) end

---The game asks which ammo slot a weapon uses first.
---@param handler fun(item: integer): any?, any?
function hl.on_primary_ammo_index(handler) end

---The game asks which ammo slot a weapon uses first.
---@param handler fun(item: integer, result: integer)
function hl.on_post_primary_ammo_index(handler) end

---The game asks for the second ammo slot of a weapon.
---@param handler fun(item: integer): any?, any?
function hl.on_secondary_ammo_index(handler) end

---The game asks for the second ammo slot of a weapon.
---@param handler fun(item: integer, result: integer)
function hl.on_post_secondary_ammo_index(handler) end

---The game asks which inventory slot a weapon belongs to.
---@param handler fun(item: integer): any?, any?
function hl.on_item_slot(handler) end

---The game asks which inventory slot a weapon belongs to.
---@param handler fun(item: integer, result: integer)
function hl.on_post_item_slot(handler) end

---A player takes a weapon. Answering false means the player does not take it.
---@param handler fun(item: integer, player: integer): any?, any?
function hl.on_add_weapon(handler) end

---A player takes a weapon. Answering false means the player does not take it.
---@param handler fun(item: integer, player: integer, result: boolean)
function hl.on_post_add_weapon(handler) end

---The game asks whether an empty weapon still reloads by itself.
---@param handler fun(item: integer): any?, any?
function hl.on_is_useable(handler) end

---The game asks whether an empty weapon still reloads by itself.
---@param handler fun(item: integer, result: boolean)
function hl.on_post_is_useable(handler) end

---The game asks whether a weapon idles even while a button is held.
---@param handler fun(item: integer): any?, any?
function hl.on_should_weapon_idle(handler) end

---The game asks whether a weapon idles even while a button is held.
---@param handler fun(item: integer, result: boolean)
function hl.on_post_should_weapon_idle(handler) end

---A player touches a weapon box on the ground.
---@param handler fun(player: integer, weaponbox: integer): any?, any?
function hl.on_on_touching_weapon(handler) end

---A player touches a weapon box on the ground.
---@param handler fun(player: integer, weaponbox: integer)
function hl.on_post_on_touching_weapon(handler) end

---The game asks whether an entity is a weapon.
---@param handler fun(item: integer): any?, any?
function hl.on_is_weapon(handler) end

---The game asks whether an entity is a weapon.
---@param handler fun(item: integer, result: boolean)
function hl.on_post_is_weapon(handler) end

---A spawned map entity gets a second setup pass.
---@param handler fun(ent: integer): any?, any?
function hl.on_activate(handler) end

---A spawned map entity gets a second setup pass.
---@param handler fun(ent: integer)
function hl.on_post_activate(handler) end

---The game sets the box that an entity collides with.
---@param handler fun(ent: integer): any?, any?
function hl.on_set_object_collision_box(handler) end

---The game sets the box that an entity collides with.
---@param handler fun(ent: integer)
function hl.on_post_set_object_collision_box(handler) end

---The game asks whether a master or spawn point lets an activator through.
---@param handler fun(ent: integer, activator: integer): any?, any?
function hl.on_is_triggered(handler) end

---The game asks whether a master or spawn point lets an activator through.
---@param handler fun(ent: integer, activator: integer, result: boolean)
function hl.on_post_is_triggered(handler) end

---The game asks whether a hostage is moving.
---@param handler fun(ent: integer): any?, any?
function hl.on_is_moving(handler) end

---The game asks whether a hostage is moving.
---@param handler fun(ent: integer, result: boolean)
function hl.on_post_is_moving(handler) end

---The game asks whether an entity is made from map geometry.
---@param handler fun(ent: integer): any?, any?
function hl.on_bsp_model_question(handler) end

---The game asks whether an entity is made from map geometry.
---@param handler fun(ent: integer, result: boolean)
function hl.on_post_bsp_model_question(handler) end

---The game asks whether an entity counts a named target as one of its inputs.
---@param handler fun(ent: integer, target: string): any?, any?
function hl.on_has_target(handler) end

---The game asks whether an entity counts a named target as one of its inputs.
---@param handler fun(ent: integer, target: string, result: boolean)
function hl.on_post_has_target(handler) end

---The game asks whether an entity is a client that messages can be sent to.
---@param handler fun(ent: integer): any?, any?
function hl.on_is_net_client(handler) end

---The game asks whether an entity is a client that messages can be sent to.
---@param handler fun(ent: integer, result: boolean)
function hl.on_post_is_net_client(handler) end

---The game asks for the team name of an entity.
---@param handler fun(ent: integer): any?, any?
function hl.on_team_id(handler) end

---The game asks for the team name of an entity.
---@param handler fun(ent: integer, result: string)
function hl.on_post_team_id(handler) end

---The game asks where an entity hears a flash.
---@param handler fun(ent: integer): any?, any?
function hl.on_ear_position(handler) end

---The game asks where an entity hears a flash.
---@param handler fun(ent: integer, result_x: number, result_y: number, result_z: number)
function hl.on_post_ear_position(handler) end

---The game asks whether a gibbed body is removed.
---@param handler fun(ent: integer): any?, any?
function hl.on_should_fade_on_death(handler) end

---The game asks whether a gibbed body is removed.
---@param handler fun(ent: integer, result: boolean)
function hl.on_post_should_fade_on_death(handler) end

---The game asks whether an entity can see a point.
---@param handler fun(ent: integer, place_x: number, place_y: number, place_z: number): any?, any?
function hl.on_fvec_visible(handler) end

---The game asks whether an entity can see a point.
---@param handler fun(ent: integer, place_x: number, place_y: number, place_z: number, result: boolean)
function hl.on_post_fvec_visible(handler) end

---The game asks what kind of creature an entity is.
---@param handler fun(ent: integer): any?, any?
function hl.on_classify(handler) end

---The game asks what kind of creature an entity is.
---@param handler fun(ent: integer, result: integer)
function hl.on_post_classify(handler) end

---The game asks where the shots of an entity start.
---@param handler fun(ent: integer): any?, any?
function hl.on_gun_position(handler) end

---The game asks where the shots of an entity start.
---@param handler fun(ent: integer, result_x: number, result_y: number, result_z: number)
function hl.on_post_gun_position(handler) end

---The game asks whether an entity is alive, for damage and knife checks.
---@param handler fun(ent: integer): any?, any?
function hl.on_is_alive(handler) end

---The game asks whether an entity is alive, for damage and knife checks.
---@param handler fun(ent: integer, result: boolean)
function hl.on_post_is_alive(handler) end

---The game asks whether an entity is a player.
---@param handler fun(ent: integer): any?, any?
function hl.on_is_player(handler) end

---The game asks whether an entity is a player.
---@param handler fun(ent: integer, result: boolean)
function hl.on_post_is_player(handler) end

---The game asks whether an entity is a bot.
---@param handler fun(ent: integer): any?, any?
function hl.on_is_bot(handler) end

---The game asks whether an entity is a bot.
---@param handler fun(ent: integer, result: boolean)
function hl.on_post_is_bot(handler) end

---The game asks for the center point of an entity.
---@param handler fun(ent: integer): any?, any?
function hl.on_center(handler) end

---The game asks for the center point of an entity.
---@param handler fun(ent: integer, result_x: number, result_y: number, result_z: number)
function hl.on_post_center(handler) end

---The game asks where the eyes of an entity are.
---@param handler fun(ent: integer): any?, any?
function hl.on_eye_position(handler) end

---The game asks where the eyes of an entity are.
---@param handler fun(ent: integer, result_x: number, result_y: number, result_z: number)
function hl.on_post_eye_position(handler) end

---The movement code runs one command of a player.
---@param handler fun(player: integer, server: integer): any?, any?
function hl.on_pm_move(handler) end

---The movement code runs one command of a player.
---@param handler fun(player: integer, server: integer)
function hl.on_post_pm_move(handler) end

---The movement code moves a player who is in the air.
---@param handler fun(player: integer): any?, any?
function hl.on_pm_air_move(handler) end

---The movement code moves a player who is in the air.
---@param handler fun(player: integer)
function hl.on_post_pm_air_move(handler) end

---The movement code checks whether a footstep sound is due.
---@param handler fun(player: integer): any?, any?
function hl.on_pm_update_step_sound(handler) end

---The movement code checks whether a footstep sound is due.
---@param handler fun(player: integer)
function hl.on_post_pm_update_step_sound(handler) end

---The movement code moves a player on a ladder.
---@param handler fun(player: integer, ladder: integer): any?, any?
function hl.on_pm_ladder_move(handler) end

---The movement code moves a player on a ladder.
---@param handler fun(player: integer, ladder: integer)
function hl.on_post_pm_ladder_move(handler) end

---A player is carried through a jump out of water.
---@param handler fun(player: integer): any?, any?
function hl.on_pm_water_jump(handler) end

---A player is carried through a jump out of water.
---@param handler fun(player: integer)
function hl.on_post_pm_water_jump(handler) end

---The movement code checks whether a swimming player can jump out of water.
---@param handler fun(player: integer): any?, any?
function hl.on_pm_check_water_jump(handler) end

---The movement code checks whether a swimming player can jump out of water.
---@param handler fun(player: integer)
function hl.on_post_pm_check_water_jump(handler) end

---The movement code handles the jump key.
---@param handler fun(player: integer): any?, any?
function hl.on_pm_jump(handler) end

---The movement code handles the jump key.
---@param handler fun(player: integer)
function hl.on_post_pm_jump(handler) end

---The movement code handles ducking.
---@param handler fun(player: integer): any?, any?
function hl.on_pm_duck(handler) end

---The movement code handles ducking.
---@param handler fun(player: integer)
function hl.on_post_pm_duck(handler) end

---A ducked player tries to stand up.
---@param handler fun(player: integer): any?, any?
function hl.on_pm_un_duck(handler) end

---A ducked player tries to stand up.
---@param handler fun(player: integer)
function hl.on_post_pm_un_duck(handler) end

---A footstep sound is played for a player.
---@param handler fun(player: integer, step: integer, fvol: number): any?, any?
function hl.on_pm_play_step_sound(handler) end

---A footstep sound is played for a player.
---@param handler fun(player: integer, step: integer, fvol: number)
function hl.on_post_pm_play_step_sound(handler) end

---A player in the air speeds up toward the wanted direction.
---@param handler fun(player: integer, wishdir_x: number, wishdir_y: number, wishdir_z: number, wishspeed: number, accel: number): any?, any?
function hl.on_pm_air_accelerate(handler) end

---A player in the air speeds up toward the wanted direction.
---@param handler fun(player: integer, wishdir_x: number, wishdir_y: number, wishdir_z: number, wishspeed: number, accel: number)
function hl.on_post_pm_air_accelerate(handler) end

---A model is added to the list that clients load. The answer is its number.
---@param handler fun(name: string): any?, any?
function hl.on_precache_model(handler) end

---A model is added to the list that clients load. The answer is its number.
---@param handler fun(name: string, result: integer)
function hl.on_post_precache_model(handler) end

---A sound is added to the list that clients load. The answer is its number.
---@param handler fun(name: string): any?, any?
function hl.on_precache_sound(handler) end

---A sound is added to the list that clients load. The answer is its number.
---@param handler fun(name: string, result: integer)
function hl.on_post_precache_sound(handler) end

---A file is added to the list that clients download. The answer is its number.
---@param handler fun(name: string): any?, any?
function hl.on_precache_generic(handler) end

---A file is added to the list that clients download. The answer is its number.
---@param handler fun(name: string, result: integer)
function hl.on_post_precache_generic(handler) end

---An event script is added to the load list. The answer is its number, 0 if refused.
---@param handler fun(kind: integer, name: string): any?, any?
function hl.on_precache_event(handler) end

---An event script is added to the load list. The answer is its number, 0 if refused.
---@param handler fun(kind: integer, name: string, result: integer)
function hl.on_post_precache_event(handler) end

---The server handles a connect request from a client.
---@param handler fun(): any?, any?
function hl.on_connect_client(handler) end

---The server handles a connect request from a client.
---@param handler fun()
function hl.on_post_connect_client(handler) end

---The server checks a connecting client's protocol version. Answering false refuses the client.
---@param handler fun(from: string, protocol: integer): any?, any?
function hl.on_check_protocol(handler) end

---The server checks a connecting client's protocol version. Answering false refuses the client.
---@param handler fun(from: string, protocol: integer, result: boolean)
function hl.on_post_check_protocol(handler) end

---The server checks a connecting client's key data. Answering false refuses the client.
---@param handler fun(from: string, protinfo: string): any?, any?
function hl.on_check_key_info(handler) end

---The server checks a connecting client's key data. Answering false refuses the client.
---@param handler fun(from: string, protinfo: string, result: boolean)
function hl.on_post_check_key_info(handler) end

---The server checks whether a connecting address is allowed. Answering false refuses the client.
---@param handler fun(from: string, auth: integer): any?, any?
function hl.on_check_ip_restrictions(handler) end

---The server checks whether a connecting address is allowed. Answering false refuses the client.
---@param handler fun(from: string, auth: integer, result: boolean)
function hl.on_post_check_ip_restrictions(handler) end

---The server checks a connecting client's settings string. Answering false refuses the client.
---@param handler fun(from: string, userinfo: string, reconnect: boolean, reconnect_player: integer?, name: string): any?, any?
function hl.on_check_user_info(handler) end

---The server checks a connecting client's settings string. Answering false refuses the client.
---@param handler fun(from: string, userinfo: string, reconnect: boolean, reconnect_player: integer?, name: string, result: boolean)
function hl.on_post_check_user_info(handler) end

---The server finishes the identity check of a connecting client. Answering false refuses it.
---@param handler fun(from: string, auth: integer, certificate: string, userinfo: string): any?, any?
function hl.on_finish_certificate_check(handler) end

---The server finishes the identity check of a connecting client. Answering false refuses it.
---@param handler fun(from: string, auth: integer, certificate: string, userinfo: string, result: boolean)
function hl.on_post_finish_certificate_check(handler) end

---A client has been accepted by the server.
---@param handler fun(player: integer): any?, any?
function hl.on_client_connected(handler) end

---A client has been accepted by the server.
---@param handler fun(player: integer)
function hl.on_post_client_connected(handler) end

---The server removes a client. Blocking it keeps the client, except at map shutdown.
---@param handler fun(player: integer, crash: boolean, reason: string): any?, any?
function hl.on_drop_client(handler) end

---The server removes a client. Blocking it keeps the client, except at map shutdown.
---@param handler fun(player: integer, crash: boolean, reason: string)
function hl.on_post_drop_client(handler) end

---A client asks to spawn while it loads in.
---@param handler fun(player: integer): any?, any?
function hl.on_spawn_command(handler) end

---A client asks to spawn while it loads in.
---@param handler fun(player: integer)
function hl.on_post_spawn_command(handler) end

---The server reads one command of a client's packet. Blocking it drops the rest.
---@param handler fun(player: integer, opcode: integer): any?, any?
function hl.on_handle_net_command(handler) end

---The server reads one command of a client's packet. Blocking it drops the rest.
---@param handler fun(player: integer, opcode: integer)
function hl.on_post_handle_net_command(handler) end

---The server sends a client the information about itself and the map.
---@param handler fun(player: integer): any?, any?
function hl.on_send_serverinfo(handler) end

---The server sends a client the information about itself and the map.
---@param handler fun(player: integer)
function hl.on_post_send_serverinfo(handler) end

---The server sends a client the list of files to load.
---@param handler fun(player: integer): any?, any?
function hl.on_send_resources(handler) end

---The server sends a client the list of files to load.
---@param handler fun(player: integer)
function hl.on_post_send_resources(handler) end

---One server frame, from reading packets to sending them. Blocking it stops both.
---@param handler fun(): any?, any?
function hl.on_server_frame(handler) end

---One server frame, from reading packets to sending them. Blocking it stops both.
---@param handler fun()
function hl.on_post_server_frame(handler) end

---The server decides whether to ask a client about its checked files.
---@param handler fun(player: integer, force: boolean): any?, any?
function hl.on_should_send_consistency_list(handler) end

---The server decides whether to ask a client about its checked files.
---@param handler fun(player: integer, force: boolean, result: boolean)
function hl.on_post_should_send_consistency_list(handler) end

---A client reports a checked file. Answering true means it differs.
---@param handler fun(player: integer, resource: integer, hash: integer): any?, any?
function hl.on_check_consistency_response(handler) end

---A client reports a checked file. Answering true means it differs.
---@param handler fun(player: integer, resource: integer, hash: integer, result: boolean)
function hl.on_post_check_consistency_response(handler) end

---A client's file hash is received, for the file checks of filecheck.toml.
---@param handler fun(player: integer, file: string, hash: integer): any?, any?
function hl.on_file_response(handler) end

---A client's file hash is received, for the file checks of filecheck.toml.
---@param handler fun(player: integer, file: string, hash: integer)
function hl.on_post_file_response(handler) end

---A file check matched, and its command is queued.
---@param handler fun(player: integer, file: string, hash: integer, command: string): any?, any?
function hl.on_file_check_command(handler) end

---A file check matched, and its command is queued.
---@param handler fun(player: integer, file: string, hash: integer, command: string)
function hl.on_post_file_check_command(handler) end

---All file checks of a player are finished.
---@param handler fun(player: integer): any?, any?
function hl.on_file_checks_done(handler) end

---All file checks of a player are finished.
---@param handler fun(player: integer)
function hl.on_post_file_checks_done(handler) end

---The voice setup is written for a spawning client.
---@param handler fun(): any?, any?
function hl.on_write_voice_codec(handler) end

---The voice setup is written for a spawning client.
---@param handler fun()
function hl.on_post_write_voice_codec(handler) end

---A spectator proxy (HLTV) takes its slot. The answer is not used.
---@param handler fun(player: integer): any?, any?
function hl.on_notify_bot_connect(handler) end

---A spectator proxy (HLTV) takes its slot. The answer is not used.
---@param handler fun(player: integer, result: boolean)
function hl.on_post_notify_bot_connect(handler) end

---A bot client is created. The answer is its number, or none.
---@param handler fun(name: string): any?, any?
function hl.on_create_fake_client(handler) end

---A bot client is created. The answer is its number, or none.
---@param handler fun(name: string, result: integer?)
function hl.on_post_create_fake_client(handler) end

---A registered server variable gets a value.
---@param handler fun(name: string, value: string): any?, any?
function hl.on_cvar_direct_set(handler) end

---A registered server variable gets a value.
---@param handler fun(name: string, value: string)
function hl.on_post_cvar_direct_set(handler) end

---Text is printed to the server console.
---@param handler fun(text: string): any?, any?
function hl.on_con_printf(handler) end

---Text is printed to the server console.
---@param handler fun(text: string)
function hl.on_post_con_printf(handler) end

---The server sends console text to one client.
---@param handler fun(player: integer, text: string): any?, any?
function hl.on_client_printf(handler) end

---The server sends console text to one client.
---@param handler fun(player: integer, text: string)
function hl.on_post_client_printf(handler) end

---A network packet arrives. Answering false drops it.
---@param handler fun(data: string, from: string): any?, any?
function hl.on_preprocess_packet(handler) end

---A network packet arrives. Answering false drops it.
---@param handler fun(data: string, from: string, result: boolean)
function hl.on_post_preprocess_packet(handler) end

---The server asks whether a console command may run.
---@param handler fun(command: string, source: integer, client: integer): any?, any?
function hl.on_validate_command(handler) end

---The server asks whether a console command may run.
---@param handler fun(command: string, source: integer, client: integer, result: boolean)
function hl.on_post_validate_command(handler) end

---A command line is run.
---@param handler fun(command: string, source: integer, client: integer): any?, any?
function hl.on_execute_server_string_cmd(handler) end

---A command line is run.
---@param handler fun(command: string, source: integer, client: integer)
function hl.on_post_execute_server_string_cmd(handler) end

---The server sends a sound to clients.
---@param handler fun(recipients: integer, entity: integer, channel: integer, sample: string, volume: integer, attenuation: number, flags: integer, pitch: integer): any?, any?
function hl.on_sv_start_sound(handler) end

---The server sends a sound to clients.
---@param handler fun(recipients: integer, entity: integer, channel: integer, sample: string, volume: integer, attenuation: number, flags: integer, pitch: integer)
function hl.on_post_sv_start_sound(handler) end

---The game removes an entity.
---@param handler fun(entity: integer): any?, any?
function hl.on_pf_remove(handler) end

---The game removes an entity.
---@param handler fun(entity: integer)
function hl.on_post_pf_remove(handler) end

---The server creates a new entity slot.
---@param handler fun(): any?, any?
function hl.on_ed_alloc(handler) end

---The server creates a new entity slot.
---@param handler fun(result: integer?)
function hl.on_post_ed_alloc(handler) end

---The server frees an entity and its game data.
---@param handler fun(entity: integer): any?, any?
function hl.on_ed_free(handler) end

---The server frees an entity and its game data.
---@param handler fun(entity: integer)
function hl.on_post_ed_free(handler) end

---The server activates the loaded map and builds its file list.
---@param handler fun(run_physics: boolean): any?, any?
function hl.on_activate_server(handler) end

---The server activates the loaded map and builds its file list.
---@param handler fun(run_physics: boolean)
function hl.on_post_activate_server(handler) end

---A file is added to the list of the map's resources.
---@param handler fun(kind: integer, name: string, size: integer, flags: integer, index: integer): any?, any?
function hl.on_add_resource(handler) end

---A file is added to the list of the map's resources.
---@param handler fun(kind: integer, name: string, size: integer, flags: integer, index: integer)
function hl.on_post_add_resource(handler) end

---The server marks the files that clients must check. The answer is their number.
---@param handler fun(): any?, any?
function hl.on_transfer_consistency_info(handler) end

---The server marks the files that clients must check. The answer is their number.
---@param handler fun(result: integer)
function hl.on_post_transfer_consistency_info(handler) end

---The server loads a map geometry model.
---@param handler fun(name: string): any?, any?
function hl.on_load_brush_model(handler) end

---The server loads a map geometry model.
---@param handler fun(name: string)
function hl.on_post_load_brush_model(handler) end

---The server loads a studio model, such as a player or weapon model.
---@param handler fun(name: string): any?, any?
function hl.on_load_studio_model(handler) end

---The server loads a studio model, such as a player or weapon model.
---@param handler fun(name: string)
function hl.on_post_load_studio_model(handler) end

---The game looks up which kind of entity a class name creates.
---@param handler fun(classname: string): any?, any?
function hl.on_get_entity_init(handler) end

---The game looks up which kind of entity a class name creates.
---@param handler fun(classname: string, result: string?)
function hl.on_post_get_entity_init(handler) end

---An event is sent reliably to one client.
---@param handler fun(player: integer, entindex: integer, eventindex: integer, delay: number, ducking: integer, origin_x: number, origin_y: number, origin_z: number, angles_x: number, angles_y: number, angles_z: number, fparam1: number, fparam2: number, iparam1: integer, iparam2: integer, bparam1: integer, bparam2: integer): any?, any?
function hl.on_play_reliable_event(handler) end

---An event is sent reliably to one client.
---@param handler fun(player: integer, entindex: integer, eventindex: integer, delay: number, ducking: integer, origin_x: number, origin_y: number, origin_z: number, angles_x: number, angles_y: number, angles_z: number, fparam1: number, fparam2: number, iparam1: integer, iparam2: integer, bparam1: integer, bparam2: integer)
function hl.on_post_play_reliable_event(handler) end

---An event, such as a shot effect, is played to clients.
---@param handler fun(flags: integer, invoker: integer?, index: integer, delay: number, origin_x: number, origin_y: number, origin_z: number, angles_x: number, angles_y: number, angles_z: number, fparam1: number, fparam2: number, iparam1: integer, iparam2: integer, bparam1: integer, bparam2: integer): any?, any?
function hl.on_event_playback(handler) end

---An event, such as a shot effect, is played to clients.
---@param handler fun(flags: integer, invoker: integer?, index: integer, delay: number, origin_x: number, origin_y: number, origin_z: number, angles_x: number, angles_y: number, angles_z: number, fparam1: number, fparam2: number, iparam1: integer, iparam2: integer, bparam1: integer, bparam2: integer)
function hl.on_post_event_playback(handler) end

---A player's information is sent to one client or to everyone.
---@param handler fun(player: integer, info: string, receiver: integer?): any?, any?
function hl.on_write_full_client_update(handler) end

---A player's information is sent to one client or to everyone.
---@param handler fun(player: integer, info: string, receiver: integer?)
function hl.on_post_write_full_client_update(handler) end

---The server works out the start time of a player's new commands.
---@param handler fun(player: integer, msecs: string, dropped: integer, numbackup: integer, numcmds: integer): any?, any?
function hl.on_establish_time_base(handler) end

---The server works out the start time of a player's new commands.
---@param handler fun(player: integer, msecs: string, dropped: integer, numbackup: integer, numcmds: integer)
function hl.on_post_establish_time_base(handler) end

---The game asks whether a player's movement can collide with or see an entity.
---@param handler fun(check: integer, player: integer): any?, any?
function hl.on_allow_physent(handler) end

---The game asks whether a player's movement can collide with or see an entity.
---@param handler fun(check: integer, player: integer, result: boolean)
function hl.on_post_allow_physent(handler) end

---An entity gets a model.
---@param handler fun(ent: integer, model: string): any?, any?
function hl.on_set_model(handler) end

---An entity gets a model.
---@param handler fun(ent: integer, model: string)
function hl.on_post_set_model(handler) end

---An entity gets the size of its collision box.
---@param handler fun(ent: integer, min_x: number, min_y: number, min_z: number, max_x: number, max_y: number, max_z: number): any?, any?
function hl.on_set_size(handler) end

---An entity gets the size of its collision box.
---@param handler fun(ent: integer, min_x: number, min_y: number, min_z: number, max_x: number, max_y: number, max_z: number)
function hl.on_post_set_size(handler) end

---An entity is moved to a position.
---@param handler fun(ent: integer, origin_x: number, origin_y: number, origin_z: number): any?, any?
function hl.on_set_origin(handler) end

---An entity is moved to a position.
---@param handler fun(ent: integer, origin_x: number, origin_y: number, origin_z: number)
function hl.on_post_set_origin(handler) end

---A client's camera is set to look through an entity.
---@param handler fun(client: integer, view: integer): any?, any?
function hl.on_set_view(handler) end

---A client's camera is set to look through an entity.
---@param handler fun(client: integer, view: integer)
function hl.on_post_set_view(handler) end

---A light style of the map is set.
---@param handler fun(style: integer, pattern: string): any?, any?
function hl.on_light_style(handler) end

---A light style of the map is set.
---@param handler fun(style: integer, pattern: string)
function hl.on_post_light_style(handler) end

---A permanent decal is added to the map.
---@param handler fun(origin_x: number, origin_y: number, origin_z: number, decal: integer, ent: integer, model: integer): any?, any?
function hl.on_static_decal(handler) end

---A permanent decal is added to the map.
---@param handler fun(origin_x: number, origin_y: number, origin_z: number, decal: integer, ent: integer, model: integer)
function hl.on_post_static_decal(handler) end

---A sound is played from a place in the map.
---@param handler fun(ent: integer, pos_x: number, pos_y: number, pos_z: number, sample: string, volume: number, attenuation: number, flags: integer, pitch: integer): any?, any?
function hl.on_emit_ambient_sound(handler) end

---A sound is played from a place in the map.
---@param handler fun(ent: integer, pos_x: number, pos_y: number, pos_z: number, sample: string, volume: number, attenuation: number, flags: integer, pitch: integer)
function hl.on_post_emit_ambient_sound(handler) end

---The game sets whether one player hears another's voice.
---@param handler fun(receiver: integer, sender: integer, listen: boolean): any?, any?
function hl.on_set_client_listening(handler) end

---The game sets whether one player hears another's voice.
---@param handler fun(receiver: integer, sender: integer, listen: boolean)
function hl.on_post_set_client_listening(handler) end

---The server checks whether a map can be played.
---@param handler fun(name: string): any?, any?
function hl.on_is_map_valid(handler) end

---The server checks whether a map can be played.
---@param handler fun(name: string, result: boolean)
function hl.on_post_is_map_valid(handler) end

---A line goes to the server console or the game log.
---@param handler fun(level: integer, text: string): any?, any?
function hl.on_alert_message(handler) end

---A line goes to the server console or the game log.
---@param handler fun(level: integer, text: string)
function hl.on_post_alert_message(handler) end

---The server asks whether a player predicts its own weapon.
---@param handler fun(ent: integer): any?, any?
function hl.on_can_skip_player(handler) end

---The server asks whether a player predicts its own weapon.
---@param handler fun(ent: integer, result: boolean)
function hl.on_post_can_skip_player(handler) end

---The number of a decal is looked up by name.
---@param handler fun(name: string): any?, any?
function hl.on_decal_index(handler) end

---The number of a decal is looked up by name.
---@param handler fun(name: string, result: integer)
function hl.on_post_decal_index(handler) end

---The number of a loaded model is looked up by name.
---@param handler fun(name: string): any?, any?
function hl.on_model_index(handler) end

---The number of a loaded model is looked up by name.
---@param handler fun(name: string, result: integer)
function hl.on_post_model_index(handler) end

---The number of frames of a model is looked up.
---@param handler fun(model: integer): any?, any?
function hl.on_model_frames(handler) end

---The number of frames of a model is looked up.
---@param handler fun(model: integer, result: integer)
function hl.on_post_model_frames(handler) end

---The server searches for the next entity with a matching field.
---@param handler fun(start: integer?, field: string, value: string): any?, any?
function hl.on_find_entity_by_string(handler) end

---The server searches for the next entity with a matching field.
---@param handler fun(start: integer?, field: string, value: string, result: integer?)
function hl.on_post_find_entity_by_string(handler) end

---An entity is put down on the floor below it.
---@param handler fun(ent: integer): any?, any?
function hl.on_drop_to_floor(handler) end

---An entity is put down on the floor below it.
---@param handler fun(ent: integer, result: integer)
function hl.on_post_drop_to_floor(handler) end

---The server searches for the next entity near a point.
---@param handler fun(start: integer?, origin_x: number, origin_y: number, origin_z: number, radius: number): any?, any?
function hl.on_find_entity_in_sphere(handler) end

---The server searches for the next entity near a point.
---@param handler fun(start: integer?, origin_x: number, origin_y: number, origin_z: number, radius: number, result: integer?)
function hl.on_post_find_entity_in_sphere(handler) end

---The server looks up what is at a point, such as water or solid.
---@param handler fun(point_x: number, point_y: number, point_z: number): any?, any?
function hl.on_point_contents(handler) end

---The server looks up what is at a point, such as water or solid.
---@param handler fun(point_x: number, point_y: number, point_z: number, result: integer)
function hl.on_post_point_contents(handler) end

---The game registers a network message and gets its number.
---@param handler fun(name: string, size: integer): any?, any?
function hl.on_reg_user_msg(handler) end

---The game registers a network message and gets its number.
---@param handler fun(name: string, size: integer, result: integer)
function hl.on_post_reg_user_msg(handler) end

---A value is read from a client's settings.
---@param handler fun(client: integer, key: string): any?, any?
function hl.on_info_key_value(handler) end

---A value is read from a client's settings.
---@param handler fun(client: integer, key: string, result: string)
function hl.on_post_info_key_value(handler) end

---The server asks for the ID string of a player, such as a Steam ID.
---@param handler fun(ent: integer): any?, any?
function hl.on_player_auth_id(handler) end

---The server asks for the ID string of a player, such as a Steam ID.
---@param handler fun(ent: integer, result: string)
function hl.on_post_player_auth_id(handler) end

---A value in the server's public information is set.
---@param handler fun(key: string, value: string): any?, any?
function hl.on_set_serverinfo(handler) end

---A value in the server's public information is set.
---@param handler fun(key: string, value: string)
function hl.on_post_set_serverinfo(handler) end

---A value in a client's settings is set.
---@param handler fun(client: integer, key: string, value: string): any?, any?
function hl.on_set_client_key_value(handler) end

---A value in a client's settings is set.
---@param handler fun(client: integer, key: string, value: string)
function hl.on_post_set_client_key_value(handler) end

---A value in a client's movement settings is set.
---@param handler fun(client: integer, key: string, value: string): any?, any?
function hl.on_set_physics_key_value(handler) end

---A value in a client's movement settings is set.
---@param handler fun(client: integer, key: string, value: string)
function hl.on_post_set_physics_key_value(handler) end

---The server reads all movement settings of a client.
---@param handler fun(client: integer): any?, any?
function hl.on_physics_info_string(handler) end

---The server reads all movement settings of a client.
---@param handler fun(client: integer, result: string)
function hl.on_post_physics_info_string(handler) end

---The server sets which entity groups traces can see.
---@param handler fun(mask: integer, op: integer): any?, any?
function hl.on_set_group_mask(handler) end

---The server sets which entity groups traces can see.
---@param handler fun(mask: integer, op: integer)
function hl.on_post_set_group_mask(handler) end

---The server looks for a player that could see an entity.
---@param handler fun(ent: integer): any?, any?
function hl.on_find_client_in_pvs(handler) end

---The server looks for a player that could see an entity.
---@param handler fun(ent: integer, result: integer?)
function hl.on_post_find_client_in_pvs(handler) end

---The server finds the texture that a line hits.
---@param handler fun(ent: integer, start_x: number, start_y: number, start_z: number, end_x: number, end_y: number, end_z: number): any?, any?
function hl.on_trace_texture(handler) end

---The server finds the texture that a line hits.
---@param handler fun(ent: integer, start_x: number, start_y: number, start_z: number, end_x: number, end_y: number, end_z: number, result: string?)
function hl.on_post_trace_texture(handler) end

---The server asks whether a receiver gets a sender's voice right now.
---@param handler fun(receiver: integer, sender: integer, listen: boolean): any?, any?
function hl.on_voice_listening(handler) end

---The server asks whether a receiver gets a sender's voice right now.
---@param handler fun(receiver: integer, sender: integer, listen: boolean, result: boolean)
function hl.on_post_voice_listening(handler) end

---The server asks whether others are rewound for this player's command.
---@param handler fun(player: integer): any?, any?
function hl.on_allow_lag_compensation(handler) end

---The server asks whether others are rewound for this player's command.
---@param handler fun(player: integer, result: boolean)
function hl.on_post_allow_lag_compensation(handler) end

---The server asks for the game name shown in the server list.
---@param handler fun(name: string): any?, any?
function hl.on_game_description(handler) end

---The server asks for the game name shown in the server list.
---@param handler fun(name: string, result: string)
function hl.on_post_game_description(handler) end

---The server is about to stop with an error.
---@param handler fun(text: string): any?, any?
function hl.on_sys_error(handler) end

---The server is about to stop with an error.
---@param handler fun(text: string)
function hl.on_post_sys_error(handler) end

---The server asks whether an entity is in a player's view area.
---@param handler fun(player: integer, ent: integer): any?, any?
function hl.on_check_visibility(handler) end

---The server asks whether an entity is in a player's view area.
---@param handler fun(player: integer, ent: integer, result: boolean)
function hl.on_post_check_visibility(handler) end

---The movement code looks up the material of a texture.
---@param handler fun(name: string): any?, any?
function hl.on_pm_find_texture_type(handler) end

---The movement code looks up the material of a texture.
---@param handler fun(name: string, result: integer)
function hl.on_post_pm_find_texture_type(handler) end

---A player's maximum speed is set.
---@param handler fun(ent: integer, speed: number): any?, any?
function hl.on_set_client_maxspeed(handler) end

---A player's maximum speed is set.
---@param handler fun(ent: integer, speed: number)
function hl.on_post_set_client_maxspeed(handler) end

---Sets the health of an entity. The value must be 1 or more.
---@param ent integer Entity number of the entity. Players use their slot number.
---@param health number Amount of health points.
function hl.set_health(ent, health) end

---Sets a value of a hostage (follow, next_use), armoury item (item, count) or planted bomb (explode_time, defuser).
---@param ent integer Entity number of the entity. Players use their slot number.
---@param field string follow, next_use, item, count, explode_time or defuser.
---@param value number The value.
function hl.set_thing(ent, field, value) end

---Writes a player, weapon or rules value by number. It is dropped if the entity is no longer the same.
---@param ent integer Entity number of the entity. Players use their slot number.
---@param identity integer Internal marker of which entity was meant when the write was queued.
---@param field integer Number of the game data field.
---@param bits integer The new value, as the integer or as the raw bits of a number.
function hl.set_data(ent, identity, field, bits) end

---Sends a chat line to all players.
---@param text string The text.
function hl.chat_all(text) end

---Gives a player an item, such as a weapon.
---@param player integer Player number (slot), from 1.
---@param item string Class name of the item, such as weapon_ak47.
function hl.give_item(player, item) end

---Kills a player.
---@param player integer Player number (slot), from 1.
function hl.kill(player) end

---Creates an entity of a class. It spawns later, when the queued actions run.
---@param classname string Class name of the entity, such as weapon_ak47.
---@return integer # the entity number of the new entity
function hl.create_entity(classname) end

---Spawns an entity.
---@param ent integer Entity number of the entity. Players use their slot number.
function hl.spawn_entity(ent) end

---Removes an entity.
---@param ent integer Entity number of the entity. Players use their slot number.
function hl.remove_entity(ent) end

---Finds the next entity whose classname, targetname or target matches a value.
---@param start integer Entity number to search after, 0 to start at the beginning.
---@param field string Which field to search: classname, targetname or target.
---@param value string The text the field must have.
---@return integer # the next matching entity number, or 0 for none
function hl.find_entity(start, field, value) end

---Counts the words in a command line.
---@param line string The command line text.
---@return integer # the number of words
function hl.cmd_argc(line) end

---Gets one word of a command line.
---@param line string The command line text.
---@param index integer Word position, counted from 0.
---@return string # the word at that position, or an empty string
function hl.cmd_argv(line, index) end

---Damages everything around a point, like an explosion.
---@param origin_x number Position in map units. (x)
---@param origin_y number Position in map units. (y)
---@param origin_z number Position in map units. (z)
---@param inflictor integer Entity number of the thing that did the damage, such as a grenade or weapon.
---@param attacker integer Entity number of the attacker who gets the credit.
---@param damage number Amount of damage in health points.
---@param bits integer Kind of damage: bits of hl.DMG.
function hl.radius_damage(origin_x, origin_y, origin_z, inflictor, attacker, damage, bits) end

---Throws away the damage that is collected so far.
function hl.clear_multi_damage() end

---Adds one hit to the collected damage of a victim.
---@param inflictor integer Entity number of the thing that did the damage, such as a grenade or weapon.
---@param victim integer Entity number of the one who is hit or killed.
---@param damage number Amount of damage in health points.
---@param bits integer Kind of damage: bits of hl.DMG.
function hl.add_multi_damage(inflictor, victim, damage, bits) end

---Applies the collected damage.
---@param inflictor integer Entity number of the thing that did the damage, such as a grenade or weapon.
---@param attacker integer Entity number of the attacker who gets the credit.
function hl.apply_multi_damage(inflictor, attacker) end

---Places a planted bomb at a position.
---@param owner integer Entity number of the owner.
---@param origin_x number Position in map units. (x)
---@param origin_y number Position in map units. (y)
---@param origin_z number Position in map units. (z)
---@param angles_x number Facing direction as pitch, yaw and roll in degrees. (x)
---@param angles_y number Facing direction as pitch, yaw and roll in degrees. (y)
---@param angles_z number Facing direction as pitch, yaw and roll in degrees. (z)
function hl.plant_bomb(owner, origin_x, origin_y, origin_z, angles_x, angles_y, angles_z) end

---Throws a head piece from a victim.
---@param victim integer Entity number of the one who is hit or killed.
function hl.spawn_head_gib(victim) end

---Throws random body pieces from a victim.
---@param victim integer Entity number of the one who is hit or killed.
---@param count integer Number of body pieces, 1 to 64 for the action.
function hl.spawn_random_gibs(victim, count) end

---Resets all entities of a class, as at a new round.
---@param classname string Class name of the entity, such as weapon_ak47.
function hl.restart_other(classname) end

---Resets the map entities, as at a new round.
function hl.reset_entities() end

---Removes all entities of a class.
---@param classname string Class name of the entity, such as weapon_ak47.
function hl.remove_other(classname) end

---Creates a dropped weapon box holding a player's weapon.
---@param player integer Player number (slot), from 1.
---@param item integer Entity number of the weapon to put in the box.
---@param model string Path or name of the model.
---@param origin_x number Position in map units. (x)
---@param origin_y number Position in map units. (y)
---@param origin_z number Position in map units. (z)
---@param angles_x number Facing direction as pitch, yaw and roll in degrees. (x)
---@param angles_y number Facing direction as pitch, yaw and roll in degrees. (y)
---@param angles_z number Facing direction as pitch, yaw and roll in degrees. (z)
---@param velocity_x number Speed and direction in units per second. (x)
---@param velocity_y number Speed and direction in units per second. (y)
---@param velocity_z number Speed and direction in units per second. (z)
---@param life number Seconds before the box disappears.
---@param pack_ammo boolean Whether reserve ammo goes into the box.
function hl.create_weapon_box(player, item, model, origin_x, origin_y, origin_z, angles_x, angles_y, angles_z, velocity_x, velocity_y, velocity_z, life, pack_ammo) end

---Takes all weapons from a player, and the armor suit if asked.
---@param player integer Player number (slot), from 1.
---@param remove_suit boolean Whether the armor suit is removed too.
function hl.strip_weapons(player, remove_suit) end

---Sets how much reserve ammo of a kind a player carries.
---@param player integer Player number (slot), from 1.
---@param ammo string Name of the ammo kind, such as 556Nato.
---@param count integer Number of bullets in reserve.
function hl.set_ammo(player, ammo, count) end

---Sets the bullets in the clip of a weapon the player holds. Only for weapons with a clip.
---@param player integer Player number (slot), from 1.
---@param weapon string Class name of the weapon.
---@param count integer Number of bullets in the clip.
function hl.set_clip(player, weapon, count) end

---Sets a player's money.
---@param player integer Player number (slot), from 1.
---@param amount integer Amount of money.
function hl.set_money(player, amount) end

---Adds to a player's money.
---@param player integer Player number (slot), from 1.
---@param amount integer Amount of money.
function hl.give_money(player, amount) end

---Sets a player's armor and helmet.
---@param player integer Player number (slot), from 1.
---@param armor integer Amount of armor points.
---@param helmet boolean Whether the armor includes a helmet.
function hl.set_armor(player, armor, helmet) end

---Moves a player to the Terrorists, the CTs or the spectators.
---@param player integer Player number (slot), from 1.
---@param team string Team name: ct, t or spectator.
function hl.set_team(player, team) end

---Spawns a dead player again.
---@param player integer Player number (slot), from 1.
function hl.respawn(player) end

---Deals damage to a victim.
---@param victim integer Entity number of the one who is hit or killed.
---@param inflictor integer Entity number of the thing that did the damage, such as a grenade or weapon.
---@param attacker integer Entity number of the attacker who gets the credit.
---@param damage number Amount of damage in health points.
---@param bits integer Kind of damage: bits of hl.DMG.
function hl.damage(victim, inflictor, attacker, damage, bits) end

---Changes the look of a player until the next spawn.
---@param player integer Player number (slot), from 1.
---@param model string Name of the player model, such as leet.
function hl.set_player_model(player, model) end

---Sets the model of an entity.
---@param ent integer Entity number of the entity. Players use their slot number.
---@param model string Path or name of the model.
function hl.set_model(ent, model) end

---Moves an entity to a position.
---@param ent integer Entity number of the entity. Players use their slot number.
---@param origin_x number Position in map units. (x)
---@param origin_y number Position in map units. (y)
---@param origin_z number Position in map units. (z)
function hl.set_origin(ent, origin_x, origin_y, origin_z) end

---Sets the speed and direction of an entity.
---@param ent integer Entity number of the entity. Players use their slot number.
---@param velocity_x number Speed and direction in units per second. (x)
---@param velocity_y number Speed and direction in units per second. (y)
---@param velocity_z number Speed and direction in units per second. (z)
function hl.set_velocity(ent, velocity_x, velocity_y, velocity_z) end

---Sets the direction an entity faces.
---@param ent integer Entity number of the entity. Players use their slot number.
---@param angles_x number Facing direction as pitch, yaw and roll in degrees. (x)
---@param angles_y number Facing direction as pitch, yaw and roll in degrees. (y)
---@param angles_z number Facing direction as pitch, yaw and roll in degrees. (z)
function hl.set_angles(ent, angles_x, angles_y, angles_z) end

---Freezes or unfreezes a player.
---@param player integer Player number (slot), from 1.
---@param frozen boolean Whether the player is frozen.
function hl.freeze(player, frozen) end

---Ends the round with a winner or a draw.
---@param winner string Who wins: ct, t or draw.
function hl.end_round(winner) end

---Starts the next round after a delay.
---@param delay number Seconds until the next round starts.
function hl.restart_round(delay) end

---Sets the seconds left on the round timer.
---@param seconds integer Seconds left on the round timer, 0 to 3600.
function hl.set_round_time(seconds) end

---Sends a chat line to one player. Lines over 187 bytes are cut.
---@param player integer Player number (slot), from 1.
---@param text string The text.
function hl.chat(player, text) end

---Sends a chat line to a team.
---@param team string Team name: ct or t.
---@param text string The text.
function hl.chat_team(team, text) end

---Shows text in the middle of a player's screen.
---@param player integer Player number (slot), from 1.
---@param text string The text.
function hl.center_print(player, text) end

---Shows colored text on a player's screen at a chosen place.
---@param player integer Player number (slot), from 1.
---@param channel integer Text channel 1 to 4. A new text replaces the old one on the same channel.
---@param x number Position from left 0 to right 1, or -1 for the center.
---@param y number Position from top 0 to bottom 1, or -1 for the center.
---@param color_x number Red, green and blue, each 0 to 255. (x)
---@param color_y number Red, green and blue, each 0 to 255. (y)
---@param color_z number Red, green and blue, each 0 to 255. (z)
---@param hold number Time in seconds it stays fully shown.
---@param text string The text.
function hl.hud_text(player, channel, x, y, color_x, color_y, color_z, hold, text) end

---Shows a text menu to a player.
---@param player integer Player number (slot), from 1.
---@param keys integer One bit for each number key the menu accepts: 1 for key 1, 2 for key 2, 4 for key 3. Key 0 is 512.
---@param seconds integer Seconds the menu stays, -1 for no limit.
---@param text string The lines of the menu. \n starts a new line; \r, \y, \w and \d color what follows.
function hl.show_menu(player, keys, seconds, text) end

---Plays a sound from an entity.
---@param ent integer Entity number of the entity. Players use their slot number.
---@param sample string Path of the sound file.
function hl.play_sound(ent, sample) end

---Throws an HE, flashbang or smoke grenade.
---@param weapon string Class name of the weapon.
---@param owner integer Entity number of the owner.
---@param origin_x number Position in map units. (x)
---@param origin_y number Position in map units. (y)
---@param origin_z number Position in map units. (z)
---@param velocity_x number Speed and direction in units per second. (x)
---@param velocity_y number Speed and direction in units per second. (y)
---@param velocity_z number Speed and direction in units per second. (z)
---@param time number Seconds until the grenade explodes.
function hl.spawn_grenade(weapon, owner, origin_x, origin_y, origin_z, velocity_x, velocity_y, velocity_z, time) end

---Disconnects a client with a reason.
---@param slot integer Player number (slot).
---@param reason string Text that says why.
function hl.drop_client(slot, reason) end

---Adds a player that your script controls. Take it away with hl.kick.
---@param name string Name of the player.
---@param team string ct or t.
---@return integer # the player number of the bot
function hl.create_bot(name, team) end

---Moves a player of create_bot for this frame. Call it once in each frame.
---@param player integer A player of create_bot.
---@param pitch number Where it looks, in degrees: -89 is up, 89 is down.
---@param yaw number Where it looks, in degrees around.
---@param forward number Speed forward, 250 to run. Less than 0 goes back.
---@param side number Speed to the right.
---@param up number Speed up, in water.
---@param buttons integer The keys it holds, from hl.BUTTON.
function hl.move_bot(player, pitch, yaw, forward, side, up, buttons) end

---Sends a player's information to the clients again.
---@param slot integer Player number (slot).
function hl.update_user_info(slot) end

---Checks whether the ban list filters a player ID.
---@param id string The ID string, such as STEAM_0:1:2.
---@return integer # 1 if the ban list filters the ID, else 0
function hl.filter_user(id) end

---Checks whether a challenge number belongs to an address.
---@param address string The network address, such as a.b.c.d.
---@param challenge integer The challenge number to check.
---@return integer # 1 if the challenge matches, else 0
function hl.check_challenge(address, challenge) end

---Reads the movement settings again and sends them to clients.
function hl.set_movevars() end

---Pauses or unpauses the game.
---@param paused boolean Whether the game is paused.
function hl.set_pause(paused) end

---Asks whether the server has Steam protection.
---@return integer # always 0, as there is no Steam protection
function hl.secure() end

---Gets the build number of the server.
---@return integer # the build number of the server
function hl.build_number() end

---Gets the client fallback setting, which is always empty.
---@return string # always empty
function hl.client_fallback() end

---Gets the number of a loaded sound.
---@param sample string Path of the sound file.
---@return integer # the number of the loaded sound
function hl.sound_index(sample) end

---Asks whether a file is on the list of checked files.
---@param filename string Path of the file.
---@return integer # 1 if the file is listed for checking, else 0
function hl.consistency_file(filename) end

---Adds a file to the resource list of the map.
---@param kind integer Number of the resource type.
---@param name string Path of the file.
---@param size integer Size in bytes.
---@param flags integer 1 when a player cannot play without the file, 0 otherwise.
---@param index integer Number of the file in its list.
function hl.add_resource(kind, name, size, flags, index) end

---Plays a sound from an entity, with volume, pitch and flags.
---@param one boolean Whether the sound goes only to the player of the entity.
---@param ent integer Entity number of the entity. Players use their slot number.
---@param channel integer Sound channel, from hl.CHANNEL. A new sound ends the old one on the same channel.
---@param sample string Path of the sound file.
---@param volume integer Loudness, 0 to 255.
---@param attenuation number How fast the sound fades with distance. Larger values fade sooner.
---@param flags integer 0 to play, 32 to stop, 64 to change the volume, 128 to change the pitch. Add them for more than one.
---@param pitch integer Sound pitch, 100 is normal.
function hl.start_sound(one, ent, channel, sample, volume, attenuation, flags, pitch) end

---Plays a sound from an entity to one player or to all who can hear it.
---@param ent integer Entity number of the entity. Players use their slot number.
---@param receiver integer Player number, or 0 for all who can hear it.
---@param channel integer Sound channel, from hl.CHANNEL. A new sound ends the old one on the same channel.
---@param sample string Path of the sound file.
---@param volume number Loudness, 0 to 1.
---@param attenuation number How fast the sound fades with distance. Larger values fade sooner.
---@param flags integer 0 to play, 32 to stop, 64 to change the volume, 128 to change the pitch. Add them for more than one.
---@param pitch integer Sound pitch, 100 is normal.
---@param emit_flags integer 1 sends it also to players who cannot hear it, 2 only to the player of the entity, 4 plays it at the place of the entity without following it.
---@param origin_x number Position in map units. (x)
---@param origin_y number Position in map units. (y)
---@param origin_z number Position in map units. (z)
---@return integer # 1 if the sound was sent, else 0
function hl.emit_sound2(ent, receiver, channel, sample, volume, attenuation, flags, pitch, emit_flags, origin_x, origin_y, origin_z) end

---Sends an event reliably to one player.
---@param player integer Player number (slot), from 1.
---@param entity integer Entity number that the event comes from.
---@param event integer Number of the event, from hl.precache_event.
---@param delay number Delay in seconds.
---@param origin_x number Position in map units. (x)
---@param origin_y number Position in map units. (y)
---@param origin_z number Position in map units. (z)
---@param angles_x number Facing direction as pitch, yaw and roll in degrees. (x)
---@param angles_y number Facing direction as pitch, yaw and roll in degrees. (y)
---@param angles_z number Facing direction as pitch, yaw and roll in degrees. (z)
---@param fparam1 number First number value of the event.
---@param fparam2 number Second number value of the event.
---@param iparam1 integer First integer value of the event.
---@param iparam2 integer Second integer value of the event.
---@param bparam1 boolean First true or false value of the event.
---@param bparam2 boolean Second true or false value of the event.
function hl.play_reliable_event(player, entity, event, delay, origin_x, origin_y, origin_z, angles_x, angles_y, angles_z, fparam1, fparam2, iparam1, iparam2, bparam1, bparam2) end

---Removes unprintable characters from text.
---@param text string The text.
---@return string # the text without unprintable characters
function hl.strip_unprintable(text) end

---Removes a console command.
---@param name string The command word.
function hl.remove_command(name) end

---Lists the commands and variables that start with a text.
---@param prefix string Start of the names to match.
---@return string # the matching names, one per line
function hl.command_matches(prefix) end

---Gets the command after a name, in name order.
---@param after string The name to start after, or an empty string for the first one.
---@return string # the next command name, or empty at the end
function hl.next_command(after) end

---Gets the server variable after a name, in name order.
---@param after string The name to start after, or an empty string for the first one.
---@return string # the next variable name, or empty at the end
function hl.next_cvar(after) end

---Sets one value in the server, local or player settings string.
---@param buffer string Which settings string: serverinfo, localinfo or userinfo.
---@param player integer Player number (slot), from 1.
---@param key string Name of the setting.
---@param value string The value.
---@return integer # 1 if the value was set, 0 if refused
function hl.set_info_value(buffer, player, key, value) end

---Gets the largest size of a settings string.
---@param buffer string Which settings string: serverinfo, localinfo or userinfo.
---@return integer # the largest size of the settings string
function hl.info_buffer_size(buffer) end

---Gets a whole settings string.
---@param buffer string Which settings string: serverinfo, localinfo or userinfo.
---@param player integer Player number (slot), from 1.
---@return string # the whole settings string
function hl.info_buffer(buffer, player) end

---Gives an entity a map setting. Set before it spawns, it counts at spawn.
---@param ent integer Entity number of the entity. Players use their slot number.
---@param key string Name of the setting.
---@param value string The new value, as a text.
function hl.set_key(ent, key, value) end

---Renames the class of an entity, not for players or the world. It behaves as before.
---@param ent integer Entity number of the entity. Players use their slot number.
---@param class string Class name of the entity.
function hl.set_class(ent, class) end

---Sets the collision box of an entity.
---@param ent integer Entity number of the entity. Players use their slot number.
---@param mins_x number Lower corner of the box, relative to the entity. (x)
---@param mins_y number Lower corner of the box, relative to the entity. (y)
---@param mins_z number Lower corner of the box, relative to the entity. (z)
---@param maxs_x number Upper corner of the box, relative to the entity. (x)
---@param maxs_y number Upper corner of the box, relative to the entity. (y)
---@param maxs_z number Upper corner of the box, relative to the entity. (z)
function hl.set_size(ent, mins_x, mins_y, mins_z, maxs_x, maxs_y, maxs_z) end

---Makes an entity think now.
---@param ent integer Entity number of the entity. Players use their slot number.
function hl.call_think(ent) end

---Makes an entity touch another now.
---@param ent integer Entity number of the entity. Players use their slot number.
---@param other integer Entity number of the other entity.
function hl.call_touch(ent, other) end

---Makes an entity be used now.
---@param ent integer Entity number of the entity. Players use their slot number.
---@param activator integer Entity number of the one that started the use.
function hl.call_use(ent, activator) end

---Reads a number of a weapon class: clip, max_ammo, slot, position, flags or weight.
---@param class string Class name of the weapon.
---@param field string clip, max_ammo, slot, position, flags or weight.
---@return integer # the value of the asked weapon setting
function hl.item_info(class, field) end

---Changes a number of a weapon class until the map changes.
---@param class string Class name of the weapon.
---@param field string clip, max_ammo, slot, position, flags or weight.
---@param value integer The value.
function hl.set_item_info(class, field, value) end

---Gives one player another HUD list for a weapon class: its icons, ammo sign and crosshair. It lasts until the player or the map changes.
---@param player integer Player number (slot), from 1.
---@param class string Class name of the weapon.
---@param list string The list sprites/LIST.txt without its ending, such as mymod/rifle. Empty for the one of the class.
function hl.set_weapon_hud(player, class, list) end

---Runs an event or question of an entity, with or without plugin hooks.
---@param ent integer Entity number of the entity. Players use their slot number.
---@param event string Name of the event to run, such as think or touch.
---@param other integer Entity number of the other entity.
---@param hooks boolean Whether plugin hooks run for the event.
function hl.call_class(ent, event, other, hooks) end

---Plays a loaded event to the players chosen by the flags.
---@param flags integer Bit flags that choose which players get the event.
---@param invoker integer Entity number that caused the event.
---@param event integer Number of the event, from hl.precache_event.
---@param delay number Delay in seconds.
---@param origin_x number Position in map units. (x)
---@param origin_y number Position in map units. (y)
---@param origin_z number Position in map units. (z)
---@param angles_x number Facing direction as pitch, yaw and roll in degrees. (x)
---@param angles_y number Facing direction as pitch, yaw and roll in degrees. (y)
---@param angles_z number Facing direction as pitch, yaw and roll in degrees. (z)
---@param fparam1 number First number value of the event.
---@param fparam2 number Second number value of the event.
---@param iparam1 integer First integer value of the event.
---@param iparam2 integer Second integer value of the event.
---@param bparam1 boolean First true or false value of the event.
---@param bparam2 boolean Second true or false value of the event.
function hl.playback_event(flags, invoker, event, delay, origin_x, origin_y, origin_z, angles_x, angles_y, angles_z, fparam1, fparam2, iparam1, iparam2, bparam1, bparam2) end

---@alias hl.PlayerField
---| '"money"' # Money in dollars.
---| '"deaths"' # Number of deaths.
---| '"team_kills"' # Teammates killed since joining the game.
---| '"hostages_killed"' # Hostages this player has killed.
---| '"player_team"' # Team: 0 none, 1 Terrorist, 2 CT, 3 spectator.
---| '"is_vip"' # Whether the player is the VIP.
---| '"escaped"' # Whether the player has escaped.
---| '"team_changed"' # Whether the player changed team this round.
---| '"receives_no_money_next_round"' # Whether the player gets no money at the next round.
---| '"just_killed_teammate"' # Whether the player killed a teammate and has not respawned since.
---| '"punished_for_tk"' # Whether a team kill punishment is waiting.
---| '"user_id"' # The server's ID number for this connection.
---| '"dominated"' # Bit mask of the players this player dominates.
---| '"model_name"' # Model: 0 none, 1 urban, 2 terror, 3 leet, 4 arctic, 5 gsg9, 6 gign, 7 sas, 8 guerilla, 9 vip.
---| '"armor_type"' # Armor: 0 none, 1 vest, 2 vest and helmet.
---| '"has_defuser"' # Whether the player has a defuse kit.
---| '"has_nightvision"' # Whether the player owns night vision goggles.
---| '"night_vision_on"' # Whether night vision is switched on.
---| '"has_c4"' # Whether the player carries the bomb.
---| '"has_primary"' # Whether the player has a primary weapon.
---| '"owns_shield"' # Whether the player has the tactical shield.
---| '"shield_drawn"' # Whether the shield is raised.
---| '"long_jump"' # Whether the player has the long jump module.
---| '"infinite_reserve"' # Whether the reserve ammo never runs out.
---| '"active_item"' # Entity number of the weapon in hand, or none.
---| '"last_item"' # Entity number of the weapon held before, or none.
---| '"client_active_item"' # Weapon in hand as last told to the client.
---| '"item_slot1"' # First weapon in inventory slot 1 (primary), or none.
---| '"item_slot2"' # First weapon in inventory slot 2 (pistol), or none.
---| '"item_slot3"' # First weapon in inventory slot 3 (knife), or none.
---| '"item_slot4"' # First weapon in inventory slot 4 (grenades), or none.
---| '"item_slot5"' # First weapon in inventory slot 5 (bomb), or none.
---| '"ammo_338magnum"' # Reserve ammo of .338 Magnum.
---| '"ammo_762nato"' # Reserve ammo of 7.62 NATO.
---| '"ammo_556natobox"' # Reserve ammo of 5.56 NATO box (M249).
---| '"ammo_556nato"' # Reserve ammo of 5.56 NATO.
---| '"ammo_buckshot"' # Reserve shotgun shells.
---| '"ammo_45acp"' # Reserve ammo of .45 ACP.
---| '"ammo_57mm"' # Reserve ammo of 5.7 mm.
---| '"ammo_50ae"' # Reserve ammo of .50 AE.
---| '"ammo_357sig"' # Reserve ammo of .357 SIG.
---| '"ammo_9mm"' # Reserve ammo of 9 mm.
---| '"ammo_flashbang"' # Number of flashbangs carried.
---| '"ammo_hegrenade"' # Number of HE grenades carried.
---| '"ammo_smokegrenade"' # Number of smoke grenades carried.
---| '"ammo_c4"' # Number of bombs carried.
---| '"next_attack"' # Time before the player can attack again, in seconds.
---| '"can_shoot"' # Whether the player may shoot. False during freeze time.
---| '"velocity_modifier"' # Slowdown after a hit, 1 is normal speed.
---| '"player_fall_velocity"' # Speed of the current fall.
---| '"last_hit_group"' # Body part of the last hit: 1 head, 2 chest, 3 stomach, 4 and 5 arms, 6 and 7 legs.
---| '"blood_color"' # Blood color: -1 none, 247 red, 195 yellow.
---| '"penetration_level"' # How many things the current bullet went through before this player.
---| '"weapon_volume"' # Loudness of the last shot.
---| '"weapon_flash"' # Brightness of the last shot's muzzle flash.
---| '"eject_brass"' # Server time when the weapon throws its shell, 0 for none.
---| '"last_zoom"' # Zoom field of view to return to after a sniper shot, in degrees.
---| '"resume_zoom"' # Whether the zoom returns after the shot.
---| '"new_movement"' # Whether the client uses the newer movement version.
---| '"on_train"' # Whether the player is driving a train.
---| '"tank"' # Mounted gun the player last used, or none.
---| '"is_defusing"' # Whether the player is defusing the bomb.
---| '"bomb_target"' # Entity number of the bomb site zone last touched, or none.
---| '"zoom_fov"' # Current field of view in degrees.
---| '"hide_hud"' # Bit flags of hidden screen parts: 1 weapons, 2 flashlight, 8 health, 16 timer, 32 money, 64 crosshair.
---| '"flash_battery"' # Flashlight battery charge.
---| '"flash_light_time"' # Server time of the next flashlight battery change.
---| '"progress_start"' # Server time when the progress bar started.
---| '"progress_end"' # Server time when the progress bar ends.
---| '"blind_until"' # Server time when the flash blindness ends.
---| '"blind_start"' # Server time when the last flash blinded the player.
---| '"blind_hold"' # Seconds the screen stays fully blinded.
---| '"blind_fade"' # Seconds the blindness takes to fade out.
---| '"blind_alpha"' # Strength of the last flash, 0 to 255.
---| '"drown_damage"' # Drowning damage taken and not yet given back.
---| '"drown_restored"' # Drowning damage already given back.
---| '"time_damage_last"' # Server time when damage over time was last checked.
---| '"respawn_at"' # Server time of a forced respawn, 0 for none.
---| '"dead_time"' # Server time when the player finished dying.
---| '"death_think"' # Whether the game is running the player's death steps.
---| '"num_spawns"' # Number of spawns this round.
---| '"not_killed"' # When false, the next spawn sends the screen settings again.
---| '"spawn_protection_end"' # Server time when spawn protection ends.
---| '"suicide_time"' # Server time before which the kill command does nothing.
---| '"joining_state"' # Join step: 0 joined, 1 welcome text, 2 show team menu, 3 picking team, 4 entering game.
---| '"just_connected"' # Whether the player has connected but not yet entered the game.
---| '"menu"' # Open menu: 0 none, 1 team, 3 appearance, 4 to 10 buy, 11 to 13 radio, 15 plugin.
---| '"vgui_menus"' # Whether the client uses graphical menus.
---| '"show_hints"' # Whether the client wants hints.
---| '"auto_weapon_switch"' # Switch to new weapons: 0 never, 1 if heavier, 2 same but not while attacking.
---| '"mission_briefing"' # Whether the welcome briefing is still shown.
---| '"intro_camera"' # Camera entity a joining player looks through, or none.
---| '"intro_camera_time"' # Server time when the join view moves to the next camera.
---| '"display_history"' # Bit flags of hints the player has already seen.
---| '"observer_target"' # Entity number of the player being watched, or none.
---| '"observer_last_mode"' # Camera mode chosen with specmode.
---| '"observer_weapon"' # Weapon ID shown on the spectator's screen.
---| '"observer_auto_director"' # Whether the spectator camera is run by the auto director.
---| '"observer_c4_state"' # Bomb icon state shown to the spectator.
---| '"observer_has_defuser"' # Whether the spectator sees the defuse kit icon.
---| '"was_following"' # Whether the watched player died and the camera roams until another lives.
---| '"next_follow_time"' # Server time before which the spectator cannot switch target.
---| '"next_observer_input"' # Server time before which spectator keys are ignored.
---| '"can_switch_observer_modes"' # Whether the spectator may change camera mode.
---| '"observer_locked"' # Whether the player is held in the death camera.
---| '"button_last"' # Keys held in the last checked command, as bit flags.
---| '"button_pressed"' # Keys that went down in this frame, as bit flags.
---| '"button_released"' # Keys that were let go in this frame, as bit flags.
---| '"last_movement"' # Server time of the last key change.
---| '"idle_check_time"' # Server time of the next idle check.
---| '"old_view_angle_x"' # Pitch at the last idle check.
---| '"old_view_angle_y"' # Yaw at the last idle check.
---| '"old_view_angle_z"' # Roll at the last idle check.
---| '"random_seed"' # Random seed of the current command.
---| '"next_radio_time"' # Server time until which the player cannot use the radio.
---| '"radio_messages"' # Radio messages left this round.
---| '"ignore_radio"' # Whether the player ignores radio messages.
---| '"ignore_chat"' # Chat filter: 0 reads all, 1 reads only teammates, 2 reads nobody.
---| '"auto_follow_time"' # Server time until which bots do not follow this player on their own.
---| '"current_kick_vote"' # User ID the player votes to kick, or 0.
---| '"next_vote_time"' # Server time when the player may vote again.
---| '"map_vote"' # Map number in the cycle that the player votes for, or 0.
---| '"time_check_allowed"' # Time in whole seconds after which timeleft answers again.
---| '"custom_spray_frames"' # Number of pictures in the player's spray logo, -1 for none.
---| '"next_decal_time"' # Server time when the next spray is allowed.
---| '"next_status_bar_time"' # Server time of the next status bar update.
---| '"status_bar_hide_time"' # Server time when the aimed target's information is cleared.
---| '"next_signals_time"' # Server time of the next zone signal check.
---| '"game_hud_initialized"' # Whether the game has set up this player's screen.
---| '"init_hud"' # Whether the next update resets the client's screen.
---| '"weapon_data_sent"' # Whether the client has received its weapon data since spawning.
---| '"location"' # Name of the radar place the player is in.
---| '"location_time"' # Server time of the last location update.
---| '"new_name"' # Name a dead player asked for, set at the next spawn.
---| '"status_bar_string"' # Status bar text last sent.
---| '"status_bar_state_1"' # First status bar value last sent, which is not used.
---| '"status_bar_state_2"' # Status bar target type last sent: 1 teammate, 2 enemy, 3 hostage.
---| '"status_bar_state_3"' # Status bar target name value last sent.
---| '"status_bar_state_4"' # Status bar target health last sent.
---| '"anim_extension"' # Name that picks the player animations of the weapon.
---| '"gait_sequence_number"' # Number of the leg animation.
---| '"gait_frame"' # Position in the leg animation.
---| '"gait_yaw"' # Direction of the legs in degrees.
---| '"gait_movement"' # Distance moved that drives the leg animation.
---| '"anim_yaw"' # Yaw used by the player animation, in degrees.
---| '"anim_pitch"' # Pitch used by the player animation, in degrees.
---| '"yaw_modifier"' # Factor that bends the body toward the view direction.
---| '"activity"' # Number of the current animation activity.
---| '"ideal_activity"' # Number of the wanted animation activity.
---| '"sequence_finished"' # Whether the animation has finished.
---| '"sequence_loops"' # Whether the animation repeats.
---| '"anim_frame_rate"' # Frame rate of the current animation.
---| '"flinch_time"' # Server time of the last flinch.
---| '"last_fired"' # Server time of the last shot.
---| '"throw_direction"' # How the body is thrown at death: 0 none, 1 forward, 2 backward, 3 with the hit, 4 bomb, 5 grenade, 6 other.
---| '"player_model_index"' # Model number of the player's current model.
---| '"headshot_killed"' # Whether the player died from a headshot.
---| '"high_damage"' # Whether the last hit did heavy damage.
---| '"killed_by_bomb"' # Whether the player was killed by the bomb.
---| '"killed_by_grenade"' # Whether the player was killed by a grenade.
---| '"blast_vector_x"' # Blast direction of the death, x part.
---| '"blast_vector_y"' # Blast direction of the death, y part.
---| '"blast_vector_z"' # Blast direction of the death, z part.
---| '"time_based_damage_1"' # Paralysis countdown of damage over time.
---| '"time_based_damage_2"' # Nerve gas countdown of damage over time.
---| '"time_based_damage_3"' # Poison countdown of damage over time.
---| '"time_based_damage_4"' # Radiation countdown of damage over time.
---| '"time_based_damage_5"' # Drowning recovery countdown.
---| '"time_based_damage_6"' # Acid countdown of damage over time.
---| '"time_based_damage_7"' # Slow burn countdown of damage over time.
---| '"time_based_damage_8"' # Slow freeze countdown of damage over time.
---| '"time_based_damage_last_tick"' # Server time when damage over time was last checked.
---| '"last_attacked_teammate_time"' # Server time of the last hit on a teammate.
---| '"spawn_protection_effects"' # Whether the spawn protection visual effect is on.
---| '"client_health"' # Health last sent to the client.
---| '"client_battery"' # Armor last sent to the client.
---| '"client_hide_hud"' # Hidden screen parts last sent to the client.
---| '"client_fov"' # Field of view last sent to the client, in degrees.
---| '"hud_damage"' # Damage amount of the last damage notice to the client.
---| '"damage_type"' # Damage type bits for the client's damage icons.
---| '"train"' # Train control display value.
---| '"geiger_range_prev"' # Geiger counter range last sent.
---| '"last_account"' # Money last sent to the client.
---| '"last_client_health"' # Health last sent for the health display.
---| '"geiger_range"' # Distance to the nearest radiation source.
---| '"geiger_delay"' # Server time of the next Geiger counter update.
---| '"next_radar_update"' # Server time of the next radar update.
---| '"next_account_health_update"' # Server time of the next money and health update.
---| '"last_radar_origin_x"' # Position last sent to the radar, x part.
---| '"last_radar_origin_y"' # Position last sent to the radar, y part.
---| '"last_radar_origin_z"' # Position last sent to the radar, z part.
---| '"weapon_hud_sent"' # Whether the client has received its weapon data.
---| '"full_update_time"' # Server time kept to limit how often fullupdate is used.
---| '"night_vision_time"' # Server time kept to limit how often night vision is switched.
---| '"list_maps_time"' # Server time kept to limit how often listmaps is used.
---| '"vote_map_time"' # Server time kept to limit how often votemap is used.
---| '"list_players_time"' # Server time kept to limit how often listplayers is used.
---| '"vote_time"' # Server time kept to limit how often vote is used.
---| '"last_talk_time"' # Server time of the last chat line, for flood checks.
---| '"last_say_time"' # Server time of the last say, for flood checks.
---| '"last_say_team_time"' # Server time of the last team say, for flood checks.
---| '"signals"' # Zone bits noted since the last check: 1 buy, 2 bomb, 4 rescue, 8 escape, 16 VIP safety.
---| '"signal_state"' # Zones the player is in: 1 buy, 2 bomb, 4 rescue, 8 escape, 16 VIP safety.
---| '"hints_queued"' # Number of hints waiting to be shown.
---| '"hint_end_time"' # Server time when the current hint ends.
---| '"autobuy_string"' # The player's autobuy list.
---| '"rebuy_string"' # The player's saved rebuy list.
---| '"in_rebuy"' # Whether a rebuy is running.
---| '"movement_version"' # Movement version number the client uses.
---| '"carried_item_id_1"' # Count of carried items of built-in type 0.
---| '"carried_item_id_2"' # Count of carried items of built-in type 1.
---| '"carried_item_id_3"' # Count of carried antidotes.
---| '"carried_item_id_4"' # Count of carried security cards.

---@alias hl.WeaponField
---| '"weapon_owner"' # Entity number of the player who holds the weapon, or none.
---| '"next_item"' # Next weapon in the same inventory slot, or none.
---| '"weapon_id"' # Weapon kind number, such as 16 USP, 28 AK-47 or 29 knife.
---| '"clip"' # Bullets in the clip, -1 for weapons without a clip.
---| '"default_ammo"' # Ammo that a new copy gives its owner.
---| '"primary_ammo_type"' # Ammo slot of the main ammo.
---| '"secondary_ammo_type"' # Ammo slot of the second ammo.
---| '"client_clip"' # Clip count last sent to the client.
---| '"client_weapon_state"' # Weapon state bits last sent to the client.
---| '"weapon_state"' # State bits: 1 USP silenced, 2 glock burst, 4 M4A1 silenced, 8 left elite, 16 famas burst, 32 shield drawn.
---| '"item_max_speed"' # Player speed limit while this weapon is held.
---| '"next_primary_attack"' # Seconds until the primary attack is allowed again.
---| '"next_secondary_attack"' # Seconds until the secondary attack is allowed again.
---| '"time_weapon_idle"' # Seconds until the next idle step.
---| '"next_reload"' # Time of the next reload step.
---| '"last_fire"' # Server time of the last shot, used for spread.
---| '"last_fire_time"' # Server time of the last shot.
---| '"decrease_shots_fired"' # Server time when the shot count starts to fall again.
---| '"shots_fired"' # Shots in the current burst of fire.
---| '"delay_fire"' # Whether the next shot must wait for the trigger.
---| '"in_reload"' # Whether the weapon is reloading.
---| '"in_special_reload"' # Shell reload step: 0 none, 1 started, 2 loading a shell.
---| '"fire_on_empty"' # Whether an attack is tried with an empty weapon.
---| '"play_empty_sound"' # Whether the empty click may play.
---| '"accuracy"' # Current accuracy value of the weapon.
---| '"glock18_shoot"' # Time of the next shot in a glock burst.
---| '"glock18_shots_fired"' # Shots fired in the glock burst.
---| '"famas_shoot"' # Time of the next shot in a famas burst.
---| '"famas_shots_fired"' # Shots fired in the famas burst.
---| '"burst_spread"' # Spread used by the famas burst.
---| '"swing"' # Knife swing counter that picks the animation.
---| '"direction"' # Side the recoil moves to. True is the positive side.
---| '"start_throw"' # Time when the grenade pin was pulled, 0 for no throw.
---| '"release_throw"' # Throw release time: 0 while attack is held, -1 for none.
---| '"started_arming"' # Whether bomb planting has started.
---| '"armed_time"' # Server time when the bomb is armed.
---| '"bomb_placed_animation"' # Whether the planting animation was shown.
---| '"item_slot"' # Inventory slot of this weapon kind, counted from 0.
---| '"item_position"' # Position within its slot.
---| '"item_flags"' # Flag bits of this weapon kind, such as 2 no auto reload and 16 used up.
---| '"item_weight"' # Weight that ranks weapons for automatic switching.
---| '"max_clip"' # Size of a full clip, -1 for none.
---| '"max_ammo1"' # Most reserve ammo of the main kind.
---| '"max_ammo2"' # Most reserve ammo of the second kind.

---@alias hl.RulesField
---| '"freeze_period"' # Whether freeze time is running.
---| '"bomb_dropped"' # Whether the bomb lies on the ground.
---| '"bomb_planted"' # Whether a planted bomb is in the world.
---| '"target_bombed"' # Whether the bomb exploded at a bomb site.
---| '"bomb_defused"' # Whether the bomb was defused.
---| '"c4_timer"' # Fuse of a planted bomb in seconds.
---| '"c4_player_index"' # Place in the Terrorist rotation that gets the bomb.
---| '"round_time"' # Round length in seconds.
---| '"freeze_time"' # Freeze time in seconds.
---| '"round_time_seconds"' # Length of the current phase in seconds.
---| '"round_start_time"' # Server time when the current phase started.
---| '"round_start_time_real"' # Server time when the round started, kept in overtime.
---| '"restart_round_time"' # Server time of the next round restart, 0 for none.
---| '"hostages_rescued"' # Hostages rescued this round.
---| '"win_status"' # Round winner: 0 none, 1 CT, 2 Terrorists, 3 draw.
---| '"ct_wins"' # Rounds won by the CTs.
---| '"t_wins"' # Rounds won by the Terrorists.
---| '"account_ct"' # Team money the CTs get at the next round.
---| '"account_t"' # Team money the Terrorists get at the next round.
---| '"loser_bonus"' # Money bonus for the losing team next round.
---| '"consecutive_ct_loses"' # CT losses in a row.
---| '"consecutive_t_loses"' # Terrorist losses in a row.
---| '"num_ct"' # Number of CT players at the last count.
---| '"num_t"' # Number of Terrorist players at the last count.
---| '"num_spawnable_ct"' # CT players who are out of the appearance menu.
---| '"num_spawnable_t"' # Terrorist players who are out of the appearance menu.
---| '"limit_teams"' # Largest allowed team size difference.
---| '"unbalanced_rounds"' # Rounds in a row with teams two or more players apart.
---| '"num_escapers"' # Number of players who have to escape.
---| '"have_escaped"' # Number of players who have escaped.
---| '"num_escape_rounds"' # Number of escape rounds played.
---| '"complete_reset"' # Whether the next restart resets the whole match.
---| '"max_idle_period"' # Seconds without key presses before a player is kicked.
---| '"game_over"' # Whether the end of match pause has begun.
---| '"game_started"' # Whether the first round has begun.
---| '"needed_players"' # Whether the round is not scored because a team had no players.
---| '"intermission_start"' # Server time when the end of match pause began.
---| '"intermission_end"' # Server time when the end of match pause ends.
---| '"end_intermission_button"' # Whether a player pressed a key to end the pause.
---| '"game_start_time"' # Server time when the match started.
---| '"total_rounds_played"' # Number of rounds played.
---| '"max_rounds"' # Round limit, 0 for none.
---| '"max_rounds_won"' # Win limit, 0 for none.
---| '"round_win_difference"' # Lead in rounds needed to win the match.
---| '"time_limit"' # Server time when the map ends, as of the last time limit check.
---| '"next_periodic_think"' # Server time of the next periodic rules check.
---| '"allow_spectators_sent"' # Spectator setting last sent to clients.
---| '"force_camera"' # Value of mp_forcecamera.
---| '"force_chase_cam"' # Value of mp_forcechasecam.
---| '"fade_to_black"' # Value of mp_fadetoblack.
---| '"map_cameras"' # Number of cameras in the map, -1 before the first check.
---| '"map_has_bomb_target"' # Whether the map has a bomb target.
---| '"map_has_bomb_zone"' # Whether the map has a bomb zone.
---| '"map_has_buy_zone"' # Whether the map has a buy zone.
---| '"map_has_rescue_zone"' # Whether the map has a hostage rescue zone.
---| '"map_has_escape_zone"' # Whether the map has an escape zone.
---| '"map_has_vip_safety_zone"' # Whether the map has a VIP safety zone.
---| '"total_gun_count"' # Guns placed by the map's armory items.
---| '"total_grenade_count"' # Grenades placed by the map's armory items.
---| '"total_armour_count"' # Armor items placed by the map's armory items.
---| '"vip"' # Entity number of the VIP, or none.
---| '"consecutive_vip"' # Rounds in a row with the same VIP.
---| '"last_vip_pick"' # Position among the CTs of the last VIP pick.
---| '"vip_queue1"' # First player waiting to be VIP, or none.
---| '"vip_queue2"' # Second player waiting to be VIP, or none.
---| '"vip_queue3"' # Third player waiting to be VIP, or none.
---| '"vip_queue4"' # Fourth player waiting to be VIP, or none.
---| '"vip_queue5"' # Fifth player waiting to be VIP, or none.
---| '"spawn_points"' # Number of spawn points.
---| '"last_ct_spawn"' # Last spawn point used for a CT, or none.
---| '"last_t_spawn"' # Last spawn point used for a Terrorist, or none.
---| '"ct_cant_buy"' # Whether the map forbids CTs to buy.
---| '"t_cant_buy"' # Whether the map forbids Terrorists to buy.
---| '"bomb_radius"' # Blast radius of the bomb in map units.
---| '"plant_c4_anywhere"' # Whether the bomb can be planted anywhere.
---| '"jump_height"' # Value of mp_jump_height.
---| '"stored_spectator_value"' # Last seen value of the spectator setting.
---| '"training"' # Whether this is a training map.
---| '"training_fill_account_time"' # Server time when the training map refills money.
---| '"training_in_buy_area"' # Whether the trainee is in the buy area.
---| '"training_visited_buy_area"' # Whether the trainee has visited the buy area.
---| '"training_vgui_menus"' # Whether the training map uses graphical menus.
---| '"map_votes_1"' # Votes for map number 1 of the map cycle, and likewise up to map_votes_100.
---| '"map_votes_2"' # Votes for map number 1 of the map cycle, and likewise up to map_votes_100.
---| '"map_votes_3"' # Votes for map number 1 of the map cycle, and likewise up to map_votes_100.
---| '"map_votes_4"' # Votes for map number 1 of the map cycle, and likewise up to map_votes_100.
---| '"map_votes_5"' # Votes for map number 1 of the map cycle, and likewise up to map_votes_100.
---| '"map_votes_6"' # Votes for map number 1 of the map cycle, and likewise up to map_votes_100.
---| '"map_votes_7"' # Votes for map number 1 of the map cycle, and likewise up to map_votes_100.
---| '"map_votes_8"' # Votes for map number 1 of the map cycle, and likewise up to map_votes_100.
---| '"map_votes_9"' # Votes for map number 1 of the map cycle, and likewise up to map_votes_100.
---| '"map_votes_10"' # Votes for map number 1 of the map cycle, and likewise up to map_votes_100.
---| '"map_votes_11"' # Votes for map number 1 of the map cycle, and likewise up to map_votes_100.
---| '"map_votes_12"' # Votes for map number 1 of the map cycle, and likewise up to map_votes_100.
---| '"map_votes_13"' # Votes for map number 1 of the map cycle, and likewise up to map_votes_100.
---| '"map_votes_14"' # Votes for map number 1 of the map cycle, and likewise up to map_votes_100.
---| '"map_votes_15"' # Votes for map number 1 of the map cycle, and likewise up to map_votes_100.
---| '"map_votes_16"' # Votes for map number 1 of the map cycle, and likewise up to map_votes_100.
---| '"map_votes_17"' # Votes for map number 1 of the map cycle, and likewise up to map_votes_100.
---| '"map_votes_18"' # Votes for map number 1 of the map cycle, and likewise up to map_votes_100.
---| '"map_votes_19"' # Votes for map number 1 of the map cycle, and likewise up to map_votes_100.
---| '"map_votes_20"' # Votes for map number 1 of the map cycle, and likewise up to map_votes_100.
---| '"map_votes_21"' # Votes for map number 1 of the map cycle, and likewise up to map_votes_100.
---| '"map_votes_22"' # Votes for map number 1 of the map cycle, and likewise up to map_votes_100.
---| '"map_votes_23"' # Votes for map number 1 of the map cycle, and likewise up to map_votes_100.
---| '"map_votes_24"' # Votes for map number 1 of the map cycle, and likewise up to map_votes_100.
---| '"map_votes_25"' # Votes for map number 1 of the map cycle, and likewise up to map_votes_100.
---| '"map_votes_26"' # Votes for map number 1 of the map cycle, and likewise up to map_votes_100.
---| '"map_votes_27"' # Votes for map number 1 of the map cycle, and likewise up to map_votes_100.
---| '"map_votes_28"' # Votes for map number 1 of the map cycle, and likewise up to map_votes_100.
---| '"map_votes_29"' # Votes for map number 1 of the map cycle, and likewise up to map_votes_100.
---| '"map_votes_30"' # Votes for map number 1 of the map cycle, and likewise up to map_votes_100.
---| '"map_votes_31"' # Votes for map number 1 of the map cycle, and likewise up to map_votes_100.
---| '"map_votes_32"' # Votes for map number 1 of the map cycle, and likewise up to map_votes_100.
---| '"map_votes_33"' # Votes for map number 1 of the map cycle, and likewise up to map_votes_100.
---| '"map_votes_34"' # Votes for map number 1 of the map cycle, and likewise up to map_votes_100.
---| '"map_votes_35"' # Votes for map number 1 of the map cycle, and likewise up to map_votes_100.
---| '"map_votes_36"' # Votes for map number 1 of the map cycle, and likewise up to map_votes_100.
---| '"map_votes_37"' # Votes for map number 1 of the map cycle, and likewise up to map_votes_100.
---| '"map_votes_38"' # Votes for map number 1 of the map cycle, and likewise up to map_votes_100.
---| '"map_votes_39"' # Votes for map number 1 of the map cycle, and likewise up to map_votes_100.
---| '"map_votes_40"' # Votes for map number 1 of the map cycle, and likewise up to map_votes_100.
---| '"map_votes_41"' # Votes for map number 1 of the map cycle, and likewise up to map_votes_100.
---| '"map_votes_42"' # Votes for map number 1 of the map cycle, and likewise up to map_votes_100.
---| '"map_votes_43"' # Votes for map number 1 of the map cycle, and likewise up to map_votes_100.
---| '"map_votes_44"' # Votes for map number 1 of the map cycle, and likewise up to map_votes_100.
---| '"map_votes_45"' # Votes for map number 1 of the map cycle, and likewise up to map_votes_100.
---| '"map_votes_46"' # Votes for map number 1 of the map cycle, and likewise up to map_votes_100.
---| '"map_votes_47"' # Votes for map number 1 of the map cycle, and likewise up to map_votes_100.
---| '"map_votes_48"' # Votes for map number 1 of the map cycle, and likewise up to map_votes_100.
---| '"map_votes_49"' # Votes for map number 1 of the map cycle, and likewise up to map_votes_100.
---| '"map_votes_50"' # Votes for map number 1 of the map cycle, and likewise up to map_votes_100.
---| '"map_votes_51"' # Votes for map number 1 of the map cycle, and likewise up to map_votes_100.
---| '"map_votes_52"' # Votes for map number 1 of the map cycle, and likewise up to map_votes_100.
---| '"map_votes_53"' # Votes for map number 1 of the map cycle, and likewise up to map_votes_100.
---| '"map_votes_54"' # Votes for map number 1 of the map cycle, and likewise up to map_votes_100.
---| '"map_votes_55"' # Votes for map number 1 of the map cycle, and likewise up to map_votes_100.
---| '"map_votes_56"' # Votes for map number 1 of the map cycle, and likewise up to map_votes_100.
---| '"map_votes_57"' # Votes for map number 1 of the map cycle, and likewise up to map_votes_100.
---| '"map_votes_58"' # Votes for map number 1 of the map cycle, and likewise up to map_votes_100.
---| '"map_votes_59"' # Votes for map number 1 of the map cycle, and likewise up to map_votes_100.
---| '"map_votes_60"' # Votes for map number 1 of the map cycle, and likewise up to map_votes_100.
---| '"map_votes_61"' # Votes for map number 1 of the map cycle, and likewise up to map_votes_100.
---| '"map_votes_62"' # Votes for map number 1 of the map cycle, and likewise up to map_votes_100.
---| '"map_votes_63"' # Votes for map number 1 of the map cycle, and likewise up to map_votes_100.
---| '"map_votes_64"' # Votes for map number 1 of the map cycle, and likewise up to map_votes_100.
---| '"map_votes_65"' # Votes for map number 1 of the map cycle, and likewise up to map_votes_100.
---| '"map_votes_66"' # Votes for map number 1 of the map cycle, and likewise up to map_votes_100.
---| '"map_votes_67"' # Votes for map number 1 of the map cycle, and likewise up to map_votes_100.
---| '"map_votes_68"' # Votes for map number 1 of the map cycle, and likewise up to map_votes_100.
---| '"map_votes_69"' # Votes for map number 1 of the map cycle, and likewise up to map_votes_100.
---| '"map_votes_70"' # Votes for map number 1 of the map cycle, and likewise up to map_votes_100.
---| '"map_votes_71"' # Votes for map number 1 of the map cycle, and likewise up to map_votes_100.
---| '"map_votes_72"' # Votes for map number 1 of the map cycle, and likewise up to map_votes_100.
---| '"map_votes_73"' # Votes for map number 1 of the map cycle, and likewise up to map_votes_100.
---| '"map_votes_74"' # Votes for map number 1 of the map cycle, and likewise up to map_votes_100.
---| '"map_votes_75"' # Votes for map number 1 of the map cycle, and likewise up to map_votes_100.
---| '"map_votes_76"' # Votes for map number 1 of the map cycle, and likewise up to map_votes_100.
---| '"map_votes_77"' # Votes for map number 1 of the map cycle, and likewise up to map_votes_100.
---| '"map_votes_78"' # Votes for map number 1 of the map cycle, and likewise up to map_votes_100.
---| '"map_votes_79"' # Votes for map number 1 of the map cycle, and likewise up to map_votes_100.
---| '"map_votes_80"' # Votes for map number 1 of the map cycle, and likewise up to map_votes_100.
---| '"map_votes_81"' # Votes for map number 1 of the map cycle, and likewise up to map_votes_100.
---| '"map_votes_82"' # Votes for map number 1 of the map cycle, and likewise up to map_votes_100.
---| '"map_votes_83"' # Votes for map number 1 of the map cycle, and likewise up to map_votes_100.
---| '"map_votes_84"' # Votes for map number 1 of the map cycle, and likewise up to map_votes_100.
---| '"map_votes_85"' # Votes for map number 1 of the map cycle, and likewise up to map_votes_100.
---| '"map_votes_86"' # Votes for map number 1 of the map cycle, and likewise up to map_votes_100.
---| '"map_votes_87"' # Votes for map number 1 of the map cycle, and likewise up to map_votes_100.
---| '"map_votes_88"' # Votes for map number 1 of the map cycle, and likewise up to map_votes_100.
---| '"map_votes_89"' # Votes for map number 1 of the map cycle, and likewise up to map_votes_100.
---| '"map_votes_90"' # Votes for map number 1 of the map cycle, and likewise up to map_votes_100.
---| '"map_votes_91"' # Votes for map number 1 of the map cycle, and likewise up to map_votes_100.
---| '"map_votes_92"' # Votes for map number 1 of the map cycle, and likewise up to map_votes_100.
---| '"map_votes_93"' # Votes for map number 1 of the map cycle, and likewise up to map_votes_100.
---| '"map_votes_94"' # Votes for map number 1 of the map cycle, and likewise up to map_votes_100.
---| '"map_votes_95"' # Votes for map number 1 of the map cycle, and likewise up to map_votes_100.
---| '"map_votes_96"' # Votes for map number 1 of the map cycle, and likewise up to map_votes_100.
---| '"map_votes_97"' # Votes for map number 1 of the map cycle, and likewise up to map_votes_100.
---| '"map_votes_98"' # Votes for map number 1 of the map cycle, and likewise up to map_votes_100.
---| '"map_votes_99"' # Votes for map number 1 of the map cycle, and likewise up to map_votes_100.
---| '"map_votes_100"' # Votes for map number 1 of the map cycle, and likewise up to map_votes_100.

---@alias hl.EntityField
---| '"classname"' # The kind of entity, which decides how it behaves.
---| '"globalname"' # Name under which the entity's state carries over to other maps.
---| '"targetname"' # The name other entities use to target this one.
---| '"target"' # Name of the entity that this one triggers or goes to.
---| '"netname"' # The player's name.
---| '"message"' # Text of the entity, set by the map.
---| '"noise"' # Path or name of a sound the entity uses.
---| '"noise1"' # Second sound of the entity.
---| '"noise2"' # Third sound of the entity.
---| '"noise3"' # Fourth sound of the entity.
---| '"model"' # Model path of the entity.
---| '"viewmodel"' # First person model that the player sees in hand.
---| '"modelindex"' # Number of the model.
---| '"weaponmodel"' # Number of the model that others see in the player's hands.
---| '"origin"' # Position in map units.
---| '"oldorigin"' # Earlier position.
---| '"velocity"' # Speed and direction in units per second.
---| '"basevelocity"' # Extra speed from conveyors or pushes.
---| '"clbasevelocity"' # Extra speed value kept for the client.
---| '"movedir"' # Direction the entity moves.
---| '"angles"' # Facing direction as pitch, yaw and roll in degrees.
---| '"avelocity"' # Turning speed in degrees per second.
---| '"v_angle"' # Where the player looks, as pitch, yaw and roll in degrees.
---| '"punchangle"' # Temporary view kick from recoil or damage, in degrees.
---| '"view_ofs"' # Offset of the eyes from the position.
---| '"endpos"' # End position of a movement.
---| '"startpos"' # Start position of a movement.
---| '"impacttime"' # Server time in seconds of an impact.
---| '"starttime"' # Server time in seconds when something started.
---| '"fixangle"' # Whether the client view must be turned: 0 no, 1 set the angles, 2 add the turn.
---| '"idealpitch"' # Wanted pitch in degrees.
---| '"pitch_speed"' # How fast the pitch changes.
---| '"ideal_yaw"' # Wanted yaw in degrees.
---| '"yaw_speed"' # How fast the yaw changes.
---| '"absmin"' # Lower corner of the box in map coordinates.
---| '"absmax"' # Upper corner of the box in map coordinates.
---| '"mins"' # Lower corner of the box, relative to the position.
---| '"maxs"' # Upper corner of the box, relative to the position.
---| '"size"' # Width, depth and height of the box.
---| '"ltime"' # Local time of a moving map object, in seconds.
---| '"nextthink"' # Server time in seconds of the next think.
---| '"movetype"' # How it moves: 0 none, 3 walk, 4 step, 5 fly, 6 toss, 7 push, 8 noclip, 10 bounce, 12 follow.
---| '"solid"' # Collision kind: 0 none, 1 trigger, 2 box, 3 sliding box, 4 map geometry.
---| '"skin"' # Number of the model skin. Negative numbers on map volumes mean contents such as water.
---| '"body"' # Number of the model's body parts setting.
---| '"effects"' # Bit flags of visual effects, such as 8 dim light and 128 invisible.
---| '"gravity"' # Gravity factor, 1 is normal.
---| '"friction"' # Friction factor.
---| '"light_level"' # How bright the place of the entity is.
---| '"sequence"' # Number of the animation.
---| '"gaitsequence"' # Number of the leg animation of a player.
---| '"frame"' # Current position in the animation.
---| '"animtime"' # Server time when the animation frame was set.
---| '"framerate"' # Animation speed, 1 is normal.
---| '"controller0"' # Model bone controller 0, 0 to 255.
---| '"controller1"' # Model bone controller 1, 0 to 255.
---| '"controller2"' # Model bone controller 2, 0 to 255.
---| '"controller3"' # Model bone controller 3, 0 to 255.
---| '"blending0"' # Animation blend value 0, 0 to 255.
---| '"blending1"' # Animation blend value 1, 0 to 255.
---| '"scale"' # Size factor of a sprite.
---| '"rendermode"' # Draw mode: 0 normal, 1 color, 2 texture, 3 glow, 4 solid, 5 additive.
---| '"renderamt"' # Strength of the draw effect, such as transparency, 0 to 255.
---| '"rendercolor"' # Red, green and blue of the draw effect, 0 to 255.
---| '"renderfx"' # Number of a special draw effect, 0 for none.
---| '"health"' # Health points.
---| '"max_health"' # Highest health points.
---| '"frags"' # Score of the player.
---| '"weapons"' # Bit flags of the weapons the player holds.
---| '"takedamage"' # Whether it takes damage: 0 no, 1 yes, 2 yes and is aimed at.
---| '"deadflag"' # Life state: 0 alive, 1 dying, 2 dead.
---| '"button"' # Bit flags of held keys, such as 1 attack, 2 jump, 4 duck, 32 use.
---| '"oldbuttons"' # Keys held in the previous command, as bit flags.
---| '"impulse"' # Number of a one-time command from the client.
---| '"dmg_inflictor"' # Entity that did the last damage.
---| '"aiment"' # Entity that this one is attached to or aims at.
---| '"owner"' # Entity that owns this one.
---| '"groundentity"' # Entity this one stands on.
---| '"spawnflags"' # Option bits that the map sets.
---| '"flags"' # State bits, such as 64 god mode, 512 on ground, 4096 frozen, 16384 ducking.
---| '"colormap"' # Color setting of the model.
---| '"team"' # Team number of the entity.
---| '"playerclass"' # Class number of a player.
---| '"groupinfo"' # Bit mask of the groups the entity belongs to.
---| '"teleport_time"' # Server time until which movement stays held after a teleport or water jump.
---| '"armorvalue"' # Armor points.
---| '"armortype"' # Armor strength value.
---| '"waterlevel"' # How deep in water: 0 dry, 1 feet, 2 waist, 3 eyes.
---| '"watertype"' # Contents of the liquid the entity is in, such as -3 water, -4 slime, -5 lava.
---| '"dmg_take"' # Health damage taken that the client has not been told yet.
---| '"dmg_save"' # Armor damage taken that the client has not been told yet.
---| '"dmg"' # Damage amount of the entity.
---| '"dmgtime"' # Server time used for damage timing, in seconds.
---| '"speed"' # Speed setting of the entity.
---| '"air_finished"' # Server time when the air runs out under water.
---| '"pain_finished"' # Server time until which the next pain or drowning damage waits.
---| '"radsuit_finished"' # Server time when radiation suit protection ends.
---| '"maxspeed"' # Highest speed of the player, in units per second.
---| '"fov"' # Field of view in degrees, 0 for the default.
---| '"weaponanim"' # Number of the first person weapon animation.
---| '"pushmsec"' # Time in milliseconds left of a push by a moving object.
---| '"in_duck"' # Whether a duck is in progress, 1 or 0.
---| '"time_step_sound"' # Time left until the next footstep sound, in milliseconds.
---| '"swim_time"' # Time left until the next swim sound, in milliseconds.
---| '"duck_time"' # Time left of the duck movement, in milliseconds.
---| '"step_left"' # Which foot steps next, 1 or 0.
---| '"fall_velocity"' # Falling speed kept for fall damage.
---| '"gamestate"' # Game state number. For a player, 0 shield blocks hits, 1 shield off.
---| '"iuser1"' # Spare whole number used by the game, such as the spectator mode of a player.
---| '"iuser2"' # Spare whole number used by the game.
---| '"iuser3"' # Spare whole number used by the game. For players: 1 can shoot, 2 freeze time, 4 in bomb zone.
---| '"iuser4"' # Spare whole number used by the game.
---| '"fuser1"' # Spare number used by the game.
---| '"fuser2"' # Spare number used by the game.
---| '"fuser3"' # Spare number used by the game.
---| '"fuser4"' # Spare number used by the game.
---| '"vuser1"' # Spare vector used by the game.
---| '"vuser2"' # Spare vector used by the game.
---| '"vuser3"' # Spare vector used by the game.
---| '"vuser4"' # Spare vector used by the game.
