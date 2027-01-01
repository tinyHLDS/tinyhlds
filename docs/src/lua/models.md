<!-- Made by the test of crates/gs-script/src/reference.rs; do not edit. -->

# Models

Bones, movements and sizes of a model.

## lookup_sequence

```lua
hl.lookup_sequence(ent: integer, label: string) -> integer?, number?, number?
```

The number, frame rate and ground speed of a model's sequence; nil when there is none.

## set_controller

```lua
hl.set_controller(ent: integer, index: integer, value: number)
```

Turns bone controller 0 to 3, or 4, the mouth.

## bone_position

```lua
hl.bone_position(ent: integer, bone: integer) -> number?, number?, number?
```

Where a bone of the object's model is. nil when the model has no such bone.

## attachment

```lua
hl.attachment(ent: integer, index: integer) -> number?, number?, number?
```

Where an attachment (0 to 3) of the object's model is. nil when it has none.

## model_bounds

```lua
hl.model_bounds(ent: integer, sequence: integer?) -> number[], number[]
```

Mins and maxs that the model file names.

## model_info

```lua
hl.model_info(ent: integer) -> table
```

What the model of an entity has: sequences and bones, by number from 0, and the counts controllers and hitboxes. A sequence has name, frames, fps and seconds. bones are names. Keep the result, it is made new on each call.

## model_index

```lua
hl.model_index(name: string) -> integer?
```

The number of a model or sprite that the map loaded, nil for another.
