<!-- Made by the test of crates/gs-script/src/reference.rs; do not edit. -->

# Messages to players

The messages the game sends to a player's screen: watch, change, stop or send them. Guide: [Messages and the game log](../mods/messages.md).

## send_message

```lua
hl.send_message(player: integer, name: string, data: string|table?, opts: {listen: boolean?, reach: string?, origin: number[]?}?) -> boolean
```

Send a user message the game registered, as its bytes or as a list of its values; 0 is everybody. A wrong size or type is an error. listen = true lets a send inside a listener reach the listeners, and false keeps any send from listeners and blocks. reach: unreliable (one player), broadcast, or pvs and pas around origin.

## writer

```lua
hl.writer(size: integer?, allow_overflow: boolean?) -> hl.Writer
```

A buffer that writes the bytes of engine messages.

## reader

```lua
hl.reader(bytes: string) -> hl.Reader
```

A buffer that reads the bytes of engine messages.

## block_message

```lua
hl.block_message(name_or_id: string|integer, mode: string?)
```

Block a message: 'once', 'always', or nil to let it through again.

## message_blocked

```lua
hl.message_blocked(name_or_id: string|integer) -> string?
```

'once' or 'always' when this plugin blocks the message.

## message_id

```lua
hl.message_id(name: string) -> integer?
```

The number of a message. The game's are there from the map start.

## message_name

```lua
hl.message_name(id: integer) -> string?
```

The name of a message.

## playback_event

```lua
hl.playback_event(flags: integer, invoker: integer, event: integer, delay: number, origin_x: number, origin_y: number, origin_z: number, angles_x: number, angles_y: number, angles_z: number, fparam1: number, fparam2: number, iparam1: integer, iparam2: integer, bparam1: boolean, bparam2: boolean)
```

Plays a loaded event to the players chosen by the flags.

| Argument | Type | Meaning |
| --- | --- | --- |
| `flags` | integer | Bit flags that choose which players get the event. |
| `invoker` | integer | Entity number that caused the event. |
| `event` | integer | Number of the event, from hl.precache_event. |
| `delay` | number | Delay in seconds. |
| `origin_x`, `origin_y`, `origin_z` | number | Position in map units. |
| `angles_x`, `angles_y`, `angles_z` | number | Facing direction as pitch, yaw and roll in degrees. |
| `fparam1` | number | First number value of the event. |
| `fparam2` | number | Second number value of the event. |
| `iparam1` | integer | First integer value of the event. |
| `iparam2` | integer | Second integer value of the event. |
| `bparam1` | boolean | First true or false value of the event. |
| `bparam2` | boolean | Second true or false value of the event. |

## play_reliable_event

```lua
hl.play_reliable_event(player: integer, entity: integer, event: integer, delay: number, origin_x: number, origin_y: number, origin_z: number, angles_x: number, angles_y: number, angles_z: number, fparam1: number, fparam2: number, iparam1: integer, iparam2: integer, bparam1: boolean, bparam2: boolean)
```

Sends an event reliably to one player.

| Argument | Type | Meaning |
| --- | --- | --- |
| `player` | integer | Player number (slot), from 1. |
| `entity` | integer | Entity number that the event comes from. |
| `event` | integer | Number of the event, from hl.precache_event. |
| `delay` | number | Delay in seconds. |
| `origin_x`, `origin_y`, `origin_z` | number | Position in map units. |
| `angles_x`, `angles_y`, `angles_z` | number | Facing direction as pitch, yaw and roll in degrees. |
| `fparam1` | number | First number value of the event. |
| `fparam2` | number | Second number value of the event. |
| `iparam1` | integer | First integer value of the event. |
| `iparam2` | integer | Second integer value of the event. |
| `bparam1` | boolean | First true or false value of the event. |
| `bparam2` | boolean | Second true or false value of the event. |

## Methods of a writer

`bytes`, `overflowed`, `clear`, `space`, `write`, `print`, `byte`, `char`, `short`, `long`, `float`, `string`, `angle`, `hires_angle`, `coord`, `vec3_coord`, `usercmd`, `server_block`, `start_bits`, `is_bit_writing`, `end_bits`, `one_bit`, `bits`, `sbits`, `bit_string`, `bit_data`, `bit_angle`, `bit_coord`, `bit_vec3_coord`

## Methods of a reader

`begin`, `read_count`, `bad_read`, `byte`, `char`, `short`, `long`, `float`, `buf`, `string`, `string_line`, `angle`, `hires_angle`, `coord`, `vec3_coord`, `usercmd`, `start_bits`, `is_bit_reading`, `end_bits`, `current_bit`, `one_bit`, `bits`, `peek_bits`, `sbits`, `bit_string`, `bit_data`, `bit_angle`, `bit_coord`, `bit_vec3_coord`
