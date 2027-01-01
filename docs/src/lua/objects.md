<!-- Made by the test of crates/gs-script/src/reference.rs; do not edit. -->

# Objects

Everything in the world that is not the map itself: players, weapons, doors, your own objects. Example: [A health kit](../mods/recipes.md#a-health-kit-that-the-dead-leave-behind). Guide: [World and objects](../mods/world.md).

## create

```lua
hl.create(class: string, spec: table?) -> integer
```

Creates an object: keys, fields, model, size={mins, maxs}, origin, angles, velocity, and the callbacks of on_object.

## create_entity

```lua
hl.create_entity(classname: string) -> integer
```

Creates an entity of a class. It spawns later, when the queued actions run.

| Argument | Type | Meaning |
| --- | --- | --- |
| `classname` | string | Class name of the entity, such as weapon_ak47. |

**Returns** the entity number of the new entity.

## spawn_entity

```lua
hl.spawn_entity(ent: integer)
```

Spawns an entity.

| Argument | Type | Meaning |
| --- | --- | --- |
| `ent` | integer | Entity number of the entity. Players use their slot number. |

## remove_entity

```lua
hl.remove_entity(ent: integer)
```

Removes an entity.

| Argument | Type | Meaning |
| --- | --- | --- |
| `ent` | integer | Entity number of the entity. Players use their slot number. |

## find

```lua
hl.find(query: table) -> integer[]
```

The entities that fit all of class, targetname, target, model, owner, near with radius, box = {mins, maxs} and after, lowest number first.

## find_entity

```lua
hl.find_entity(start: integer, field: string, value: string) -> integer
```

Finds the next entity whose classname, targetname or target matches a value.

| Argument | Type | Meaning |
| --- | --- | --- |
| `start` | integer | Entity number to search after, 0 to start at the beginning. |
| `field` | string | Which field to search: classname, targetname or target. |
| `value` | string | The text the field must have. |

**Returns** the next matching entity number, or 0 for none.

## each

```lua
hl.each(query: table) -> fun(): integer?
```

The entities of [`hl.find`](objects.md#find) one by one; those removed on the way are left out.

## entity_count

```lua
hl.entity_count() -> integer, integer
```

The entities in use and the most there can be.

## find_by_owner

```lua
hl.find_by_owner(classname: string, owner: integer) -> integer?
```

The first entity of a class that a player owns.

## classname

```lua
hl.classname(ent: integer) -> string
```

The class of an entity, such as player.

## valid

```lua
hl.valid(ent: integer|lightuserdata) -> boolean
```

Whether the object is there. False for the handle of a removed one.

## ent

```lua
hl.ent(ent: integer|lightuserdata) -> integer
```

The entity number. An error for the handle of a removed object.

## ref

```lua
hl.ref(ent: integer) -> lightuserdata
```

A handle of the object now in this slot. Every call takes it in place of the number, and fails once the object is gone.

## set_origin

```lua
hl.set_origin(ent: integer, origin_x: number, origin_y: number, origin_z: number)
```

Moves an entity to a position.

| Argument | Type | Meaning |
| --- | --- | --- |
| `ent` | integer | Entity number of the entity. Players use their slot number. |
| `origin_x`, `origin_y`, `origin_z` | number | Position in map units. |

## set_velocity

```lua
hl.set_velocity(ent: integer, velocity_x: number, velocity_y: number, velocity_z: number)
```

Sets the speed and direction of an entity.

| Argument | Type | Meaning |
| --- | --- | --- |
| `ent` | integer | Entity number of the entity. Players use their slot number. |
| `velocity_x`, `velocity_y`, `velocity_z` | number | Speed and direction in units per second. |

## set_angles

```lua
hl.set_angles(ent: integer, angles_x: number, angles_y: number, angles_z: number)
```

Sets the direction an entity faces.

| Argument | Type | Meaning |
| --- | --- | --- |
| `ent` | integer | Entity number of the entity. Players use their slot number. |
| `angles_x`, `angles_y`, `angles_z` | number | Facing direction as pitch, yaw and roll in degrees. |

## set_model

```lua
hl.set_model(ent: integer, model: string)
```

Sets the model of an entity.

| Argument | Type | Meaning |
| --- | --- | --- |
| `ent` | integer | Entity number of the entity. Players use their slot number. |
| `model` | string | Path or name of the model. |

## set_size

```lua
hl.set_size(ent: integer, mins_x: number, mins_y: number, mins_z: number, maxs_x: number, maxs_y: number, maxs_z: number)
```

Sets the collision box of an entity.

| Argument | Type | Meaning |
| --- | --- | --- |
| `ent` | integer | Entity number of the entity. Players use their slot number. |
| `mins_x`, `mins_y`, `mins_z` | number | Lower corner of the box, relative to the entity. |
| `maxs_x`, `maxs_y`, `maxs_z` | number | Upper corner of the box, relative to the entity. |

## set_class

```lua
hl.set_class(ent: integer, class: string)
```

Renames the class of an entity, not for players or the world. It behaves as before.

| Argument | Type | Meaning |
| --- | --- | --- |
| `ent` | integer | Entity number of the entity. Players use their slot number. |
| `class` | string | Class name of the entity. |

## set_key

```lua
hl.set_key(ent: integer, key: string, value: string)
```

Gives an entity a map setting. Set before it spawns, it counts at spawn.

| Argument | Type | Meaning |
| --- | --- | --- |
| `ent` | integer | Entity number of the entity. Players use their slot number. |
| `key` | string | Name of the setting. |
| `value` | string | The new value, as a text. |

## set_object_box

```lua
hl.set_object_box(ent: integer, x1: number, y1: number, z1: number, x2: number, y2: number, z2: number)
```

The box around the origin that collision links use (absmin and absmax). The game may set it again for its own objects.

## set_collide

```lua
hl.set_collide(a: integer, b: integer, collide: boolean)
```

false lets two objects pass through each other, true makes them collide again. Forgotten when one is removed.

## call_think

```lua
hl.call_think(ent: integer)
```

Makes an entity think now.

| Argument | Type | Meaning |
| --- | --- | --- |
| `ent` | integer | Entity number of the entity. Players use their slot number. |

## call_touch

```lua
hl.call_touch(ent: integer, other: integer)
```

Makes an entity touch another now.

| Argument | Type | Meaning |
| --- | --- | --- |
| `ent` | integer | Entity number of the entity. Players use their slot number. |
| `other` | integer | Entity number of the other entity. |

## call_use

```lua
hl.call_use(ent: integer, activator: integer)
```

Makes an entity be used now.

| Argument | Type | Meaning |
| --- | --- | --- |
| `ent` | integer | Entity number of the entity. Players use their slot number. |
| `activator` | integer | Entity number of the one that started the use. |

## restart_other

```lua
hl.restart_other(classname: string)
```

Resets all entities of a class, as at a new round.

| Argument | Type | Meaning |
| --- | --- | --- |
| `classname` | string | Class name of the entity, such as weapon_ak47. |

## reset_entities

```lua
hl.reset_entities()
```

Resets the map entities, as at a new round.

## remove_other

```lua
hl.remove_other(classname: string)
```

Removes all entities of a class.

| Argument | Type | Meaning |
| --- | --- | --- |
| `classname` | string | Class name of the entity, such as weapon_ak47. |
