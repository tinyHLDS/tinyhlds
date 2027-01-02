<!-- Made by the test of crates/gs-script/src/reference.rs; do not edit. -->

# Named numbers

Use the name instead of the number: `hl.BUTTON.JUMP`. Several that may be on together are combined with `bit.bor(a, b)` and read with `bit.band(value, a) ~= 0`.

## hl.BUTTON

The keys a player holds, in the fields `button` and `oldbuttons`, and for `hl.move_bot`.

| Name | Number | Meaning |
| --- | --- | --- |
| `ATTACK` | 1 | Fire. |
| `JUMP` | 2 | Jump. |
| `DUCK` | 4 | Crouch. |
| `FORWARD` | 8 | Walk forward. |
| `BACK` | 16 | Walk back. |
| `USE` | 32 | Use. |
| `CANCEL` | 64 | Cancel. |
| `LEFT` | 128 | Turn left with a key. |
| `RIGHT` | 256 | Turn right with a key. |
| `MOVELEFT` | 512 | Step left. |
| `MOVERIGHT` | 1024 | Step right. |
| `ATTACK2` | 2048 | Second fire. |
| `RUN` | 4096 | Walk slowly. |
| `RELOAD` | 8192 | Reload. |
| `ALT1` | 16384 | An extra key. |
| `SCORE` | 32768 | The scoreboard is open. |

## hl.DMG

Kinds of damage, for `hl.damage` and the damage events.

| Name | Number | Meaning |
| --- | --- | --- |
| `GENERIC` | 0 | No kind. |
| `CRUSH` | 1 | Crushed by an object. |
| `BULLET` | 2 | Shot. |
| `SLASH` | 4 | Cut. |
| `BURN` | 8 | Burned. |
| `FREEZE` | 16 | Frozen. |
| `FALL` | 32 | Fell. |
| `BLAST` | 64 | Explosion. |
| `CLUB` | 128 | Hit by a blunt weapon. |
| `SHOCK` | 256 | Electric shock. |
| `SONIC` | 512 | Sound. |
| `ENERGYBEAM` | 1024 | Laser. |
| `NEVERGIB` | 4096 | The body never breaks up. |
| `ALWAYSGIB` | 8192 | The body always breaks up. |
| `DROWN` | 16384 | Drowning. |
| `PARALYZE` | 32768 | Paralyzed. |
| `NERVEGAS` | 65536 | Nerve gas. |
| `POISON` | 131072 | Poison. |
| `RADIATION` | 262144 | Radiation. |
| `DROWNRECOVER` | 524288 | Gets its breath back. |
| `ACID` | 1048576 | Acid. |
| `SLOWBURN` | 2097152 | Burns slowly. |
| `SLOWFREEZE` | 4194304 | Freezes slowly. |
| `MORTAR` | 8388608 | Mortar. |
| `EXPLOSION` | 16777216 | HE grenade. |

## hl.FLAG

The bits of the field `flags`.

| Name | Number | Meaning |
| --- | --- | --- |
| `FLY` | 1 | Flies. |
| `SWIM` | 2 | Swims. |
| `CONVEYOR` | 4 | Moves what stands on it. |
| `CLIENT` | 8 | A player. |
| `INWATER` | 16 | In water. |
| `MONSTER` | 32 | A monster. |
| `GODMODE` | 64 | Takes no damage. |
| `NOTARGET` | 128 | Monsters do not see it. |
| `ONGROUND` | 512 | Stands on something. |
| `PARTIALGROUND` | 1024 | Stands on an edge. |
| `WATERJUMP` | 2048 | Jumps out of water. |
| `FROZEN` | 4096 | A player who cannot move. |
| `FAKECLIENT` | 8192 | A bot. |
| `DUCKING` | 16384 | Crouches. |
| `FLOAT` | 32768 | Floats on water. |
| `ALWAYSTHINK` | 2097152 | Thinks every frame. |
| `BASEVELOCITY` | 4194304 | Is carried by something that moves. |
| `MONSTERCLIP` | 8388608 | Stops only at walls for monsters. |
| `ONTRAIN` | 16777216 | Controls a train. |
| `SPECTATOR` | 67108864 | A spectator. |
| `CUSTOMENTITY` | 536870912 | A beam. |
| `KILLME` | 1073741824 | Is removed at the end of the frame. |
| `DORMANT` | 2147483648 | Out of the game for now. |

