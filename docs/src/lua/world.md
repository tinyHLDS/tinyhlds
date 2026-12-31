<!-- Made by the test of crates/gs-script/src/reference.rs; do not edit. -->

# Traces, places and directions

What is where, what is in the way, and how to get there. Guide: [Traces and places](../mods/world.md#traces-and-places).

## trace

```lua
hl.trace(from: number[], to: number[], options: table?) -> table
```

A line or box trace, as the game makes it. Options: hull ('point', 'human', 'large', 'head'), ignore, monsters, glass, model, box.

## last_trace

```lua
hl.last_trace() -> table
```

The result of the last trace, the game's or yours.

## on_trace

```lua
hl.on_trace(filter: table?, handler: fun(t: table))
```

A trace was made, by the game or a script. t has kind, from, to, flags, hull, ignore and ent to read, and hit, fraction, pos, normal, dist, hitgroup, start_solid, all_solid, open and water to read and write. filter = {kind='line'|'hull'|'model'|'monster_hull', ent=, class=}: ent is the traced object or the one the trace ignores. A trace the handler makes itself does not come back to it. Only while the script loads.

## trace_toss

```lua
hl.trace_toss(ent: integer, ignore: integer?) -> table
```

Where the object would first hit if thrown with its velocity and gravity, up to 10 seconds. The result of [`hl.trace`](world.md#trace), and velocity at that moment.

## trace_texture

```lua
hl.trace_texture(ent: integer, from: number[], to: number[]) -> string?
```

The name of the texture of ent (0 is the world) that the line hits.

## trace_forward

```lua
hl.trace_forward(start: number[], angles: number[], give: number?, ignore: integer?) -> table
```

Rays from 36 units below start to 36 above: x, y and distance of the nearest hit, and the low and high offsets that are as near, within give (20).

## point_contents

```lua
hl.point_contents(point: number[]) -> integer
```

What is at a point: -1 empty, -2 solid, -3 water, -4 slime, -5 lava, -6 sky.

## visible

```lua
hl.visible(ent: integer, target: integer|number[]) -> boolean
```

Whether the eyes of ent see the target.

## in_view_cone

```lua
hl.in_view_cone(ent: integer, target: integer|number[], flat: boolean?) -> boolean
```

Whether the target is within the field of view. flat looks only at the direction on the ground.

## entities_in_pvs

```lua
hl.entities_in_pvs(ent: integer) -> integer[]
```

The entities that could be seen from the object.

## client_in_pvs

```lua
hl.client_in_pvs(ent: integer) -> integer?
```

A player who could see the object; the server looks at one player at a time.

## in_world

```lua
hl.in_world(ent: integer) -> boolean
```

Whether origin and speed are within the map's limits.

## intersects

```lua
hl.intersects(a: integer, b: integer) -> boolean
```

Whether the boxes of two entities touch.

## center

```lua
hl.center(ent: integer) -> number[]
```

The middle of an entity's box, also for brush entities.

## origin

```lua
hl.origin(ent: integer) -> number, number, number
```

Where an entity is.

## distance

```lua
hl.distance(a: integer|number[], b: integer|number[]) -> number
```

The distance between two points or entities.

## length

```lua
hl.length(vector: number[]) -> number
```

The length of a vector.

## angle_vectors

```lua
hl.angle_vectors(angles: number[]) -> number[], number[], number[]
```

Forward, right and up of the angles {pitch, yaw, roll}.

## vector_angles

```lua
hl.vector_angles(direction: number[]) -> number[]
```

The angles of a direction.

## velocity_by_aim

```lua
hl.velocity_by_aim(ent: integer, speed: number) -> number[]
```

A velocity of this speed the way the entity looks.

## walk_move

```lua
hl.walk_move(ent: integer, yaw: number, dist: number) -> boolean
```

One step towards yaw, up and down stairs, never off a ledge. Not for players.

## move_to_origin

```lua
hl.move_to_origin(ent: integer, x: number, y: number, z: number, dist: number, strafe: boolean?) -> boolean
```

One step of a monster towards a point. It must be on the ground, or fly or swim. strafe steps straight at the point and keeps the yaw.

## change_yaw

```lua
hl.change_yaw(ent: integer)
```

Turns the object towards its ideal_yaw by at most yaw_speed.

## change_pitch

```lua
hl.change_pitch(ent: integer)
```

Turns the object towards its idealpitch by at most pitch_speed.

## drop_to_floor

```lua
hl.drop_to_floor(ent: integer) -> integer
```

Puts it on the floor: 1 done, 0 no floor within 256 units, -1 inside something solid.
