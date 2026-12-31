<!-- Made by the test of crates/gs-script/src/reference.rs; do not edit. -->

# Values of every object

Read with `hl.get(ent, name)`, write with `hl.set(ent, name, value)`. All objects have these, players and weapons too.

A vector is three numbers. An entity is the number of an object, or `nil` for none. Values marked "read only" cannot be written. Guide: [Data by name](../mods/actions.md#data-by-name).

| Name | Type | Meaning |
| --- | --- | --- |
| `classname` | text, read only | The kind of entity, which decides how it behaves. |
| `globalname` | text, read only | Name under which the entity's state carries over to other maps. |
| `targetname` | text | The name other entities use to target this one. |
| `target` | text | Name of the entity that this one triggers or goes to. |
| `netname` | text, read only | The player's name. |
| `message` | text | Text of the entity, set by the map. |
| `noise` | text | Path or name of a sound the entity uses. |
| `noise1` | text | Second sound of the entity. |
| `noise2` | text | Third sound of the entity. |
| `noise3` | text | Fourth sound of the entity. |
| `model` | text | Model path of the entity. |
| `viewmodel` | text | First person model that the player sees in hand. |
| `modelindex` | integer, read only | Number of the model. |
| `weaponmodel` | integer, read only | Number of the model that others see in the player's hands. |
| `origin` | vector | Position in map units. |
| `oldorigin` | vector | Earlier position. |
| `velocity` | vector | Speed and direction in units per second. |
| `basevelocity` | vector | Extra speed from conveyors or pushes. |
| `clbasevelocity` | vector | Extra speed value kept for the client. |
| `movedir` | vector | Direction the entity moves. |
| `angles` | vector | Facing direction as pitch, yaw and roll in degrees. |
| `avelocity` | vector | Turning speed in degrees per second. |
| `v_angle` | vector | Where the player looks, as pitch, yaw and roll in degrees. |
| `punchangle` | vector | Temporary view kick from recoil or damage, in degrees. |
| `view_ofs` | vector | Offset of the eyes from the position. |
| `endpos` | vector | End position of a movement. |
| `startpos` | vector | Start position of a movement. |
| `impacttime` | number | Server time in seconds of an impact. |
| `starttime` | number | Server time in seconds when something started. |
| `fixangle` | integer | Whether the client view must be turned: 0 no, 1 set the angles, 2 add the turn. |
| `idealpitch` | number | Wanted pitch in degrees. |
| `pitch_speed` | number | How fast the pitch changes. |
| `ideal_yaw` | number | Wanted yaw in degrees. |
| `yaw_speed` | number | How fast the yaw changes. |
| `absmin` | vector, read only | Lower corner of the box in map coordinates. |
| `absmax` | vector, read only | Upper corner of the box in map coordinates. |
| `mins` | vector | Lower corner of the box, relative to the position. |
| `maxs` | vector | Upper corner of the box, relative to the position. |
| `size` | vector, read only | Width, depth and height of the box. |
| `ltime` | number | Local time of a moving map object, in seconds. |
| `nextthink` | number | Server time in seconds of the next think. |
| `movetype` | integer | How it moves: 0 none, 3 walk, 4 step, 5 fly, 6 toss, 7 push, 8 noclip, 10 bounce, 12 follow. |
| `solid` | integer | Collision kind: 0 none, 1 trigger, 2 box, 3 sliding box, 4 map geometry. |
| `skin` | integer | Number of the model skin. Negative numbers on map volumes mean contents such as water. |
| `body` | integer | Number of the model's body parts setting. |
| `effects` | integer | Bit flags of visual effects, such as 8 dim light and 128 invisible. |
| `gravity` | number | Gravity factor, 1 is normal. |
| `friction` | number | Friction factor. |
| `light_level` | number | How bright the place of the entity is. |
| `sequence` | integer | Number of the animation. |
| `gaitsequence` | integer | Number of the leg animation of a player. |
| `frame` | number | Current position in the animation. |
| `animtime` | number | Server time when the animation frame was set. |
| `framerate` | number | Animation speed, 1 is normal. |
| `controller0` | integer | Model bone controller 0, 0 to 255. |
| `controller1` | integer | Model bone controller 1, 0 to 255. |
| `controller2` | integer | Model bone controller 2, 0 to 255. |
| `controller3` | integer | Model bone controller 3, 0 to 255. |
| `blending0` | integer | Animation blend value 0, 0 to 255. |
| `blending1` | integer | Animation blend value 1, 0 to 255. |
| `scale` | number | Size factor of a sprite. |
| `rendermode` | integer | Draw mode: 0 normal, 1 color, 2 texture, 3 glow, 4 solid, 5 additive. |
| `renderamt` | number | Strength of the draw effect, such as transparency, 0 to 255. |
| `rendercolor` | vector | Red, green and blue of the draw effect, 0 to 255. |
| `renderfx` | integer | Number of a special draw effect, 0 for none. |
| `health` | number | Health points. |
| `max_health` | number | Highest health points. |
| `frags` | number | Score of the player. |
| `weapons` | integer, read only | Bit flags of the weapons the player holds. |
| `takedamage` | integer | Whether it takes damage: 0 no, 1 yes, 2 yes and is aimed at. |
| `deadflag` | integer, read only | Life state: 0 alive, 1 dying, 2 dead. |
| `button` | integer | Bit flags of held keys, such as 1 attack, 2 jump, 4 duck, 32 use. |
| `oldbuttons` | integer | Keys held in the previous command, as bit flags. |
| `impulse` | integer | Number of a one-time command from the client. |
| `dmg_inflictor` | entity | Entity that did the last damage. |
| `aiment` | entity | Entity that this one is attached to or aims at. |
| `owner` | entity | Entity that owns this one. |
| `groundentity` | entity | Entity this one stands on. |
| `spawnflags` | integer | Option bits that the map sets. |
| `flags` | integer | State bits, such as 64 god mode, 512 on ground, 4096 frozen, 16384 ducking. |
| `colormap` | integer | Color setting of the model. |
| `team` | integer | Team number of the entity. |
| `playerclass` | integer | Class number of a player. |
| `groupinfo` | integer | Bit mask of the groups the entity belongs to. |
| `teleport_time` | number | Server time until which movement stays held after a teleport or water jump. |
| `armorvalue` | number | Armor points. |
| `armortype` | number | Armor strength value. |
| `waterlevel` | integer, read only | How deep in water: 0 dry, 1 feet, 2 waist, 3 eyes. |
| `watertype` | integer, read only | Contents of the liquid the entity is in, such as -3 water, -4 slime, -5 lava. |
| `dmg_take` | number | Health damage taken that the client has not been told yet. |
| `dmg_save` | number | Armor damage taken that the client has not been told yet. |
| `dmg` | number | Damage amount of the entity. |
| `dmgtime` | number | Server time used for damage timing, in seconds. |
| `speed` | number | Speed setting of the entity. |
| `air_finished` | number | Server time when the air runs out under water. |
| `pain_finished` | number | Server time until which the next pain or drowning damage waits. |
| `radsuit_finished` | number | Server time when radiation suit protection ends. |
| `maxspeed` | number | Highest speed of the player, in units per second. |
| `fov` | number | Field of view in degrees, 0 for the default. |
| `weaponanim` | integer | Number of the first person weapon animation. |
| `pushmsec` | integer | Time in milliseconds left of a push by a moving object. |
| `in_duck` | integer | Whether a duck is in progress, 1 or 0. |
| `time_step_sound` | integer | Time left until the next footstep sound, in milliseconds. |
| `swim_time` | integer | Time left until the next swim sound, in milliseconds. |
| `duck_time` | integer | Time left of the duck movement, in milliseconds. |
| `step_left` | integer | Which foot steps next, 1 or 0. |
| `fall_velocity` | number | Falling speed kept for fall damage. |
| `gamestate` | integer | Game state number. For a player, 0 shield blocks hits, 1 shield off. |
| `iuser1` | integer | Spare whole number used by the game, such as the spectator mode of a player. |
| `iuser2` | integer | Spare whole number used by the game. |
| `iuser3` | integer | Spare whole number used by the game. For players: 1 can shoot, 2 freeze time, 4 in bomb zone. |
| `iuser4` | integer | Spare whole number used by the game. |
| `fuser1` | number | Spare number used by the game. |
| `fuser2` | number | Spare number used by the game. |
| `fuser3` | number | Spare number used by the game. |
| `fuser4` | number | Spare number used by the game. |
| `vuser1` | vector | Spare vector used by the game. |
| `vuser2` | vector | Spare vector used by the game. |
| `vuser3` | vector | Spare vector used by the game. |
| `vuser4` | vector | Spare vector used by the game. |