## hl.MOVE

How an entity moves, in the field `movetype`.

| Name | Number | Meaning |
| --- | --- | --- |
| `NONE` | 0 | Stays where it is. |
| `WALK` | 3 | A player. |
| `STEP` | 4 | Walks in steps, as a monster. |
| `FLY` | 5 | Flies, stops at walls. |
| `TOSS` | 6 | Falls and stops on the ground. |
| `PUSH` | 7 | Pushes what is in its way, as a door. |
| `NOCLIP` | 8 | Goes through everything. |
| `FLYMISSILE` | 9 | Flies, hit at a larger box. |
| `BOUNCE` | 10 | Falls and bounces. |
| `BOUNCEMISSILE` | 11 | Flies straight and bounces. |
| `FOLLOW` | 12 | Goes along with `aiment`. |
| `PUSHSTEP` | 13 | A box that players push. |

## hl.SOLID

What an entity stops, in the field `solid`.

| Name | Number | Meaning |
| --- | --- | --- |
| `NOT` | 0 | Nothing. |
| `TRIGGER` | 1 | Nothing, but it is told of touches. |
| `BBOX` | 2 | Everything, with its box. |
| `SLIDEBOX` | 3 | As `BBOX`, but not what stands on it. |
| `BSP` | 4 | Everything, with its exact form. For parts of the map. |

## hl.RENDER

How an entity is drawn, in the field `rendermode`. `renderamt` is the strength, 0 to 255.

| Name | Number | Meaning |
| --- | --- | --- |
| `NORMAL` | 0 | As it is. |
| `COLOR` | 1 | In one color. |
| `TEXTURE` | 2 | See-through. |
| `GLOW` | 3 | A glow of one size at every distance. For sprites. |
| `ALPHA` | 4 | With holes, for textures that have them. |
| `ADD` | 5 | Shines. Best for sprites and beams. |

## hl.RENDERFX

An extra effect, in the field `renderfx`.

| Name | Number | Meaning |
| --- | --- | --- |
| `NONE` | 0 | None. |
| `PULSE_SLOW` | 1 | Pulses slowly. |
| `PULSE_FAST` | 2 | Pulses fast. |
| `PULSE_SLOW_WIDE` | 3 | Pulses slowly and strongly. |
| `PULSE_FAST_WIDE` | 4 | Pulses fast and strongly. |
| `FADE_SLOW` | 5 | Fades away slowly. |
| `FADE_FAST` | 6 | Fades away fast. |
| `SOLID_SLOW` | 7 | Appears slowly. |
| `SOLID_FAST` | 8 | Appears fast. |
| `STROBE_SLOW` | 9 | Blinks slowly. |
| `STROBE_FAST` | 10 | Blinks fast. |
| `STROBE_FASTER` | 11 | Blinks faster. |
| `FLICKER_SLOW` | 12 | Flickers slowly. |
| `FLICKER_FAST` | 13 | Flickers fast. |
| `NO_DISSIPATION` | 14 | Does not get weaker with the distance. |
| `DISTORT` | 15 | Shakes. |
| `HOLOGRAM` | 16 | Shakes, and is weaker far away. |
| `EXPLODE` | 18 | Grows. |
| `GLOWSHELL` | 19 | A shell of `rendercolor` around the model. `renderamt` is its size. |

## hl.EFFECT

The bits of the field `effects`.

| Name | Number | Meaning |
| --- | --- | --- |
| `BRIGHTFIELD` | 1 | A cloud of particles. |
| `MUZZLEFLASH` | 2 | The flash of a shot. |
| `BRIGHTLIGHT` | 4 | A bright light above it. |
| `DIMLIGHT` | 8 | The flashlight of a player. |
| `INVLIGHT` | 16 | Takes its light from the ceiling. |
| `NOINTERP` | 32 | Jumps to its next place without a slide. |
| `LIGHT` | 64 | A light around it. |
| `NODRAW` | 128 | Not drawn. |
| `ALWAYS_SENT` | 2048 | Sent to players who are not near it too. |
| `OWNER_ONLY` | 4096 | Only its owner sees it. |
| `NOT_OWNER` | 8192 | Its owner does not see it. |

