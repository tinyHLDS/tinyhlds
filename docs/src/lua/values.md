<!-- Made by the test of crates/gs-script/src/reference.rs; do not edit. -->

# Values by name

Read and write what the game keeps about objects, players, weapons and rules. The names are in the four value lists. Guide: [Data by name](../mods/actions.md#data-by-name).

## get

```lua
hl.get(ent: integer, field: string|integer) -> any
```

Read a value of an entity, a player or a weapon. The game's own values, such as money, give an error for a player who is still joining: see state of [`hl.player_info`](players.md#player_info).

## set

```lua
hl.set(ent: integer, field: string|integer, ...: any)
```

Write a value. A vector takes three numbers.

## field

```lua
hl.field(name: string) -> integer
```

The number of a data name, to keep for hot code.

## rules_get

```lua
hl.rules_get(name: string) -> any
```

Read a value of the game rules.

## rules_set

```lua
hl.rules_set(name: string, value: any)
```

Write a value of the game rules.

## thing

```lua
hl.thing(ent: integer) -> table?
```

The values of a hostage (follow, id, next_use, last_use), an armoury item (item, count), a weapon box (weapon) or the planted bomb (explode_time, defuser). set_thing writes them.

## set_thing

```lua
hl.set_thing(ent: integer, field: string, value: number)
```

Sets a value of a hostage (follow, next_use), armoury item (item, count) or planted bomb (explode_time, defuser).

| Argument | Type | Meaning |
| --- | --- | --- |
| `ent` | integer | Entity number of the entity. Players use their slot number. |
| `field` | string | follow, next_use, item, count, explode_time or defuser. |
| `value` | number | The value. |

## set_data

```lua
hl.set_data(ent: integer, identity: integer, field: integer, bits: integer)
```

Writes a player, weapon or rules value by number. It is dropped if the entity is no longer the same.

| Argument | Type | Meaning |
| --- | --- | --- |
| `ent` | integer | Entity number of the entity. Players use their slot number. |
| `identity` | integer | Internal marker of which entity was meant when the write was queued. |
| `field` | integer | Number of the game data field. |
| `bits` | integer | The new value, as the integer or as the raw bits of a number. |

## global

```lua
hl.global(name: string) -> any
```

A variable of the engine: time, frametime, maxclients, maxentities, mapname, v_forward, deathmatch, coop or teamplay. Read only.

## model_data

```lua
hl.model_data() -> string
```

The model file, inside a model-load handler.
