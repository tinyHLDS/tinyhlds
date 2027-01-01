<!-- Made by the test of crates/gs-script/src/reference.rs; do not edit. -->

# Files players need

Models, sounds and other files must be named while the map loads, in [`on_precache`](events.md#on_precache). Put them in [`cstrike_custom`](../server/addons.md#custom-models-sounds-and-maps) or in the game folder. Example: [A health kit](../mods/recipes.md#a-health-kit-that-the-dead-leave-behind).

## precache_model

```lua
hl.precache_model(path: string) -> integer
```

Precache a model. Only inside on_precache.

## precache_sound

```lua
hl.precache_sound(path: string) -> integer
```

Precache a sound under sound/. Only inside on_precache.

## precache_generic

```lua
hl.precache_generic(path: string) -> integer
```

Precache a file a client downloads. Only inside on_precache.

## precache_event

```lua
hl.precache_event(path: string) -> integer
```

Precache an event. Only inside on_precache.

## sound_index

```lua
hl.sound_index(sample: string) -> integer
```

Gets the number of a loaded sound.

| Argument | Type | Meaning |
| --- | --- | --- |
| `sample` | string | Path of the sound file. |

**Returns** the number of the loaded sound.

## decal_index

```lua
hl.decal_index(name: string) -> integer?
```

The number of a decal, or nil.

## consistency_file

```lua
hl.consistency_file(filename: string) -> integer
```

Asks whether a file is on the list of checked files.

| Argument | Type | Meaning |
| --- | --- | --- |
| `filename` | string | Path of the file. |

**Returns** 1 if the file is listed for checking, else 0.

## add_resource

```lua
hl.add_resource(kind: integer, name: string, size: integer, flags: integer, index: integer)
```

Adds a file to the resource list of the map.

| Argument | Type | Meaning |
| --- | --- | --- |
| `kind` | integer | Number of the resource type. |
| `name` | string | Path of the file. |
| `size` | integer | Size in bytes. |
| `flags` | integer | 1 when a player cannot play without the file, 0 otherwise. |
| `index` | integer | Number of the file in its list. |