## hl.CHANNEL

Sound channels, for `hl.sound`. A new sound ends the one on the same channel of the same entity.

| Name | Number | Meaning |
| --- | --- | --- |
| `AUTO` | 0 | Any free channel. |
| `WEAPON` | 1 | Weapons. |
| `VOICE` | 2 | Voices. |
| `ITEM` | 3 | Items. |
| `BODY` | 4 | Steps and the body. |
| `STREAM` | 5 | Long sounds. |
| `STATIC` | 6 | Never replaced by another sound. |

## hl.HIT

Hit groups, in the damage events and in a trace.

| Name | Number | Meaning |
| --- | --- | --- |
| `GENERIC` | 0 | No part. |
| `HEAD` | 1 | Head. |
| `CHEST` | 2 | Chest. |
| `STOMACH` | 3 | Stomach. |
| `LEFTARM` | 4 | Left arm. |
| `RIGHTARM` | 5 | Right arm. |
| `LEFTLEG` | 6 | Left leg. |
| `RIGHTLEG` | 7 | Right leg. |
| `SHIELD` | 8 | The shield. |

## hl.CONTENTS

What is at a place, from `hl.point_contents`.

| Name | Number | Meaning |
| --- | --- | --- |
| `EMPTY` | -1 | Air. |
| `SOLID` | -2 | Wall. |
| `WATER` | -3 | Water. |
| `SLIME` | -4 | Slime. |
| `LAVA` | -5 | Lava. |
| `SKY` | -6 | Sky. |

## hl.DEAD

Whether an entity lives, in the field `deadflag`.

| Name | Number | Meaning |
| --- | --- | --- |
| `NO` | 0 | Alive. |
| `DYING` | 1 | Falls. |
| `DEAD` | 2 | Dead. |
| `RESPAWNABLE` | 3 | Dead, and may spawn again. |

## hl.WEAPON

Weapon numbers, in the field `weapon_id`.

| Name | Number | Meaning |
| --- | --- | --- |
| `P228` | 1 | `weapon_p228`. |
| `SCOUT` | 3 | `weapon_scout`. |
| `HEGRENADE` | 4 | `weapon_hegrenade`. |
| `XM1014` | 5 | `weapon_xm1014`. |
| `C4` | 6 | `weapon_c4`. |
| `MAC10` | 7 | `weapon_mac10`. |
| `AUG` | 8 | `weapon_aug`. |
| `SMOKEGRENADE` | 9 | `weapon_smokegrenade`. |
| `ELITE` | 10 | `weapon_elite`. |
| `FIVESEVEN` | 11 | `weapon_fiveseven`. |
| `UMP45` | 12 | `weapon_ump45`. |
| `SG550` | 13 | `weapon_sg550`. |
| `GALIL` | 14 | `weapon_galil`. |
| `FAMAS` | 15 | `weapon_famas`. |
| `USP` | 16 | `weapon_usp`. |
| `GLOCK18` | 17 | `weapon_glock18`. |
| `AWP` | 18 | `weapon_awp`. |
| `MP5N` | 19 | `weapon_mp5navy`. |
| `M249` | 20 | `weapon_m249`. |
| `M3` | 21 | `weapon_m3`. |
| `M4A1` | 22 | `weapon_m4a1`. |
| `TMP` | 23 | `weapon_tmp`. |
| `G3SG1` | 24 | `weapon_g3sg1`. |
| `FLASHBANG` | 25 | `weapon_flashbang`. |
| `DEAGLE` | 26 | `weapon_deagle`. |
| `SG552` | 27 | `weapon_sg552`. |
| `AK47` | 28 | `weapon_ak47`. |
| `KNIFE` | 29 | `weapon_knife`. |
| `P90` | 30 | `weapon_p90`. |
