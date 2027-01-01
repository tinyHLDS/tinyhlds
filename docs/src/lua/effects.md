<!-- Made by the test of crates/gs-script/src/reference.rs; do not edit. -->

# Sounds and effects

Example: [Kills in a row](../mods/recipes.md#kills-in-a-row). Guide: [What a player sees and hears](../mods/world.md#what-a-player-sees-and-hears).

## sound

```lua
hl.sound(source: integer|number[], file: string, options: table?)
```

Plays a sound from an entity or at a place. Options: volume (0 to 1), pitch (100 is normal), attenuation (0.8 far, 2 close, 0 everywhere), channel (`hl.CHANNEL`), to (one player), and stop = true to end the sound.

## play_sound

```lua
hl.play_sound(ent: integer, sample: string)
```

Plays a sound from an entity.

| Argument | Type | Meaning |
| --- | --- | --- |
| `ent` | integer | Entity number of the entity. Players use their slot number. |
| `sample` | string | Path of the sound file. |

## start_sound

```lua
hl.start_sound(one: boolean, ent: integer, channel: integer, sample: string, volume: integer, attenuation: number, flags: integer, pitch: integer)
```

Plays a sound from an entity, with volume, pitch and flags.

| Argument | Type | Meaning |
| --- | --- | --- |
| `one` | boolean | Whether the sound goes only to the player of the entity. |
| `ent` | integer | Entity number of the entity. Players use their slot number. |
| `channel` | integer | Sound channel, from hl.CHANNEL. A new sound ends the old one on the same channel. |
| `sample` | string | Path of the sound file. |
| `volume` | integer | Loudness, 0 to 255. |
| `attenuation` | number | How fast the sound fades with distance. Larger values fade sooner. |
| `flags` | integer | 0 to play, 32 to stop, 64 to change the volume, 128 to change the pitch. Add them for more than one. |
| `pitch` | integer | Sound pitch, 100 is normal. |

## emit_sound2

```lua
hl.emit_sound2(ent: integer, receiver: integer, channel: integer, sample: string, volume: number, attenuation: number, flags: integer, pitch: integer, emit_flags: integer, origin_x: number, origin_y: number, origin_z: number) -> integer
```

Plays a sound from an entity to one player or to all who can hear it.

| Argument | Type | Meaning |
| --- | --- | --- |
| `ent` | integer | Entity number of the entity. Players use their slot number. |
| `receiver` | integer | Player number, or 0 for all who can hear it. |
| `channel` | integer | Sound channel, from hl.CHANNEL. A new sound ends the old one on the same channel. |
| `sample` | string | Path of the sound file. |
| `volume` | number | Loudness, 0 to 1. |
| `attenuation` | number | How fast the sound fades with distance. Larger values fade sooner. |
| `flags` | integer | 0 to play, 32 to stop, 64 to change the volume, 128 to change the pitch. Add them for more than one. |
| `pitch` | integer | Sound pitch, 100 is normal. |
| `emit_flags` | integer | 1 sends it also to players who cannot hear it, 2 only to the player of the entity, 4 plays it at the place of the entity without following it. |
| `origin_x`, `origin_y`, `origin_z` | number | Position in map units. |

**Returns** 1 if the sound was sent, else 0.

## ambient_sound

```lua
hl.ambient_sound(ent: integer, x: number, y: number, z: number, sample: string, volume: number?, attenuation: number?, flags: integer?, pitch: integer?)
```

A sound that stays at a place.

## set_silent_steps

```lua
hl.set_silent_steps(player: integer, silent: boolean)
```

The player's steps make no sound.

## silent_steps

```lua
hl.silent_steps(player: integer) -> boolean
```

Whether the player's steps are silent.

## set_speak

```lua
hl.set_speak(player: integer, ...: string)
```

A player's voice: any of the words 'muted', 'all' (everybody hears them) and 'listen_all' (they hear everybody). No word gives it back to the game.

## speak

```lua
hl.speak(player: integer) -> string ...
```

The words that set_speak set.

## set_listen

```lua
hl.set_listen(receiver: integer, sender: integer, hears: boolean?)
```

Whether receiver hears sender's voice, whatever the game says. nil gives it back to the game.

## listens

```lua
hl.listens(receiver: integer, sender: integer) -> boolean?
```

What set_listen set.

## decal

```lua
hl.decal(x: number, y: number, z: number, name: string|integer, player: integer?)
```

Puts a decal on the world at a place, for one player or everybody.

## particle

```lua
hl.particle(x: number, y: number, z: number, dx: number, dy: number, dz: number, color: integer, count: integer, player: integer?)
```

Particles at a place, for one player or everybody.

## make_static

```lua
hl.make_static(ent: integer)
```

Makes the object a fixed part of the map for players who join later, and removes it.

## light_style

```lua
hl.light_style(style: integer, pattern: string)
```

The light pattern of style 0 to 63 for everybody, letters a (dark) to z (bright).

## set_lights

```lua
hl.set_lights(pattern: string?, player: integer?)
```

The light of the map, letters a (dark) to z (bright), for one player or everybody. nil gives the map's own light.

## fade_volume

```lua
hl.fade_volume(player: integer, percent: integer, out_time: integer, hold: integer, in_time: integer)
```

Lowers the volume of a player's game by percent for a while; times are seconds.
